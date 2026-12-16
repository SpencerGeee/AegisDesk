//! Mode A orchestration: indexing, rubric extraction, plan, hardening audit, review/email, brief freezing.
use super::{ast_chunker, git_reader, rubric_parser};
use crate::db::hybrid_rag::{self, SearchHit, SearchMode};
use crate::db::project_repo::{self as repo, NewChunk, RubricCriterion};
use crate::llm::{ChatMessage, CompletionRequest};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Serialize)]
pub struct IndexProgress {
    pub project_id: String,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub message: String,
}

fn progress(app: &AppHandle, pid: &str, phase: &str, done: usize, total: usize, message: impl Into<String>) {
    let _ = app.emit("index:progress", IndexProgress { project_id: pid.into(), phase: phase.into(), done, total, message: message.into() });
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct IndexStats {
    pub files_scanned: usize,
    pub files_changed: usize,
    pub files_removed: usize,
    pub chunks_written: usize,
    pub embedded: bool,
    pub commits: usize,
    pub criteria: usize,
    pub elapsed_ms: u128,
}

/// Incremental, read-only indexing of the repo + rubrics (FR-A1..A3).
pub async fn index_project(app: &AppHandle, project_id: &str, rubric_paths: &[String]) -> anyhow::Result<IndexStats> {
    let state = app.state::<AppState>();
    let t0 = std::time::Instant::now();
    let pid = project_id.to_string();
    let summary = state.db.call({ let pid = pid.clone(); move |c| repo::summary(c, &pid) }).await?;
    let mut stats = IndexStats::default();

    if let Some(repo_path) = summary.repo_path.clone() {
        let root = PathBuf::from(&repo_path);
        progress(app, &pid, "scan", 0, 0, "Scanning repository (read-only)…");
        let (files, head, commits) = tokio::task::spawn_blocking({
            let root = root.clone();
            move || -> anyhow::Result<_> {
                let files = git_reader::list_files(&root);
                let (head, commits) = match git_reader::open(&root) {
                    Ok(r) => (git_reader::head_sha(&r), git_reader::recent_commits(&r, 50).unwrap_or_default()),
                    Err(_) => (None, vec![]),
                };
                Ok((files, head, commits))
            }
        })
        .await??;
        stats.files_scanned = files.len();
        state.db.call({ let pid = pid.clone(); move |c| repo::set_head(c, &pid, head.as_deref()) }).await?;

        // Removed files
        let present: std::collections::HashSet<String> = files.iter().map(|f| rel(&root, f)).collect();
        let removed: Vec<String> = state
            .db
            .call({ let pid = pid.clone(); move |c| repo::indexed_paths(c, &pid) })
            .await?
            .into_iter()
            .filter(|p| !present.contains(p))
            .collect();
        stats.files_removed = removed.len();
        state
            .db
            .call({ let pid = pid.clone(); move |c| { for p in &removed { repo::delete_chunks_where(c, &pid, Some(p), None)?; } Ok(()) } })
            .await?;

        // Changed files → read + hash + AST-chunk in one blocking pass (no per-file await/DB round trips).
        let known = state.db.call({ let pid = pid.clone(); move |c| repo::file_hashes(c, &pid) }).await?;
        let mut pending: Vec<(String, String, Vec<NewChunk>)> = tokio::task::spawn_blocking({
            let (app, pid, root) = (app.clone(), pid.clone(), root.clone());
            move || {
                let total = files.len();
                let mut out = vec![];
                for (i, f) in files.iter().enumerate() {
                    let path = rel(&root, f);
                    if i % 50 == 0 {
                        progress(&app, &pid, "chunk", i, total, format!("Chunking {path}"));
                    }
                    if ast_chunker::skip_file(&path) {
                        continue;
                    }
                    let Some(text) = git_reader::read_text(f) else { continue };
                    let sha = ast_chunker::sha256_hex(&text);
                    if known.get(&path) == Some(&sha) {
                        continue;
                    }
                    let chunks = ast_chunker::chunk_file(&path, &text);
                    out.push((path, sha, chunks));
                }
                out
            }
        })
        .await?;
        stats.files_changed = pending.len();

        // Persist (BM25-searchable immediately); vectors are filled in by the background backfill.
        let total = pending.len();
        while !pending.is_empty() {
            let batch: Vec<_> = pending.drain(..pending.len().min(100)).collect();
            stats.chunks_written += batch.iter().map(|p| p.2.len()).sum::<usize>();
            state
                .db
                .call({
                    let pid = pid.clone();
                    move |c| {
                        let tx = c.transaction()?;
                        for (path, sha, chunks) in &batch {
                            repo::delete_chunks_where(&tx, &pid, Some(path), None)?;
                            repo::insert_chunks(&tx, &pid, chunks, &[])?;
                            repo::record_file(&tx, &pid, path, sha)?;
                        }
                        tx.commit()?;
                        Ok(())
                    }
                })
                .await?;
            progress(app, &pid, "write", total - pending.len(), total, "Writing search index");
        }
        stats.embedded = true;

        // Commits (always refreshed)
        stats.commits = commits.len();
        let commit_chunks: Vec<NewChunk> = commits
            .iter()
            .map(|c| {
                let content = format!(
                    "commit {}\n{}\nAuthor: {}\nFiles: {} (+{} -{})\n{}",
                    c.sha, c.summary, c.author, c.files_changed, c.insertions, c.deletions, c.patch_excerpt
                );
                NewChunk {
                    source_type: "commit",
                    file_path: format!("git:{}", &c.sha[..c.sha.len().min(10)]),
                    language: None,
                    symbol_name: Some(c.summary.clone()),
                    symbol_kind: Some("commit".into()),
                    start_line: 1,
                    end_line: 1,
                    content_hash: ast_chunker::sha256_hex(&content),
                    content,
                }
            })
            .collect();
        state
            .db
            .call({ let pid = pid.clone(); move |c| { let tx = c.transaction()?; repo::delete_chunks_where(&tx, &pid, None, Some("commit"))?; repo::insert_chunks(&tx, &pid, &commit_chunks, &[])?; tx.commit()?; Ok(()) } })
            .await?;
    }

    // Rubrics
    for (i, rp) in rubric_paths.iter().enumerate() {
        progress(app, &pid, "rubric", i, rubric_paths.len(), format!("Parsing rubric {rp}"));
        let path = PathBuf::from(rp);
        let text = tokio::task::spawn_blocking({ let p = path.clone(); move || rubric_parser::read_rubric(&p) }).await??;
        let filename = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| rp.clone());
        let drafts = extract_criteria(app, &filename, &text).await;
        stats.criteria += drafts.len();
        let rchunks = ast_chunker::window_chunks(&format!("rubric:{filename}"), &text, "rubric");
        state
            .db
            .call({
                let pid = pid.clone();
                move |c| {
                    c.execute("DELETE FROM rubric_criteria WHERE project_id=?1 AND source_filename=?2", rusqlite::params![pid, filename])?;
                    repo::delete_chunks_where(c, &pid, Some(&format!("rubric:{filename}")), None)?;
                    repo::insert_chunks(c, &pid, &rchunks, &[])?;
                    for (n, d) in drafts.into_iter().enumerate() {
                        repo::insert_criterion(c, &RubricCriterion {
                            id: format!("R{}-{}", n + 1, &crate::db::new_id()[30..]),
                            project_id: pid.clone(),
                            source_filename: filename.clone(),
                            category: d.category,
                            weight: d.weight,
                            requirement_text: d.requirement_text,
                            acceptance_check: d.acceptance_check,
                            status: "unmet".into(),
                            evidence_notes: None,
                        })?;
                    }
                    Ok(())
                }
            })
            .await?;
    }
    stats.elapsed_ms = t0.elapsed().as_millis();
    progress(app, &pid, "done", 1, 1, format!("Indexed {} chunks in {} ms", stats.chunks_written, stats.elapsed_ms));
    kick_backfill(app);
    Ok(stats)
}

static BACKFILL_RUNNING: AtomicBool = AtomicBool::new(false);
static BACKFILL_DIRTY: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize)]
pub struct EmbedProgress {
    pub done: usize,
    pub total: usize,
    pub paused: bool,
    pub error: Option<String>,
}

/// Start (or re-arm) the single background task that embeds every chunk lacking a vector. Search works on BM25
/// meanwhile and picks up vectors as they land. Called after indexing and once at startup (resumes interrupted runs).
pub fn kick_backfill(app: &AppHandle) {
    BACKFILL_DIRTY.store(true, Ordering::SeqCst);
    if BACKFILL_RUNNING.swap(true, Ordering::SeqCst) {
        return; // running task rescans when it finishes its queue
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = backfill(&app).await {
            let _ = app.emit("embed:progress", EmbedProgress { done: 0, total: 0, paused: false, error: Some(format!("{e:#}")) });
        }
        BACKFILL_RUNNING.store(false, Ordering::SeqCst);
        if BACKFILL_DIRTY.load(Ordering::SeqCst) {
            kick_backfill(&app);
        }
    });
}

async fn backfill(app: &AppHandle) -> anyhow::Result<()> {
    let state = app.state::<AppState>();
    while BACKFILL_DIRTY.swap(false, Ordering::SeqCst) {
        let todo = state.db.call(|c| repo::unembedded_rowids(c)).await?;
        let total = todo.len();
        for (n, ids) in todo.chunks(32).enumerate() {
            // Live overlay owns the CPU: never compete with STT / answer latency.
            while state.live.try_lock().map(|g| g.is_some()).unwrap_or(true) {
                let _ = app.emit("embed:progress", EmbedProgress { done: n * 32, total, paused: true, error: None });
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            let ids = ids.to_vec();
            let rows = state.db.call(move |c| repo::chunk_embed_texts(c, &ids)).await?;
            if rows.is_empty() {
                continue;
            }
            let texts: Vec<String> = rows.iter().map(|r| r.2.clone()).collect();
            let e = state.embedder.clone();
            let embs = tokio::task::spawn_blocking(move || e.embed(&texts)).await??;
            state.db.call(move |c| repo::insert_vectors(c, &rows, &embs)).await?;
            let _ = app.emit("embed:progress", EmbedProgress { done: ((n + 1) * 32).min(total), total, paused: false, error: None });
        }
    }
    Ok(())
}

const CRITERIA_PROMPT: &str = "Decompose this engineering assessment rubric into atomic, independently verifiable criteria. \
Return ONLY JSON: {\"criteria\":[{\"category\":\"Architecture|Security|Testing|Performance|Reliability|Documentation|Code Quality|Other\",\
\"weight\":1.0,\"requirement_text\":\"…\",\"acceptance_check\":\"concrete check a reviewer runs\"}]}. Weight 0.5–3.0 by emphasis.";

pub async fn extract_criteria(app: &AppHandle, filename: &str, text: &str) -> Vec<rubric_parser::DraftCriterion> {
    #[derive(Deserialize)]
    struct Out {
        criteria: Vec<rubric_parser::DraftCriterion>,
    }
    let state = app.state::<AppState>();
    let chain = state.settings().await.providers;
    let req = CompletionRequest {
        model: String::new(),
        messages: vec![ChatMessage::system(CRITERIA_PROMPT, false), ChatMessage::user(format!("Rubric file: {filename}\n\n{}", truncate(text, 24_000)))],
        temperature: 0.1,
        max_tokens: 4096,
        json_schema: Some(serde_json::json!({"type": "object"})),
        web_query: None,
    };
    match crate::llm::complete_typed::<Out>(&chain, state.auth.as_ref(), req).await {
        Ok(o) if !o.criteria.is_empty() => o.criteria,
        Ok(_) | Err(_) => rubric_parser::heuristic_criteria(text),
    }
}

pub fn truncate(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Hybrid retrieval with local query embedding (falls back to BM25 if the embedder is unavailable).
pub async fn retrieve(state: &AppState, project_id: &str, query: &str, top_k: usize) -> anyhow::Result<(Vec<SearchHit>, f64, f64)> {
    retrieve_inner(state, Some(project_id.to_string()), query, top_k).await
}

/// Cross-project retrieval over every indexed repo (Mode B multi-bound context).
pub async fn retrieve_all(state: &AppState, query: &str, top_k: usize) -> anyhow::Result<(Vec<SearchHit>, f64, f64)> {
    retrieve_inner(state, None, query, top_k).await
}

async fn retrieve_inner(state: &AppState, project_id: Option<String>, query: &str, top_k: usize) -> anyhow::Result<(Vec<SearchHit>, f64, f64)> {
    let t0 = std::time::Instant::now();
    let e = state.embedder.clone();
    let q = query.to_string();
    let emb = tokio::task::spawn_blocking(move || e.embed_one(&q)).await?.ok();
    let embed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let t1 = std::time::Instant::now();
    let q = query.to_string();
    let hits = state
        .db
        .call(move |c| match &project_id {
            Some(pid) => hybrid_rag::search(c, pid, &q, emb.as_deref(), SearchMode::Hybrid, top_k),
            None => hybrid_rag::search_all(c, &q, emb.as_deref(), SearchMode::Hybrid, top_k),
        })
        .await?;
    Ok((hits, embed_ms, t1.elapsed().as_secs_f64() * 1000.0))
}

const ASK_PROMPT: &str = "You are a senior engineer answering questions about the user's project and anything beyond it. Use the retrieved project code for project-specific answers and cite it as `path:line`; never invent project details. For anything outside the repo (languages, libraries, APIs, versions, best practices, news) use live web search results and your own knowledge, citing sources as [n] or by site name. Lead with the direct answer, then specifics. Markdown.";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AskTurn {
    pub question: String,
    pub answer: String,
}

/// Free-form Q&A: repo RAG (when a project is open) + live web search + the last few turns for follow-ups.
pub async fn ask_request(state: &AppState, project_id: Option<&str>, question: &str, history: &[AskTurn], deep: bool) -> anyhow::Result<CompletionRequest> {
    let hits = match project_id {
        Some(pid) => retrieve(state, pid, question, 8).await.map(|r| r.0).unwrap_or_default(),
        None => vec![],
    };
    let mut messages = vec![ChatMessage::system(ASK_PROMPT, true)];
    for t in history.iter().rev().take(4).rev() {
        messages.push(ChatMessage::user(t.question.clone()));
        messages.push(ChatMessage { role: "assistant".into(), content: truncate(&t.answer, 4000).into(), cache_control: false, attachments: vec![] });
    }
    let ctx = if hits.is_empty() { "(none)".to_string() } else { format_hits(&hits, 24_000) };
    messages.push(ChatMessage::user(format!("## Retrieved project code
{ctx}

## Question
{question}")));
    let web_query = state.settings().await.web_search.then(|| crate::llm::web::WebQuery::from_question(question, deep));
    Ok(CompletionRequest { model: String::new(), messages, temperature: 0.2, max_tokens: 2048, json_schema: None, web_query })
}

pub fn format_hits(hits: &[SearchHit], max_chars: usize) -> String {
    let mut out = String::new();
    for h in hits {
        let proj = if h.project_name.is_empty() { String::new() } else { format!("[{}] ", h.project_name) };
        let block = format!(
            "### {}{}:{}-{} {}\n```\n{}\n```\n",
            proj,
            h.file_path,
            h.start_line,
            h.end_line,
            h.symbol_name.clone().unwrap_or_default(),
            truncate(&h.content, 2500)
        );
        if out.len() + block.len() > max_chars {
            break;
        }
        out.push_str(&block);
    }
    out
}

fn criteria_block(cs: &[RubricCriterion]) -> String {
    cs.iter()
        .map(|c| format!("- [{}] ({}, w={}, status={}) {} — check: {}", c.id, c.category, c.weight, c.status, c.requirement_text, c.acceptance_check))
        .collect::<Vec<_>>()
        .join("\n")
}

const PLAN_PROMPT: &str = "You are a staff engineer planning a take-home assessment implementation. Produce a Markdown \
implementation plan: ordered steps, each mapping explicitly to rubric IDs in brackets (e.g. [R3-…]), naming target files/modules \
from the provided code, dependencies between steps, and a 'Trade-offs' section. Every rubric criterion must be covered or \
explicitly deferred with a reason. Be concrete and concise.";

pub async fn plan_request(state: &AppState, project_id: &str, focus: &[String]) -> anyhow::Result<CompletionRequest> {
    let pid = project_id.to_string();
    let mut criteria = state.db.call(move |c| repo::criteria(c, &pid)).await?;
    if !focus.is_empty() {
        criteria.retain(|c| focus.contains(&c.id));
    }
    let query = criteria.iter().map(|c| c.requirement_text.as_str()).collect::<Vec<_>>().join(" ");
    let (hits, _, _) = retrieve(state, project_id, if query.is_empty() { "architecture main entry" } else { &query }, 12).await?;
    Ok(CompletionRequest {
        model: String::new(),
        messages: vec![
            ChatMessage::system(PLAN_PROMPT, true),
            ChatMessage::user(format!("## Rubric criteria\n{}\n\n## Relevant code\n{}", criteria_block(&criteria), format_hits(&hits, 40_000))),
        ],
        temperature: 0.2,
        max_tokens: 4096,
        json_schema: None,
        web_query: None,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditFinding {
    pub severity: String,
    pub category: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub line: Option<i64>,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub rubric_ids: Vec<String>,
    #[serde(default)]
    pub suggested_patch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RubricUpdate {
    pub id: String,
    pub status: String,
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuditReport {
    pub summary: String,
    pub findings: Vec<AuditFinding>,
    #[serde(default)]
    pub rubric_updates: Vec<RubricUpdate>,
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default)]
    pub patch_artifact_id: Option<String>,
    #[serde(default)]
    pub patch_validation: Option<super::patch_exporter::ValidationReport>,
    #[serde(default)]
    pub diff_text: String,
}

const AUDIT_PROMPT: &str = "You are a production-hardening reviewer. Audit the diff (and surrounding code) against: \
(a) rubric coverage gaps, (b) concurrency/race conditions, (c) rate limiting & retry idempotency, (d) error boundaries & resource \
leaks, (e) OWASP/input validation. Return ONLY JSON: {\"summary\":\"…\",\"findings\":[{\"severity\":\"blocker|major|minor|nit\",\
\"category\":\"rubric_gap|concurrency|rate_limit_idempotency|error_boundary|security\",\"file\":\"path\",\"line\":123,\"title\":\"…\",\
\"detail\":\"…\",\"rubric_ids\":[\"…\"],\"suggested_patch\":\"optional unified diff with ---/+++ a/ b/ headers and @@ hunks, exact \
context lines copied from the code\"}],\"rubric_updates\":[{\"id\":\"rubric id\",\"status\":\"unmet|partial|met\",\"evidence\":\"…\"}]}";

/// Hardening & diff audit (FR-A5) → artifact + optional validated .patch artifact (FR-A6).
pub async fn audit_diff(app: &AppHandle, project_id: &str, mode: git_reader::DiffMode, base_ref: Option<String>) -> anyhow::Result<AuditReport> {
    let state = app.state::<AppState>();
    let pid = project_id.to_string();
    let summary = state.db.call({ let pid = pid.clone(); move |c| repo::summary(c, &pid) }).await?;
    let root = PathBuf::from(summary.repo_path.clone().ok_or_else(|| anyhow::anyhow!("project has no repository"))?);
    let diff_text = tokio::task::spawn_blocking({ let root = root.clone(); move || -> anyhow::Result<String> { git_reader::diff(&git_reader::open(&root)?, mode, base_ref.as_deref()) } }).await??;
    let criteria = state.db.call({ let pid = pid.clone(); move |c| repo::criteria(c, &pid) }).await?;
    let probe = if diff_text.trim().is_empty() { "error handling retry idempotency validation".to_string() } else { truncate(&diff_text, 2000).to_string() };
    let (hits, _, _) = retrieve(&state, project_id, &probe, 10).await?;
    let chain = state.settings().await.providers;
    let req = CompletionRequest {
        model: String::new(),
        messages: vec![
            ChatMessage::system(AUDIT_PROMPT, true),
            ChatMessage::user(format!(
                "## Rubric\n{}\n\n## Diff ({mode:?})\n```diff\n{}\n```\n\n## Related code\n{}",
                criteria_block(&criteria),
                if diff_text.trim().is_empty() { "(no changes — audit the related code instead)" } else { truncate(&diff_text, 60_000) },
                format_hits(&hits, 30_000)
            )),
        ],
        temperature: 0.1,
        max_tokens: 8192,
        json_schema: Some(serde_json::json!({"type": "object"})),
        web_query: None,
    };
    let mut report: AuditReport = crate::llm::complete_typed(&chain, state.auth.as_ref(), req).await?;
    report.diff_text = diff_text;

    let md = render_audit_md(&report);
    let patch_src: String = report.findings.iter().filter_map(|f| f.suggested_patch.clone()).collect::<Vec<_>>().join("\n");
    let validation = (!patch_src.trim().is_empty()).then(|| super::patch_exporter::repair_and_validate(&root, &patch_src));
    let meta = serde_json::json!({
        "severity_counts": count_by(&report.findings, |f| f.severity.clone()),
        "rubric_ids": report.findings.iter().flat_map(|f| f.rubric_ids.clone()).collect::<Vec<_>>(),
    });
    let (rep_updates, val2) = (report.rubric_updates.clone(), validation.clone());
    let (aid, patch_id) = state
        .db
        .call(move |c| {
            let a = repo::insert_artifact(c, &pid, "hardening_audit", "Hardening & Diff Audit", &md, Some(&meta))?;
            for u in &rep_updates {
                if matches!(u.status.as_str(), "unmet" | "partial" | "met") {
                    repo::update_criterion_status(c, &u.id, &u.status, u.evidence.as_deref())?;
                }
            }
            let p = match &val2 {
                Some(v) if !v.normalized_patch.is_empty() => Some(
                    repo::insert_artifact(c, &pid, "patch", "Hardening fixes", &v.normalized_patch, Some(&serde_json::json!({"files": v.files, "valid": v.valid, "issues": v.issues})))?.id,
                ),
                _ => None,
            };
            Ok((a.id, p))
        })
        .await?;
    report.artifact_id = Some(aid);
    report.patch_artifact_id = patch_id;
    report.patch_validation = validation;
    Ok(report)
}

fn count_by<T>(v: &[T], key: impl Fn(&T) -> String) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for x in v {
        let k = key(x);
        let n = m.get(&k).and_then(|v| v.as_u64()).unwrap_or(0) + 1;
        m.insert(k, n.into());
    }
    m.into()
}

pub fn render_audit_md(r: &AuditReport) -> String {
    let mut s = format!("# Hardening & Diff Audit\n\n{}\n\n", r.summary);
    for sev in ["blocker", "major", "minor", "nit"] {
        let fs: Vec<_> = r.findings.iter().filter(|f| f.severity == sev).collect();
        if fs.is_empty() {
            continue;
        }
        s.push_str(&format!("## {} ({})\n", sev.to_uppercase(), fs.len()));
        for f in fs {
            s.push_str(&format!(
                "- **{}** `{}{}` _{}_ {}\n  {}\n",
                f.title,
                f.file,
                f.line.map(|l| format!(":{l}")).unwrap_or_default(),
                f.category,
                if f.rubric_ids.is_empty() { String::new() } else { format!("[{}]", f.rubric_ids.join(", ")) },
                f.detail
            ));
        }
    }
    s
}

const REVIEW_PROMPT: &str = "You are a senior reviewer. Review the diff and output line-anchored comments ready to paste into a \
GitHub/GitLab PR review. Format each as: `**[blocker|major|nit|praise]** path:line — comment` with a suggested fix where useful \
(```suggestion blocks allowed). Group by file. End with a 2-line overall verdict.";

const EMAIL_PROMPT: &str = "Write a concise, jargon-free stakeholder email (subject line + body) summarising engineering status \
from the provided audit, rubric status and diff. Make trade-offs and open risks explicit in plain language. Tone: ";

pub async fn review_or_email_request(state: &AppState, project_id: &str, kind: &str, input_diff: &str, tone: Option<&str>) -> anyhow::Result<CompletionRequest> {
    let pid = project_id.to_string();
    let (criteria, arts) = state.db.call(move |c| Ok((repo::criteria(c, &pid)?, repo::artifacts(c, &pid)?))).await?;
    let latest_audit = arts.iter().find(|a| a.artifact_type == "hardening_audit").map(|a| a.content.clone()).unwrap_or_default();
    let (system, user) = if kind == "client_email" {
        (
            format!("{EMAIL_PROMPT}{}.", tone.unwrap_or("Release Readiness")),
            format!("## Rubric status\n{}\n\n## Latest audit\n{}\n\n## Diff\n{}", criteria_block(&criteria), truncate(&latest_audit, 12_000), truncate(input_diff, 20_000)),
        )
    } else {
        let (hits, _, _) = retrieve(state, project_id, truncate(input_diff, 2000), 8).await?;
        (
            REVIEW_PROMPT.to_string(),
            format!("## Diff\n```diff\n{}\n```\n\n## Surrounding code\n{}", truncate(input_diff, 60_000), format_hits(&hits, 20_000)),
        )
    };
    Ok(CompletionRequest { model: String::new(), messages: vec![ChatMessage::system(system, true), ChatMessage::user(user)], temperature: 0.3, max_tokens: 4096, json_schema: None, web_query: None })
}

/// Freeze the Architectural Brief (rubric checklist, key commits, trade-offs, top symbols) for prompt-cached Mode B.
pub async fn freeze_brief(state: &AppState, project_id: &str) -> anyhow::Result<(String, String)> {
    let pid = project_id.to_string();
    let brief = state
        .db
        .call(move |c| {
            let s = repo::summary(c, &pid)?;
            let crit = repo::criteria(c, &pid)?;
            let commits = repo::commit_chunks(c, &pid, 12)?;
            let syms = repo::top_symbols(c, &pid, 25)?;
            let arts = repo::artifacts(c, &pid)?;
            let mut b = format!("# Project Brief: {}\nRepo: {} @ {}\n\n## Rubric checklist\n", s.name, s.repo_path.unwrap_or_default(), s.git_head_sha.unwrap_or_default());
            for cr in &crit {
                let mark = match cr.status.as_str() { "met" => "x", "partial" => "~", _ => " " };
                b.push_str(&format!("- [{mark}] {} {}: {}\n", cr.id, cr.category, cr.requirement_text));
            }
            b.push_str("\n## Key commits\n");
            for c in &commits {
                let head: Vec<&str> = c.lines().take(4).collect();
                b.push_str(&format!("- {}\n", head.join(" | ")));
            }
            b.push_str("\n## Top symbols\n");
            for (f, sym, a, z) in &syms {
                b.push_str(&format!("- `{sym}` — {f}:{a}-{z}\n"));
            }
            for kind in ["plan", "hardening_audit"] {
                if let Some(a) = arts.iter().find(|a| a.artifact_type == kind) {
                    b.push_str(&format!("\n## Latest {kind} (excerpt)\n{}\n", truncate(&a.content, 3000)));
                }
            }
            Ok(b)
        })
        .await?;
    let hash = ast_chunker::sha256_hex(&brief);
    let (pid, b2, h2) = (project_id.to_string(), brief.clone(), hash.clone());
    state.db.call(move |c| repo::set_brief(c, &pid, &b2, &h2)).await?;
    Ok((brief, hash))
}

/// Multi-project brief for Mode B: every indexed repo's brief, budget-split, under a
/// projects index header. Lets the overlay answer about any repo without pre-selection;
/// per-question grounding still comes from cross-project retrieval (`retrieve_all`).
pub async fn freeze_multi_brief(state: &AppState) -> anyhow::Result<(String, String)> {
    let projects = state.db.call(|c| repo::list(c)).await?;
    if projects.is_empty() {
        return Ok((String::new(), String::new()));
    }
    let per = (8000 / projects.len()).max(500);
    let mut b = format!(
        "# Projects Index — all {} indexed repos\nAnswer from the relevant project's section and cite as project:path:line. If the question names a repo that is not listed, say it is not indexed.\n",
        projects.len()
    );
    for p in &projects {
        let (brief, _) = freeze_brief(state, &p.id).await.unwrap_or_default();
        b.push_str(&format!("\n## {} ({} chunks)\n{}\n", p.name, p.chunk_count, truncate(&brief, per)));
    }
    let hash = ast_chunker::sha256_hex(&b);
    Ok((b, hash))
}
