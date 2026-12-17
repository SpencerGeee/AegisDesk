//! Command registry, tray and window orchestration.
pub mod config;
pub mod db;
pub mod identity;
pub mod net_relay;
pub mod llm;
pub mod session;
pub mod state;
pub mod stealth;
pub mod stt;
pub mod telemetry;
pub mod win32;
pub mod workspace;

use db::hybrid_rag::{SearchHit, SearchMode};
use db::project_repo::{self as repo, Artifact, ProjectSummary, RubricCriterion};
use serde::{Deserialize, Serialize};
use state::{AppSettings, AppState, Mode};
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, State};
use workspace::{engine, git_reader, patch_exporter};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

trait IntoCmd<T> {
    fn cmd(self) -> CmdResult<T>;
}
impl<T> IntoCmd<T> for anyhow::Result<T> {
    fn cmd(self) -> CmdResult<T> {
        self.map_err(|e| format!("{e:#}"))
    }
}

// ───────────────────────────── Mode A ─────────────────────────────

#[tauri::command]
async fn project_list(state: State<'_, AppState>) -> CmdResult<Vec<ProjectSummary>> {
    state.set_mode(Mode::ModeA);
    state.db.call(|c| repo::list(c)).await.cmd()
}

#[derive(Serialize)]
struct CreateResult {
    project: ProjectSummary,
    stats: engine::IndexStats,
}

async fn create_or_reindex(app: &AppHandle, state: &AppState, name: String, repo_path: Option<String>, rubric_paths: Vec<String>) -> anyhow::Result<CreateResult> {
    if let Some(p) = &repo_path {
        if !PathBuf::from(p).is_dir() {
            anyhow::bail!("repository path not found: {p}");
        }
    }
    let rp = repo_path.clone();
    // Same repo again = re-index the existing project (hash-incremental), never a duplicate.
    let pid = state
        .db
        .call(move |c| match rp.as_deref().map(|p| repo::find_by_repo(c, p)).transpose()?.flatten() {
            Some(id) => Ok(id),
            None => repo::create_project(c, &name, rp.as_deref()),
        })
        .await?;
    let _ = app.emit("projects:changed", &pid); // sidebar shows it immediately, before indexing ends
    let stats = engine::index_project(app, &pid, &rubric_paths).await?;
    let project = state.db.call(move |c| repo::summary(c, &pid)).await?;
    Ok(CreateResult { project, stats })
}

#[tauri::command]
async fn project_create_and_index(app: AppHandle, state: State<'_, AppState>, name: String, repo_path: Option<String>, rubric_paths: Vec<String>) -> CmdResult<CreateResult> {
    create_or_reindex(&app, &state, name, repo_path, rubric_paths).await.cmd()
}

#[tauri::command]
async fn project_reindex(app: AppHandle, project_id: String, rubric_paths: Option<Vec<String>>) -> CmdResult<engine::IndexStats> {
    engine::index_project(&app, &project_id, &rubric_paths.unwrap_or_default()).await.cmd()
}

#[derive(Serialize)]
struct ProjectDetail {
    project: ProjectSummary,
    criteria: Vec<RubricCriterion>,
    artifacts: Vec<Artifact>,
}

#[tauri::command]
async fn project_get(state: State<'_, AppState>, project_id: String) -> CmdResult<ProjectDetail> {
    state
        .db
        .call(move |c| Ok(ProjectDetail { project: repo::summary(c, &project_id)?, criteria: repo::criteria(c, &project_id)?, artifacts: repo::artifacts(c, &project_id)? }))
        .await
        .cmd()
}

#[tauri::command]
async fn project_delete(state: State<'_, AppState>, project_id: String) -> CmdResult<()> {
    state.db.call(move |c| repo::delete_project(c, &project_id)).await.cmd()
}

#[tauri::command]
async fn rag_search(state: State<'_, AppState>, project_id: String, query: String, top_k: Option<usize>, mode: Option<SearchMode>) -> CmdResult<Vec<SearchHit>> {
    let mode = mode.unwrap_or(SearchMode::Hybrid);
    if mode == SearchMode::Hybrid {
        return engine::retrieve(&state, &project_id, &query, top_k.unwrap_or(10)).await.map(|r| r.0).cmd();
    }
    let e = state.embedder.clone();
    let q = query.clone();
    let emb = tokio::task::spawn_blocking(move || e.embed_one(&q)).await.map_err(err)?.ok();
    state.db.call(move |c| db::hybrid_rag::search(c, &project_id, &query, emb.as_deref(), mode, top_k.unwrap_or(10))).await.cmd()
}

#[tauri::command]
async fn rubric_update_status(state: State<'_, AppState>, criterion_id: String, status: String, notes: Option<String>) -> CmdResult<()> {
    if !matches!(status.as_str(), "unmet" | "partial" | "met") {
        return Err("status must be unmet|partial|met".into());
    }
    state.db.call(move |c| repo::update_criterion_status(c, &criterion_id, &status, notes.as_deref())).await.cmd()
}

async fn repo_root(state: &AppState, project_id: &str) -> CmdResult<PathBuf> {
    let pid = project_id.to_string();
    let s = state.db.call(move |c| repo::summary(c, &pid)).await.cmd()?;
    s.repo_path.map(PathBuf::from).ok_or_else(|| "project has no repository".into())
}

#[tauri::command]
async fn workspace_get_diff(state: State<'_, AppState>, project_id: String, diff_mode: git_reader::DiffMode, base_ref: Option<String>) -> CmdResult<String> {
    let root = repo_root(&state, &project_id).await?;
    tokio::task::spawn_blocking(move || git_reader::diff(&git_reader::open(&root)?, diff_mode, base_ref.as_deref())).await.map_err(err)?.cmd()
}

#[tauri::command]
async fn workspace_generate_plan(app: AppHandle, state: State<'_, AppState>, project_id: String, focus_rubric_ids: Vec<String>) -> CmdResult<String> {
    let req = engine::plan_request(&state, &project_id, &focus_rubric_ids).await.cmd()?;
    Ok(state::spawn_llm_stream(&app, req, false, move |app, res| {
        if let Ok(o) = res {
            let meta = serde_json::json!({"rubric_ids": focus_rubric_ids, "provider": o.provider, "usage": o.usage});
            let _ = app.state::<AppState>().db.blocking(|c| repo::insert_artifact(c, &project_id, "plan", "Rubric-Mapped Implementation Plan", &o.text, Some(&meta)));
            let _ = app.emit("artifacts:changed", &project_id);
        }
    }))
}

#[tauri::command]
async fn workspace_ask(app: AppHandle, state: State<'_, AppState>, project_id: Option<String>, question: String, history: Vec<engine::AskTurn>, deep: Option<bool>) -> CmdResult<String> {
    let req = engine::ask_request(&state, project_id.as_deref(), &question, &history, deep.unwrap_or(false)).await.cmd()?;
    Ok(state::spawn_llm_stream(&app, req, false, |_, _| {}))
}

#[tauri::command]
async fn workspace_audit_diff(app: AppHandle, project_id: String, diff_mode: git_reader::DiffMode, base_ref: Option<String>) -> CmdResult<engine::AuditReport> {
    let r = engine::audit_diff(&app, &project_id, diff_mode, base_ref).await.cmd()?;
    let _ = app.emit("artifacts:changed", &project_id);
    Ok(r)
}

#[derive(Serialize)]
struct ExportResult {
    saved_path: String,
    git_apply_valid: bool,
    validation: patch_exporter::ValidationReport,
    git_output: String,
}

#[tauri::command]
async fn workspace_export_patch(state: State<'_, AppState>, project_id: String, artifact_id: String, patch_override: Option<String>) -> CmdResult<ExportResult> {
    let root = repo_root(&state, &project_id).await?;
    let art = state.db.call(move |c| repo::artifact(c, &artifact_id)).await.cmd()?;
    let text = patch_override.unwrap_or(art.content);
    tokio::task::spawn_blocking(move || -> anyhow::Result<ExportResult> {
        let v = patch_exporter::repair_and_validate(&root, &text);
        let path = patch_exporter::save(&art.title, &v.normalized_patch)?;
        let (ok, out) = patch_exporter::git_apply_check(&root, &path);
        Ok(ExportResult { saved_path: path.to_string_lossy().into(), git_apply_valid: ok && v.valid, validation: v, git_output: out })
    })
    .await
    .map_err(err)?
    .cmd()
}

#[derive(Serialize)]
struct FilePreview {
    path: String,
    before: String,
    after: Option<String>,
    error: Option<String>,
}

/// Side-by-side preview: apply the normalized patch in memory against read-only disk state.
#[tauri::command]
async fn workspace_preview_patch(state: State<'_, AppState>, project_id: String, patch: String) -> CmdResult<Vec<FilePreview>> {
    let root = repo_root(&state, &project_id).await?;
    tokio::task::spawn_blocking(move || {
        let v = patch_exporter::repair_and_validate(&root, &patch);
        patch_exporter::parse(&v.normalized_patch)
            .iter()
            .map(|f| {
                let before = if f.old_path == "/dev/null" { String::new() } else { git_reader::read_text(&root.join(&f.old_path)).unwrap_or_default() };
                let (after, error) = match patch_exporter::apply_in_memory(&before, f) {
                    Ok(a) => (Some(a), None),
                    Err(e) => (None, Some(e.to_string())),
                };
                FilePreview { path: f.new_path.clone(), before, after, error }
            })
            .collect()
    })
    .await
    .map_err(err)
}

#[tauri::command]
async fn workspace_review_or_email(app: AppHandle, state: State<'_, AppState>, project_id: String, kind: String, input_diff: String, tone: Option<String>) -> CmdResult<String> {
    if !matches!(kind.as_str(), "pr_review" | "client_email") {
        return Err("kind must be pr_review|client_email".into());
    }
    let req = engine::review_or_email_request(&state, &project_id, &kind, &input_diff, tone.as_deref()).await.cmd()?;
    Ok(state::spawn_llm_stream(&app, req, false, move |app, res| {
        if let Ok(o) = res {
            let title = if kind == "pr_review" { "PR Review".to_string() } else { format!("Client Email ({})", tone.unwrap_or_default()) };
            let _ = app.state::<AppState>().db.blocking(|c| repo::insert_artifact(c, &project_id, &kind, &title, &o.text, Some(&serde_json::json!({"provider": o.provider, "usage": o.usage}))));
            let _ = app.emit("artifacts:changed", &project_id);
        }
    }))
}

#[tauri::command]
fn stream_cancel(app: AppHandle, handle_id: Option<String>) -> usize {
    state::cancel_stream(&app, handle_id.as_deref())
}

// ───────────────────────────── Bridge / Mode B ─────────────────────────────

#[tauri::command]
async fn mode_launch_overlay(app: AppHandle, project_id: Option<String>, stt_preference: Option<stt::SttPreference>, standalone: Option<bool>) -> CmdResult<session::LiveSession> {
    session::launch(&app, project_id, stt_preference.unwrap_or(stt::SttPreference::Auto), standalone.unwrap_or(false)).await.cmd()
}

#[tauri::command]
async fn mode_close_overlay(app: AppHandle) -> CmdResult<Option<String>> {
    session::close(&app).await.cmd()
}

#[tauri::command]
async fn overlay_set_stealth_opts(app: AppHandle, click_through: Option<bool>, opacity: Option<f32>, panic_hide: Option<bool>) -> CmdResult<win32::stealth::StealthStatus> {
    session::set_stealth_opts(&app, click_through, opacity, panic_hide).await.cmd()
}

#[derive(Serialize)]
struct OverlayStatus {
    stealth: win32::stealth::StealthStatus,
    live: session::LiveStatus,
    /// Capture-hook state: which processes were armed, which need elevation, and detour faults.
    hook: win32::inject::HookStatus,
}

#[tauri::command]
async fn overlay_get_status(app: AppHandle, state: State<'_, AppState>) -> CmdResult<OverlayStatus> {
    Ok(OverlayStatus {
        stealth: state.stealth.lock().map(|s| s.clone()).unwrap_or_default(),
        live: session::status(&app).await,
        hook: win32::inject::sweep(),
    })
}

#[tauri::command]
async fn overlay_trigger_answer(app: AppHandle, trigger: String, prompt_override: Option<String>) -> CmdResult<String> {
    let t = match trigger.as_str() {
        "manual_audio" => "manual_hotkey",
        "vision_shot" => "vision_shot",
        "solve_vision" => "solve_vision",
        "ocr_only" => "ocr_only",
        "typed" if prompt_override.as_deref().is_some_and(|p| !p.trim().is_empty()) => "typed",
        _ => return Err("trigger must be manual_audio|vision_shot|solve_vision|ocr_only|typed (typed needs text)".into()),
    };
    session::answer(&app, t, prompt_override, None, None, None).await.cmd()
}

#[tauri::command]
fn overlay_reset(app: AppHandle) {
    session::on_hotkey(app, win32::hotkeys::Action::Reset);
}

#[tauri::command]
fn overlay_set_typing(app: AppHandle, on: bool) -> CmdResult<()> {
    session::set_typing(&app, on).cmd()
}

#[tauri::command]
async fn overlay_set_muted(app: AppHandle, muted: bool) -> CmdResult<bool> {
    session::set_muted(&app, muted);
    let _ = app.emit("session:status", session::status(&app).await);
    Ok(muted)
}

#[tauri::command]
async fn overlay_set_auto_answer(app: AppHandle, on: bool) -> CmdResult<()> {
    session::set_auto_answer(&app, on).await;
    Ok(())
}

#[tauri::command]
async fn overlay_force_ocr(app: AppHandle) -> CmdResult<()> {
    session::force_ocr(&app).await;
    Ok(())
}

#[tauri::command]
async fn session_export_transcript(state: State<'_, AppState>, session_id: String, format: String) -> CmdResult<String> {
    session::export_session(&state, &session_id, &format).await.map(|p| p.to_string_lossy().to_string()).cmd()
}

#[tauri::command]
async fn session_list(state: State<'_, AppState>) -> CmdResult<Vec<serde_json::Value>> {
    state
        .db
        .call(|c| {
            Ok(c.prepare("SELECT id,project_id,mode,stt_backend,llm_model,started_at,ended_at FROM live_sessions ORDER BY started_at DESC LIMIT 100")?
                .query_map([], |r| {
                    Ok(serde_json::json!({"id": r.get::<_, String>(0)?, "project_id": r.get::<_, Option<String>>(1)?, "mode": r.get::<_, String>(2)?,
                        "stt_backend": r.get::<_, String>(3)?, "llm_model": r.get::<_, String>(4)?, "started_at": r.get::<_, i64>(5)?, "ended_at": r.get::<_, Option<i64>>(6)?}))
                })?
                .collect::<Result<_, _>>()?)
        })
        .await
        .cmd()
}

// ───────────────────────────── Auth / settings ─────────────────────────────

// ───────────────────────────── GitHub ─────────────────────────────
use workspace::github;

#[derive(Serialize)]
struct GithubStatus {
    login: Option<String>,
    client_id_set: bool,
}

#[tauri::command]
async fn github_status(state: State<'_, AppState>) -> CmdResult<GithubStatus> {
    let login = match github::token(state.auth.as_ref()).await {
        Ok(t) => github::user(&t).await.ok(),
        Err(_) => None,
    };
    Ok(GithubStatus { login, client_id_set: !state.settings().await.github_client_id.trim().is_empty() })
}

#[tauri::command]
async fn github_device_start(state: State<'_, AppState>) -> CmdResult<github::DeviceCode> {
    github::device_start(&state.settings().await.github_client_id).await.cmd()
}

async fn store_github(state: &AppState, tok: zeroize::Zeroizing<String>) -> anyhow::Result<String> {
    use llm::AuthCredentialProvider;
    let login = github::user(&tok).await.map_err(|_| anyhow::anyhow!("GitHub rejected that token"))?;
    state.auth.store_secret("github", &tok).await?;
    Ok(login)
}

#[tauri::command]
async fn github_device_wait(app: AppHandle, state: State<'_, AppState>, code: github::DeviceCode) -> CmdResult<String> {
    let cid = state.settings().await.github_client_id;
    let tok = github::device_wait(&cid, &code).await.cmd()?;
    let login = store_github(&state, tok).await.cmd()?;
    let _ = github_auto_index_inner(&app, &state).await; // background; never fail sign-in over it
    Ok(login)
}

#[tauri::command]
async fn github_import_gh(app: AppHandle, state: State<'_, AppState>) -> CmdResult<String> {
    let tok = tokio::task::spawn_blocking(github::gh_cli_token).await.map_err(|e| e.to_string())?.cmd()?;
    let login = store_github(&state, tok).await.cmd()?;
    let _ = github_auto_index_inner(&app, &state).await;
    Ok(login)
}

#[tauri::command]
async fn github_set_token(app: AppHandle, state: State<'_, AppState>, token: String) -> CmdResult<String> {
    let login = store_github(&state, zeroize::Zeroizing::new(token.trim().to_string())).await.cmd()?;
    let _ = github_auto_index_inner(&app, &state).await;
    Ok(login)
}

#[tauri::command]
async fn github_repos(state: State<'_, AppState>) -> CmdResult<Vec<github::GhRepo>> {
    let tok = github::token(state.auth.as_ref()).await.cmd()?;
    github::repos(&tok).await.cmd()
}

/// Clone (or sync) into the app's repo cache; returns the local path to index.
#[tauri::command]
async fn github_clone(app: AppHandle, state: State<'_, AppState>, full_name: String, branch: String) -> CmdResult<String> {
    let tok = github::token(state.auth.as_ref()).await.cmd()?;
    let name = full_name.clone();
    tokio::task::spawn_blocking(move || {
        let last = std::sync::Mutex::new(std::time::Instant::now());
        github::clone_or_sync(&full_name, &branch, &tok, |got, total| {
            if let Ok(mut l) = last.lock() {
                if l.elapsed() >= std::time::Duration::from_millis(150) || got == total {
                    *l = std::time::Instant::now();
                    let _ = app.emit("git:progress", serde_json::json!({"repo": name, "received": got, "total": total}));
                }
            }
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map(|p| p.to_string_lossy().to_string())
    .cmd()
}

/// Local-router watchdog (startup + session launch): the chain's head is the
/// loopback OmniRoute daemon, but nothing keeps it alive — if it dies (sleep,
/// crash, reboot), every answer cascades through dead entries and the tool
/// appears frozen exactly when needed. If 127.0.0.1:20128 is unreachable and
/// the npm-global `omniroute` shim exists, (re)start it loopback-bound.
async fn ensure_omniroute() {
    use std::net::TcpStream;
    let up = tokio::task::spawn_blocking(|| TcpStream::connect_timeout(&"127.0.0.1:20128".parse().unwrap(), std::time::Duration::from_millis(700)).is_ok())
        .await
        .unwrap_or(false);
    if up {
        return;
    }
    let shim = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm").join("omniroute.cmd"));
    let Some(shim) = shim.filter(|p| p.exists()) else {
        tracing::warn!("omniroute down and shim not found; local router unavailable");
        return;
    };
    let started = tokio::task::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(shim);
        cmd.args(["serve", "--daemon", "--no-open", "--port", "20128"])
            .env("OMNIROUTE_SERVER_HOST", "127.0.0.1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
    })
    .await;
    match started {
        Ok(Ok(())) => tracing::info!("omniroute restarted (loopback :20128)"),
        Ok(Err(e)) => tracing::warn!("omniroute restart failed: {e}"),
        Err(e) => tracing::warn!("omniroute restart task failed: {e}"),
    }
}

static GH_AUTO_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Queue background clone+index for every own, non-fork repo (sequential, one
/// at a time). Already-indexed repos with chunks are skipped. Emits
/// `github:auto` {repo, phase, message} per transition for the sidebar.
/// Returns how many repos were queued. Safe to call repeatedly: concurrent
/// calls are no-ops while a run is active.
async fn github_auto_index_inner(app: &AppHandle, state: &AppState) -> CmdResult<usize> {
    use std::sync::atomic::Ordering;
    if GH_AUTO_RUNNING.swap(true, Ordering::SeqCst) {
        return Ok(0);
    }
    let tok = match github::token(state.auth.as_ref()).await {
        Ok(t) => t,
        Err(e) => {
            GH_AUTO_RUNNING.store(false, Ordering::SeqCst);
            return Err(format!("{e:#}"));
        }
    };
    let repos = match github::repos(&tok).await {
        Ok(r) => r,
        Err(e) => {
            GH_AUTO_RUNNING.store(false, Ordering::SeqCst);
            return Err(format!("{e:#}"));
        }
    };
    let scope = github::auto_index_scope(&repos);
    let queued = scope.len();
    let app2 = app.clone();
    let tok_s = tok.to_string();
    tauri::async_runtime::spawn(async move {
        let emit = |repo: &str, phase: &str, message: &str| {
            let _ = app2.emit("github:auto", serde_json::json!({"repo": repo, "phase": phase, "message": message}));
        };
        for r in &scope {
            emit(&r.full_name, "queued", "Waiting to index");
            let state = app2.state::<AppState>();
            let dir = github::clone_dir(&r.full_name);
            let dir_s = dir.to_string_lossy().to_string();
            let proj_name = r.full_name.split('/').nth(1).unwrap_or(&r.full_name).to_string();
            // Instant visibility: create the project row BEFORE cloning so every
            // account repo shows in Projects immediately (0 chunks, filling in),
            // then incremental skip: indexed AND upstream not pushed since the
            // last index → done. New upstream pushes sync + hash-incremental reindex.
            let chunks = {
                let d = dir_s.clone();
                let nm = proj_name.clone();
                state
                    .db
                    .call(move |c| match repo::find_by_repo(c, &d)? {
                        Some(pid) => {
                            let s = repo::summary(c, &pid)?;
                            Ok((pid, s.chunk_count, s.updated_at))
                        }
                        None => {
                            let pid = repo::create_project(c, &nm, Some(&d))?;
                            Ok((pid, 0, 0))
                        }
                    })
                    .await
                    .unwrap_or_default()
            };
            // "projects:listed" (not "changed"): refresh the list WITHOUT
            // jumping the user's selection to each queued repo.
            let _ = app2.emit("projects:listed", &chunks.0);
            let pushed = r.pushed_at.as_deref().map(github::pushed_ms).unwrap_or(0);
            if chunks.1 > 0 && pushed <= chunks.2 {
                emit(&r.full_name, "done", "Already indexed");
                continue;
            }
            emit(&r.full_name, "cloning", if chunks.1 > 0 { "Updated upstream — syncing latest commit" } else { "Cloning latest commit" });
            let name = r.full_name.clone();
            let branch = r.default_branch.clone();
            let tok_c = tok_s.clone();
            let app_c = app2.clone();
            let cloned = tokio::task::spawn_blocking(move || {
                let last = std::sync::Mutex::new(std::time::Instant::now());
                github::clone_or_sync(&name, &branch, &tok_c, |got, total| {
                    if let Ok(mut l) = last.lock() {
                        if l.elapsed() >= std::time::Duration::from_millis(250) || got == total {
                            *l = std::time::Instant::now();
                            let _ = app_c.emit("git:progress", serde_json::json!({"repo": name, "received": got, "total": total}));
                        }
                    }
                }).map(|p| p.to_string_lossy().to_string())
            }).await;
            let path = match cloned {
                Ok(Ok(p)) => p,
                Ok(Err(e)) => { emit(&r.full_name, "error", &format!("Clone failed: {e}")); continue; }
                Err(e) => { emit(&r.full_name, "error", &format!("Clone task failed: {e}")); continue; }
            };
            emit(&r.full_name, "indexing", "Indexing chunks");
            match create_or_reindex(&app2, &state, proj_name, Some(path), vec![]).await {
                Ok(_) => emit(&r.full_name, "done", "Indexed"),
                Err(e) => emit(&r.full_name, "error", &format!("Index failed: {e:#}")),
            }
        }
        GH_AUTO_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
    Ok(queued)
}

#[tauri::command]
async fn github_auto_index(app: AppHandle, state: State<'_, AppState>) -> CmdResult<usize> {
    github_auto_index_inner(&app, &state).await
}

#[derive(Serialize)]
struct ZenModel {
    id: String,
    name: String,
    free: bool,
}

/// Live OpenCode Zen catalogue (public endpoint), free models first.
#[tauri::command]
async fn zen_models() -> CmdResult<Vec<ZenModel>> {
    let v: serde_json::Value = async { anyhow::Ok(llm::http_client().get(format!("{}/models", llm::ZEN_BASE)).timeout(std::time::Duration::from_secs(10)).send().await?.error_for_status()?.json().await?) }
        .await
        .cmd()?;
    let mut out: Vec<ZenModel> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        // Only chat-completions models work through the OpenAI-compatible client.
        .filter(|m| m["api"].get("chat-completions").is_some() || m["api"].is_null())
        .map(|m| ZenModel {
            id: m["id"].as_str().unwrap_or_default().into(),
            name: m["name"].as_str().unwrap_or_default().into(),
            free: m["cost"]["text"]["input"]["price"].as_f64() == Some(0.0),
        })
        .filter(|m| !m.id.is_empty())
        .collect();
    out.sort_by_key(|m| !m.free);
    Ok(out)
}

#[derive(Serialize)]
struct FreeLlmModel {
    id: String,
}

/// Live FreeLLMAPI catalogue from the user's local router (`GET /v1/models?execution_status=ready`),
/// narrowed to the fast/coding families worth pinning (flash, coder, DeepSeek, `auto` aliases).
/// Errors when the local server is down or no unified key is stored — Settings just keeps free text.
#[tauri::command]
async fn freellmapi_models(state: State<'_, AppState>) -> CmdResult<Vec<FreeLlmModel>> {
    use llm::AuthCredentialProvider;
    let cred = state.auth.resolve("freellmapi").await.map_err(err)?;
    let key = cred.secret().ok_or_else(|| "no FreeLLMAPI unified key stored".to_string())?;
    let url = format!("{}/models?execution_status=ready", llm::FREELLMAPI_BASE);
    let v: serde_json::Value = async {
        anyhow::Ok(
            llm::http_client()
                .get(&url)
                .bearer_auth(key)
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?,
        )
    }
    .await
    .map_err(|e: anyhow::Error| e.to_string())?;
    let mut ids: Vec<String> = v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .filter(|id| {
            let m = id.to_lowercase();
            m == "auto"
                || m.starts_with("auto:")
                || m.contains("flash")
                || m.contains("coder")
                || m.contains("deepseek")
                || m.contains("codestral")
        })
        .collect();
    ids.sort();
    ids.dedup();
    // Router aliases + flash/coder first; the rest stays reachable by typing the id.
    ids.sort_by_key(|id| {
        let m = id.to_lowercase();
        !(m == "auto" || m.starts_with("auto:") || m.contains("flash") || m.contains("coder"))
    });
    ids.truncate(200);
    Ok(ids.into_iter().map(|id| FreeLlmModel { id }).collect())
}

pub const CREDENTIAL_IDS: &[&str] = &["opencode_zen", "freellmapi", "github", "gemini", "anthropic", "openai", "openrouter", "deepgram", "groq", "tavily", "firecrawl"];

#[tauri::command]
async fn vault_save_api_key(state: State<'_, AppState>, provider_id: String, secret: String) -> CmdResult<serde_json::Value> {
    use llm::AuthCredentialProvider;
    if !CREDENTIAL_IDS.contains(&provider_id.as_str()) {
        return Err(format!("unknown provider id {provider_id}"));
    }
    let secret = zeroize::Zeroizing::new(secret);
    state.auth.store_secret(&provider_id, secret.trim()).await.cmd()?;
    Ok(serde_json::json!({"stored": true}))
}

#[tauri::command]
async fn vault_delete_key(state: State<'_, AppState>, provider_id: String) -> CmdResult<()> {
    use llm::AuthCredentialProvider;
    state.auth.delete_secret(&provider_id).await.cmd()
}

/// Which credentials exist (never returns the secrets).
#[tauri::command]
async fn vault_status() -> CmdResult<HashMap<String, bool>> {
    tokio::task::spawn_blocking(|| CREDENTIAL_IDS.iter().map(|id| (id.to_string(), matches!(win32::cred_vault::read(id), Ok(Some(_))))).collect())
        .await
        .map_err(err)
}

#[tauri::command]
async fn settings_get(state: State<'_, AppState>) -> CmdResult<AppSettings> {
    Ok(state.settings().await)
}

#[tauri::command]
async fn settings_save(state: State<'_, AppState>, settings: AppSettings) -> CmdResult<()> {
    state.db.call(move |c| repo::set_setting(c, "app", &settings)).await.cmd()
}

#[tauri::command]
async fn provider_test(state: State<'_, AppState>, label: String) -> CmdResult<String> {
    let s = state.settings().await;
    let mut cfg = s.providers.into_iter().find(|p| p.label == label).ok_or("provider not found")?;
    cfg.enabled = true;
    let t = std::time::Instant::now();
    let req = llm::CompletionRequest { model: String::new(), messages: vec![llm::ChatMessage::user("Reply with exactly: OK")], temperature: 0.0, max_tokens: 16, json_schema: None, web_query: None };
    let mut routed = llm::route_stream(&[cfg], state.auth.as_ref(), req, false).await.cmd()?;
    let mut text = String::new();
    let mut ttft = None;
    use futures::StreamExt;
    while let Some(c) = routed.stream.next().await {
        let c = c.map_err(err)?;
        if ttft.is_none() && !c.delta_text.is_empty() {
            ttft = Some(t.elapsed().as_millis());
        }
        text.push_str(&c.delta_text);
    }
    Ok(format!("{} → \"{}\" (TTFT {} ms)", routed.model, text.trim(), ttft.unwrap_or(0)))
}

#[derive(Serialize)]
struct AppInfo {
    mode: Mode,
    data_dir: String,
    patches_dir: String,
    silero_vad: bool,
    whisper_model: bool,
    whisper_sidecar: bool,
}

#[tauri::command]
async fn app_info(state: State<'_, AppState>) -> CmdResult<AppInfo> {
    let s = state.settings().await;
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    Ok(AppInfo {
        mode: state.mode(),
        data_dir: state::app_data_dir().to_string_lossy().into(),
        patches_dir: patch_exporter::patches_dir().to_string_lossy().into(),
        silero_vad: state.models_dir.join("silero_vad.onnx").exists(),
        whisper_model: state.models_dir.join(&s.whisper_model).exists(),
        whisper_sidecar: exe_dir.join("whisper-server.exe").exists(),
    })
}

// ───────────────────────────── Telemetry / Eval ─────────────────────────────

#[derive(Serialize)]
struct TelemetryView {
    events: Vec<telemetry::collector::TelemetryEvent>,
    summary: telemetry::collector::TelemetrySummary,
}

#[tauri::command]
async fn telemetry_recent(state: State<'_, AppState>, session_id: Option<String>, limit: Option<i64>) -> CmdResult<TelemetryView> {
    state
        .db
        .call(move |c| {
            let events = telemetry::collector::list(c, session_id.as_deref(), limit.unwrap_or(500))?;
            Ok(TelemetryView { summary: telemetry::collector::summarize(&events), events })
        })
        .await
        .cmd()
}

#[tauri::command]
async fn telemetry_export_benchmark(state: State<'_, AppState>, session_id: Option<String>, format: String) -> CmdResult<String> {
    state
        .db
        .call(move |c| {
            let events = telemetry::collector::list(c, session_id.as_deref(), 1_000_000)?;
            Ok(telemetry::collector::export(&events, &format)?.to_string_lossy().to_string())
        })
        .await
        .cmd()
}

const DEFAULT_GOLD: &str = include_str!("../../bench/gold_queries.json");

#[derive(Deserialize)]
struct GoldFile {
    queries: Vec<telemetry::benchmark_runner::GoldQuery>,
}

#[tauri::command]
async fn bench_run_rag(state: State<'_, AppState>, project_id: String, dataset_path: Option<String>) -> CmdResult<telemetry::benchmark_runner::RagEvalReport> {
    let raw = match dataset_path {
        Some(p) => std::fs::read_to_string(p).map_err(err)?,
        None => DEFAULT_GOLD.to_string(),
    };
    let gold: GoldFile = serde_json::from_str(&raw).map_err(err)?;
    let (db, emb) = (state.db.clone(), state.embedder.clone());
    tokio::task::spawn_blocking(move || db.blocking(|c| telemetry::benchmark_runner::eval_rag(c, &emb, &project_id, &gold.queries)))
        .await
        .map_err(err)?
        .cmd()
}

// ───────────────────────────── App ─────────────────────────────

fn show_workspace(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("workspace") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Identity/config must exist before bootstrap (WebView2 folder, titles) or any window.
    let config = config::load();
    identity::init(&config);
    // DPI awareness and WebView2 flags must be set before Tauri creates either window.
    win32::bootstrap::init(&config);
    let _ = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).try_init();
    // Managed on the Builder, not in setup(): config windows exist before setup runs, and their first
    // invoke (project_list) would otherwise race the DB open ("state not managed").
    let app_state = match AppState::new() {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("AegisDesk failed to start: {e:#}");
            std::process::exit(1);
        }
    };
    tauri::Builder::default()
        .manage(app_state)
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            // Reset any shared page left enabled by a crash: injected DLLs outlive the app and must
            // not keep compositing a stale HUD while no session is running.
            crate::win32::capture::reset_previous();
            if let Some(w) = app.get_webview_window("workspace") {
                let _ = w.set_title(&format!("{} — Workspace", win32::bootstrap::display_name()));
            }
            workspace::engine::kick_backfill(app.handle()); // resume vectors left unfinished by a previous run
            // First thing on load: make sure the local router head is alive, then
            // kick GitHub auto-index (own repos appear/update without opening the
            // workspace — tray-only launches get full multi-project context too).
            {
                let h = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    ensure_omniroute().await;
                    let st = h.state::<AppState>();
                    let _ = github_auto_index_inner(&h, &st).await;
                });
            }
            // Ghost profile: no tray icon at all (session hotkeys / CLI launch still work).
            if crate::config::load().profile != crate::config::Profile::Ghost {
            let open = MenuItem::with_id(app, "open", "Open Workspace", true, None::<&str>)?;
            let overlay = MenuItem::with_id(app, "overlay", "Launch Live Overlay (standalone)", true, None::<&str>)?;
            let close = MenuItem::with_id(app, "close_overlay", "Close Overlay", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit AegisDesk", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &overlay, &close, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main").tooltip(win32::bootstrap::display_name()).menu(&menu).on_menu_event(|app, ev| {
                let app = app.clone();
                match ev.id().as_ref() {
                    "open" => show_workspace(&app),
                    "overlay" => {
                        tauri::async_runtime::spawn(async move {
                            if let Err(e) = session::launch(&app, None, stt::SttPreference::Auto, false).await {
                                let _ = app.emit("app:error", e.to_string());
                            }
                        });
                    }
                    "close_overlay" => {
                        tauri::async_runtime::spawn(async move {
                            let _ = session::close(&app).await;
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                }
            });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            }

            // CLI: `aegisdesk --mode overlay` → Mode B standalone without the workspace.
            let args: Vec<String> = std::env::args().collect();
            if args.windows(2).any(|w| w[0] == "--mode" && w[1] == "overlay") || args.iter().any(|a| a == "--mode=overlay") {
                if let Some(w) = app.get_webview_window("workspace") {
                    let _ = w.hide();
                }
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = session::launch(&handle, None, stt::SttPreference::Auto, false).await {
                        tracing::error!("overlay launch failed: {e:#}");
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // The hook composites the HUD into captured frames using this rect; keep it current.
            if window.label() == "overlay"
                && matches!(
                    event,
                    tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) | tauri::WindowEvent::ScaleFactorChanged { .. }
                )
            {
                session::publish_overlay_geometry(window.app_handle());
            }
            // Closing the workspace hides it to the tray (IdleTray); quit lives in the tray menu.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "workspace" {
                    api.prevent_close();
                    let _ = window.hide();
                    window.state::<AppState>().set_mode(Mode::IdleTray);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            project_list,
            project_create_and_index,
            project_reindex,
            project_get,
            project_delete,
            rag_search,
            rubric_update_status,
            workspace_get_diff,
            workspace_generate_plan,
            workspace_ask,
            workspace_audit_diff,
            workspace_export_patch,
            workspace_preview_patch,
            workspace_review_or_email,
            stream_cancel,
            mode_launch_overlay,
            mode_close_overlay,
            overlay_set_stealth_opts,
            overlay_get_status,
            overlay_trigger_answer,
            overlay_set_typing,
            overlay_reset,
            win32::peek::overlay_peek,
            win32::clipboard::overlay_copy,
            stealth::typing::stealth_type,
            stealth::typing::stealth_type_abort,
            stealth::typing::stealth_type_status,
            stealth::typing::stealth_set_composite,
            zen_models,
            freellmapi_models,
            github_status,
            github_device_start,
            github_device_wait,
            github_import_gh,
            github_set_token,
            github_repos,
            github_clone,
            github_auto_index,
            overlay_set_auto_answer,
            overlay_set_muted,
            overlay_force_ocr,
            session_export_transcript,
            session_list,
            vault_save_api_key,
            vault_delete_key,
            vault_status,
            settings_get,
            settings_save,
            provider_test,
            app_info,
            telemetry_recent,
            telemetry_export_benchmark,
            bench_run_rag,
        ])
        .run(tauri::generate_context!())
        .expect("error while running AegisDesk");
}
