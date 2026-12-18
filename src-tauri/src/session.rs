//! Mode B runtime: stealth overlay lifecycle, dual-channel audio → VAD → STT router, question detection,
//! speculative RAG, screen OCR loop, answer generation and telemetry. Nothing here runs until `launch` is called.
use crate::db::hybrid_rag::{SearchHit, SpeculativeCache};
use crate::db::{new_id, now_ms};
use crate::llm::{AuthCredentialProvider, ChatMessage, CompletionRequest, MediaAttachment};
use crate::state::{spawn_llm_stream, AppState, Mode, StreamOutcome};
use crate::stt::{self, vad, AudioFrame, SpeakerChannel, SttPreference, TranscriptDelta, FRAME, RATE};
use crate::telemetry::collector::{self, TelemetryEvent};
use crate::win32::{bootstrap, hotkeys, screen_ocr, stealth, wasapi};
use ringbuf::traits::{Consumer, Split};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSession {
    pub id: String,
    pub project_id: Option<String>,
    pub mode: String,
    pub stt_backend: String,
    pub llm_provider: String,
    pub llm_model: String,
    pub started_at: i64,
    pub brief_hash: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScreenContext {
    pub window_title: String,
    pub text: String,
    pub captured_at: i64,
    pub phash: u64,
    pub ocr_ms: f64,
    /// Page URL when the context came from browser DOM extraction (CDP).
    #[serde(default)]
    pub url: String,
    /// "dom" | "ocr" — which channel produced this context.
    #[serde(default)]
    pub source: String,
    /// Exact editor contents (Monaco model / Ace / CodeMirror / ...) for DOM contexts.
    #[serde(default)]
    pub editor: String,
    #[serde(default)]
    pub editor_kind: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LiveStatus {
    pub session: Option<LiveSession>,
    pub stt_backend: HashMap<String, String>,
    pub stt_error: Option<String>,
    pub vad: String,
    pub ocr: String,
    pub screen_title: Option<String>,
    pub screen_chars: usize,
    pub auto_answer: bool,
    pub hotkey_errors: Vec<String>,
    pub dropped_frames: u64,
    pub audio_recoveries: u64,
    pub jitter_ms: f64,
    pub answering: bool,
    pub last_question: Option<String>,
    /// Bound project display name, when the session launched bound (HUD badge).
    pub project_name: Option<String>,
    pub mic_muted: bool,
}

struct Seg {
    speaker: SpeakerChannel,
    text: String,
    at: Instant,
}

pub struct LiveRuntime {
    pub session: LiveSession,
    brief: Option<String>,
    stop: Arc<AtomicBool>,
    tasks: Vec<tauri::async_runtime::JoinHandle<()>>,
    screen: Arc<RwLock<ScreenContext>>,
    history: Arc<Mutex<VecDeque<i16>>>,
    segs: Arc<Mutex<VecDeque<Seg>>>,
    partial: Arc<Mutex<String>>,
    spec: Arc<SpeculativeCache>,
    triggers_paused: AtomicBool,
    stats: Vec<Arc<wasapi::AudioStats>>,
    status: Arc<Mutex<LiveStatus>>,
    current_stream: Mutex<Option<String>>,
    /// Session Q/A memory for follow-ups ("and why not X?"), newest last, capped at 6.
    qa: Arc<Mutex<VecDeque<(String, String)>>>,
    relay: Option<Arc<crate::net_relay::Relay>>,
}

fn emit_status(app: &AppHandle, st: &Arc<Mutex<LiveStatus>>) {
    if let Ok(s) = st.lock() {
        let _ = app.emit("session:status", s.clone());
    }
}

pub fn emit_stealth(app: &AppHandle) {
    if let Ok(s) = app.state::<AppState>().stealth.lock() {
        let _ = app.emit("stealth:status", s.clone());
    }
}

fn update_stealth(app: &AppHandle, f: impl FnOnce(&mut stealth::StealthStatus)) {
    if let Ok(mut s) = app.state::<AppState>().stealth.lock() {
        f(&mut s);
    }
    emit_stealth(app);
}

/// Install capture exclusion on the overlay's top-level HWND (on the UI thread) and verify it.
///
/// Both the UI-thread round trip and `assert_all` are blocking Win32 work (`recv_timeout` waits up
/// to 3 s); they run on the blocking pool so a slow DWM cannot stall the async runtime.
async fn install_stealth(app: &AppHandle) -> anyhow::Result<bool> {
    let win = app.get_webview_window("overlay").ok_or_else(|| anyhow::anyhow!("overlay window missing"))?;
    let raw = win.hwnd()?.0 as isize;
    app.state::<AppState>().overlay_hwnd.store(raw, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let app2 = app.clone();
    app.run_on_main_thread(move || {
        let app3 = app2.clone();
        let ok = stealth::install(raw, move |ok| {
            update_stealth(&app3, |s| {
                if !s.excluded_from_capture && ok {
                    s.dwm_recovery_count += 1;
                }
                s.excluded_from_capture = ok;
                s.last_verified_unix_ms = now_ms();
            });
        });
        let _ = tx.send(ok);
    })?;
    let locked = tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(3)).unwrap_or(false))
        .await
        .unwrap_or(false);
    // The install path only tries once; reconcile all tracked top-levels here before the first
    // show. The window is still hidden, so judge visibility-tolerantly: the watchdog re-verifies
    // within 700 ms of the show and hides on a genuine refusal.
    let reconciled = tokio::task::spawn_blocking(|| {
        stealth::assert_all();
        crate::win32::affinity::verify_visible(&tracked_hwnds())
    })
    .await
    .unwrap_or(false);
    Ok(locked || reconciled)
}

/// `--require-green` (set by `main.rs` as `AEGISDESK_REQUIRE_GREEN=1`): refuse the first show
/// unless every tracked top-level window is OS-verified excluded from capture.
fn require_green() -> bool {
    std::env::var("AEGISDESK_REQUIRE_GREEN").map(|v| v == "1").unwrap_or(false)
}

fn tracked_hwnds() -> Vec<windows::Win32::Foundation::HWND> {
    stealth::tracked_hwnds().iter().map(|&r| stealth::hwnd(r)).collect()
}

/// Publish the overlay's physical screen rect and opacity to the capture-hook shared page.  Called
/// on every move/resize/DPI change and after visibility toggles; a no-op before `install_stealth`
/// has recorded the HWND.
pub fn publish_overlay_geometry(app: &AppHandle) {
    let state = app.state::<AppState>();
    let hwnd = state.overlay_hwnd.load(Ordering::Relaxed);
    if hwnd == 0 {
        return;
    }
    let Some(win) = app.get_webview_window("overlay") else { return };
    // CapturePreview returns the webview viewport, i.e. the client area. Use the inner rect so the
    // composited HUD lands exactly where the user sees it; fall back to the outer rect if the
    // platform cannot report it.
    let (pos, size) = match (win.inner_position(), win.inner_size()) {
        (Ok(pos), Ok(size)) => (pos, size),
        _ => match (win.outer_position(), win.outer_size()) {
            (Ok(pos), Ok(size)) => (pos, size),
            _ => return,
        },
    };
    let alpha = state.stealth.lock().map(|s| s.opacity).unwrap_or(1.0);
    crate::win32::capture::publish(hwnd, pos.x, pos.y, size.width as i32, size.height as i32, alpha);
}

pub async fn launch(app: &AppHandle, project_id: Option<String>, pref: SttPreference, standalone: bool) -> anyhow::Result<LiveSession> {
    // Router watchdog: if the loopback OmniRoute died since startup, restart it
    // non-blocking so the first answer doesn't cascade through dead providers.
    tauri::async_runtime::spawn(async { crate::ensure_omniroute().await });
    let state = app.state::<AppState>();
    if let Some(rt) = state.live.lock().await.as_ref() {
        return Ok(rt.session.clone());
    }
    let settings = state.settings().await;
    // Auto-bind: tray/CLI launches pass None and should still get repo context from the
    // last bound project; only an explicit standalone launch (workspace secondary button)
    // opts out. A deleted project falls back to standalone rather than failing the launch.
    // Binding model: an explicit project id binds that one repo; no id (tray/CLI) binds
    // EVERY indexed repo (multi-project brief + cross-project RAG) so the interviewer can
    // switch repos mid-session without relaunching; explicit standalone opts out entirely.
    let (project_id, project_name, multi) = match project_id {
        Some(id) => {
            let lookup = id.clone();
            let name = state
                .db
                .call(move |c| Ok(crate::db::project_repo::summary(c, &lookup).map(|p| p.name).ok()))
                .await
                .ok()
                .flatten();
            (Some(id), name, false)
        }
        None if !standalone => {
            let projects = state
                .db
                .call(|c| crate::db::project_repo::list(c))
                .await
                .unwrap_or_default();
            if projects.is_empty() {
                (None, None, false)
            } else {
                (None, Some(format!("All projects ({})", projects.len())), true)
            }
        }
        None => (None, None, false),
    };
    if let Some(pid) = &project_id {
        if settings.last_project_id.as_deref() != Some(pid.as_str()) {
            let mut s2 = settings.clone();
            s2.last_project_id = Some(pid.clone());
            let _ = state.db.call(move |c| crate::db::project_repo::set_setting::<crate::state::AppSettings>(c, "app", &s2)).await;
        }
    }
    let cfg = crate::config::load();
    let (brief, brief_hash) = match (&project_id, multi) {
        (Some(pid), _) => {
            let (b, h) = crate::workspace::engine::freeze_brief(&state, pid).await?;
            (Some(b), Some(h))
        }
        (None, true) => {
            let (b, h) = crate::workspace::engine::freeze_multi_brief(&state).await.unwrap_or_default();
            if b.is_empty() { (None, None) } else { (Some(b), Some(h)) }
        }
        (None, false) => (None, None),
    };
    let first = settings.providers.iter().find(|p| p.enabled).cloned();
    let session = LiveSession {
        id: new_id(),
        project_id: project_id.clone(),
        mode: if project_id.is_some() || multi { "bound" } else { "standalone" }.into(),
        stt_backend: format!("{pref:?}").to_lowercase(),
        llm_provider: first.as_ref().map(|p| p.label.clone()).unwrap_or_default(),
        llm_model: first.as_ref().map(|p| p.model.clone()).unwrap_or_default(),
        started_at: now_ms(),
        brief_hash,
    };
    let s2 = session.clone();
    state
        .db
        .call(move |c| {
            c.execute(
                "INSERT INTO live_sessions(id,project_id,mode,stt_backend,llm_provider,llm_model,started_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                rusqlite::params![s2.id, s2.project_id, s2.mode, s2.stt_backend, s2.llm_provider, s2.llm_model, s2.started_at],
            )?;
            Ok(())
        })
        .await?;

    // The workspace advertises itself in the taskbar and in its title; get it off screen.
    if let Some(w) = app.get_webview_window("workspace") {
        let _ = w.hide();
    }
    if !crate::win32::inject::dll_present() {
        let _ = app.emit("app:error", "capture hook DLL missing: GDI/DXGI capture will see the HUD".to_string());
    }
    let overlay = app.get_webview_window("overlay").ok_or_else(|| anyhow::anyhow!("overlay window missing"))?;
    if let Ok(Some(m)) = overlay.current_monitor() {
        // Top-centre, like Cluely; the HUD sizes its own height to content.
        let w = (560.0 * m.scale_factor()) as i32;
        let _ = overlay.set_size(tauri::LogicalSize::new(560.0, 60.0));
        let _ = overlay.set_position(tauri::PhysicalPosition::new(m.position().x + (m.size().width as i32 - w) / 2, m.position().y + (16.0 * m.scale_factor()) as i32));
    }
    // Apply affinity BEFORE first show so the HUD never appears in a capture.
    let locked = install_stealth(app).await?;
    update_stealth(app, |s| {
        s.excluded_from_capture = locked;
        s.panic_hidden = false;
        s.opacity = settings.hud_opacity;
        s.last_verified_unix_ms = now_ms();
    });
    // Arm the capture hook before the first show.  `set_live` creates the shared page the DLL
    // reads; the injector then arms itself in browsers/recorders already running.
    crate::win32::capture::set_live(crate::config::composite(&cfg));
    publish_overlay_geometry(app);
    crate::win32::inject::start();
    let _ = app.emit("hook:status", crate::win32::inject::sweep());
    // Kernel driver (optional): hide this process only when the driver is present *and*
    // its hooks are installed; otherwise stay visible rather than half-hide.
    if cfg.kernel.unwrap_or(false) {
        if crate::win32::kernel::available() && crate::win32::kernel::hooks_installed() {
            if cfg.hide_process.unwrap_or(true) {
                crate::win32::kernel::hide_self();
            }
        } else {
            tracing::warn!("kernel driver not available; process stays visible");
        }
    }
    // Loopback relay (optional): `start()` binds listeners and spawns accept loops, so
    // awaiting it returns immediately — awaiting a spawned handle would hang launch.
    let relay = if cfg.relay.unwrap_or(false) {
        match crate::net_relay::start(crate::net_relay::HOSTS).await {
            Ok(r) => {
                tracing::info!("net relay listening on loopback: {:?}", r.map);
                Some(r)
            }
            Err(e) => {
                tracing::warn!("net relay failed to start: {e:#}");
                None
            }
        }
    } else {
        None
    };
    // `--require-green` gate: refuse the first show unless every tracked top-level window
    // is verified excluded. Judged pre-show (window still hidden, affinity reads 0x0 with
    // no DWM surface), so this is visibility-tolerant like the watchdog, which re-verifies
    // within 700 ms of the show and hides on a genuine refusal. Session still runs unseen.
    let green = !require_green() || crate::win32::affinity::verify_visible(&tracked_hwnds());
    if !green {
        eprintln!("AEGISDESK_GATE=blocked");
        tracing::error!("AEGISDESK_GATE=blocked: --require-green and capture exclusion is not verified");
    }
    if (locked || !settings.safety_autohide) && green {
        overlay.show()?;
    } else {
        // Nothing is on screen, so injected captures must not paint a hidden HUD.
        crate::win32::capture::set_live(false);
    }
    // Start the pixel publisher after the first show: `CapturePreview` on a webview that has never
    // been presented can fail, and four consecutive failures would count a spurious red fault.
    crate::win32::hud_capture::start(app);
    state.set_mode(if project_id.is_some() { Mode::ModeBBound } else { Mode::ModeBStandalone });
    bootstrap::keep_awake(true);
    let hotkey_errors = hotkeys::register(app);
    // Dead bindings go on the tray tooltip so a collision is visible before an
    // interview (the tray reappears on Restore), not discovered during one.
    if !hotkey_errors.is_empty() {
        tracing::warn!("unbound hotkeys: {:?}", hotkey_errors);
        if let Some(t) = app.tray_by_id("main") {
            let tip = format!("{} — hotkeys unavailable: {}", bootstrap::display_name(), hotkey_errors.join("; "));
            let _ = t.set_tooltip(Some(tip));
        }
    }
    // Hide the tray only once hotkeys (including Ctrl+Shift+Q Restore) are armed.
    if let Some(t) = app.tray_by_id("main") {
        let _ = t.set_visible(false);
    }

    let status = Arc::new(Mutex::new(LiveStatus {
        session: Some(session.clone()),
        auto_answer: settings.auto_answer,
        hotkey_errors,
        project_name,
        ..Default::default()
    }));
    let stop = Arc::new(AtomicBool::new(false));
    let mut rt = LiveRuntime {
        session: session.clone(),
        brief,
        stop: stop.clone(),
        tasks: vec![],
        screen: Arc::new(RwLock::new(ScreenContext::default())),
        history: Arc::new(Mutex::new(VecDeque::with_capacity(RATE as usize * 30))),
        segs: Arc::new(Mutex::new(VecDeque::new())),
        partial: Arc::new(Mutex::new(String::new())),
        spec: Arc::new(SpeculativeCache::default()),
        triggers_paused: AtomicBool::new(false),
        stats: vec![],
        status: status.clone(),
        current_stream: Mutex::new(None),
        qa: Arc::new(Mutex::new(VecDeque::new())),
        relay,
    };

    // 700 ms affinity watchdog (PRD §4.3 StealthDegraded → ReassertAffinity).  The reconciler knows
    // every owned top-level, not just the original overlay handle, and retries off the async thread.
    {
        let (app2, stop2) = (app.clone(), stop.clone());
        rt.tasks.push(tauri::async_runtime::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_millis(700));
            while !stop2.load(Ordering::Relaxed) {
                iv.tick().await;
                let st = app2.state::<AppState>();
                let hidden = st.stealth.lock().map(|s| s.panic_hidden).unwrap_or(false);
                if hidden {
                    continue;
                }
                // Fail-closed gate (visible windows, see affinity::verify_visible): verify
                // first; only if verification fails, re-assert (via the tracked-window
                // reconciler, which retries and prunes dead handles) and report every
                // visible window that still refused. Windows that refused are degraded —
                // hide rather than show an unexcluded HUD. Hidden windows (peek-only
                // presets keep the HUD down most of the time) read affinity 0x0 with no
                // DWM surface and must not read as degraded — unlike --require-green,
                // which gates the first show and stays on verify_all.
                // HWND is not Send; move the raw handles and rebuild them on the blocking thread.
                let tracked_raw = stealth::tracked_hwnds();
                let (ok, bad) = tokio::task::spawn_blocking(move || {
                    let tracked: Vec<windows::Win32::Foundation::HWND> =
                        tracked_raw.iter().map(|&r| stealth::hwnd(r)).collect();
                    if crate::win32::affinity::verify_visible(&tracked) {
                        (true, Vec::new())
                    } else {
                        stealth::assert_all();
                        let bad: Vec<isize> = tracked
                            .iter()
                            .filter(|&&h| {
                                crate::win32::affinity::is_visible(h) && !crate::win32::affinity::is_excluded(h)
                            })
                            .map(|h| h.0 as isize)
                            .collect();
                        (bad.is_empty(), bad)
                    }
                })
                .await
                .unwrap_or((false, Vec::new()));
                if !bad.is_empty() {
                    if let Some(w) = app2.get_webview_window("overlay") {
                        let _ = w.hide();
                    }
                    let _ = app2.emit("stealth:degraded", bad);
                    if st.settings().await.safety_autohide {
                        update_stealth(&app2, |s| s.panic_hidden = true);
                    }
                }
                update_stealth(&app2, |s| {
                    if !s.excluded_from_capture && ok {
                        s.dwm_recovery_count += 1;
                    }
                    s.excluded_from_capture = ok;
                    s.last_verified_unix_ms = now_ms();
                });
            }
        }));
    }

    // Audio channels
    let (tx_delta, rx_delta) = tokio::sync::mpsc::channel::<TranscriptDelta>(256);
    let mut channels = vec![SpeakerChannel::Interviewer];
    if settings.capture_candidate_mic {
        channels.push(SpeakerChannel::Candidate);
    }
    let sidecar = state.sidecar(app);
    if let Ok(mut m) = sidecar.model_file.lock() {
        *m = settings.whisper_model.clone();
    }
    for ch in channels {
        let rb = ringbuf::HeapRb::<i16>::new(RATE as usize * 30);
        let (prod, mut cons) = rb.split();
        let stats = Arc::new(wasapi::AudioStats::default());
        rt.stats.push(stats.clone());
        let app_ev = app.clone();
        let status_ev = status.clone();
        let on_event: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |msg: String| {
            if let Ok(mut s) = status_ev.lock() {
                s.stt_error = Some(msg);
            }
            emit_status(&app_ev, &status_ev);
        });
        // ponytail: capture thread is not joined on close; it observes `stop` within 10 ms and exits on its own.
        let _capture = wasapi::spawn_capture(ch, prod, stop.clone(), stats, on_event);
        let (ftx, frx) = tokio::sync::mpsc::channel::<AudioFrame>(1024);
        let (stop_p, hist, models, status_p, mic_muted) = (
            stop.clone(),
            rt.history.clone(),
            state.models_dir.clone(),
            status.clone(),
            state.mic_muted.clone(),
        );
        std::thread::Builder::new().name(format!("vad-{ch:?}")).spawn(move || {
            let mut vad = vad::Vad::load(&models);
            if let Ok(mut s) = status_p.lock() {
                s.vad = vad.kind().into();
            }
            let mut frame = vec![0i16; FRAME];
            let mut filled = 0;
            while !stop_p.load(Ordering::Relaxed) {
                let n = cons.pop_slice(&mut frame[filled..]);
                filled += n;
                if filled < FRAME {
                    if n == 0 {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    continue;
                }
                filled = 0;
                // Self-mute: drain candidate frames before VAD/STT so nothing is transcribed.
                if ch == SpeakerChannel::Candidate && mic_muted.load(Ordering::Relaxed) {
                    continue;
                }
                if ch == SpeakerChannel::Interviewer {
                    if let Ok(mut h) = hist.lock() {
                        h.extend(frame.iter().copied());
                        let excess = h.len().saturating_sub(RATE as usize * 30);
                        h.drain(..excess);
                    }
                }
                let speech = vad.is_speech(&frame);
                if ftx.blocking_send(AudioFrame { pcm: frame.clone(), speech }).is_err() {
                    break;
                }
            }
        })?;
        let chain = stt::build_chain(pref, state.auth.as_ref(), sidecar.clone()).await;
        let (app_sw, status_sw) = (app.clone(), status.clone());
        let on_switch: stt::SwitchFn = Arc::new(move |ch, engine, err| {
            if let Ok(mut s) = status_sw.lock() {
                s.stt_backend.insert(ch.as_str().into(), engine.into());
                if err.is_some() {
                    s.stt_error = err;
                }
            }
            emit_status(&app_sw, &status_sw);
        });
        rt.tasks.push(tauri::async_runtime::spawn(stt::run_router(ch, chain, frx, tx_delta.clone(), on_switch)));
    }
    drop(tx_delta);
    rt.tasks.push(tauri::async_runtime::spawn(transcript_loop(app.clone(), rx_delta)));

    // Screen OCR loop (continuous, zero-cost)
    if settings.ocr_enabled {
        let available = tokio::task::spawn_blocking(screen_ocr::ocr_available).await.unwrap_or(false);
        if let Ok(mut s) = status.lock() {
            s.ocr = if available { "active" } else { "unavailable" }.into();
        }
        if available {
            let (stop_o, screen, app_o, sid) = (stop.clone(), rt.screen.clone(), app.clone(), session.id.clone());
            std::thread::Builder::new().name("ocr".into()).spawn(move || ocr_loop(app_o, sid, stop_o, screen))?;
        }
    } else if let Ok(mut s) = status.lock() {
        s.ocr = "disabled".into();
    }
    // Browser DOM context (CDP): exact page/editor text when a debugging-port
    // browser is present; silent no-op otherwise (OCR/vision remain fallback).
    if settings.ocr_enabled {
        let (stop_d, screen_d, app_d, sid_d) = (stop.clone(), rt.screen.clone(), app.clone(), session.id.clone());
        rt.tasks.push(tauri::async_runtime::spawn(async move {
            dom_loop(app_d, sid_d, stop_d, screen_d).await;
        }));
    }
    // Latency (Cluely-style persistent link): keep provider connections hot, preload the query embedder, and raise
    // process priority so a slow or loaded PC can't starve capture, STT or the answer stream.
    crate::win32::set_live_priority(true);
    let (chain_w, stop_w) = (settings.providers.clone(), stop.clone());
    rt.tasks.push(tauri::async_runtime::spawn(async move {
        while !stop_w.load(Ordering::Relaxed) {
            crate::llm::prewarm(&chain_w).await;
            tokio::time::sleep(Duration::from_secs(45)).await;
        }
    }));
    if session.project_id.is_some() {
        let e = state.embedder.clone();
        tokio::task::spawn_blocking(move || {
            let _ = e.embed_one("warmup");
        });
    }
    emit_status(app, &status);
    *state.live.lock().await = Some(rt);
    crate::win32::peek::set_session_live(true);
    Ok(session)
}

fn ocr_pass(app: &AppHandle, session_id: &str, screen: &RwLock<ScreenContext>, force: bool) -> anyhow::Result<bool> {
    let overlay = app.state::<AppState>().overlay_hwnd.load(Ordering::Relaxed);
    let Some((hwnd, title)) = screen_ocr::foreground() else { return Ok(false) };
    if hwnd == overlay {
        return Ok(false);
    }
    // Exact DOM context (when a CDP browser is present) supersedes OCR: skip
    // the capture instead of overwriting precise text with a noisy read. The
    // DOM context goes stale 8s after the browser/port disappears and OCR resumes.
    if let Ok(s) = screen.read() {
        if s.source == "dom" && now_ms() - s.captured_at < 8000 {
            return Ok(false);
        }
    }
    let frame = screen_ocr::capture(hwnd)?;
    let hash = screen_ocr::dhash(&screen_ocr::to_rgba(&frame));
    let prev = screen.read().map(|s| (s.phash, s.window_title.clone())).unwrap_or_default();
    if !force && prev.0 == hash && prev.1 == title {
        return Ok(false); // static frame
    }
    let t = Instant::now();
    let text = screen_ocr::ocr(&frame)?;
    let ctx = ScreenContext { window_title: title.clone(), text: text.clone(), captured_at: now_ms(), phash: hash, ocr_ms: t.elapsed().as_secs_f64() * 1000.0, url: String::new(), source: "ocr".into(), editor: String::new(), editor_kind: String::new() };
    if let Ok(mut s) = screen.write() {
        *s = ctx.clone();
    }
    let (sid, db) = (session_id.to_string(), app.state::<AppState>().db.clone());
    db.blocking(|c| {
        c.execute(
            "INSERT INTO screen_snapshots(session_id,capture_type,window_title,ocr_text,image_phash,captured_at) VALUES (?1,'local_ocr',?2,?3,?4,?5)",
            rusqlite::params![sid, title, text, format!("{hash:016x}"), ctx.captured_at],
        )?;
        Ok(())
    })?;
    let _ = app.emit("screen:context", &ctx);
    Ok(true)
}

fn ocr_loop(app: AppHandle, session_id: String, stop: Arc<AtomicBool>, screen: Arc<RwLock<ScreenContext>>) {
    let mut last_fg = 0isize;
    let mut last_pass = Instant::now() - Duration::from_secs(10);
    let mut n: u64 = 0;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(500));
        n = n.wrapping_add(1);
        // 2.7–3.3 s jitter derived from the counter; no RNG dependency.  A fixed 3.000 s OCR pulse is
        // both a CPU fingerprint and a visible periodic hitch on low-power machines.
        let period = Duration::from_millis(2700 + (n.wrapping_mul(2_654_435_761) % 600));
        let fg = screen_ocr::foreground().map(|f| f.0).unwrap_or(0);
        // Polling every 500 ms is cheaper than a second WinEvent hook for the OCR loop; the stealth
        // reconciler already owns the capture-affinity hooks.
        if fg != last_fg || last_pass.elapsed() >= period {
            last_fg = fg;
            last_pass = Instant::now();
            if let Err(e) = ocr_pass(&app, &session_id, &screen, false) {
                tracing::debug!("ocr pass: {e}");
            }
        }
    }
}

fn dom_hash(url: &str, editor: &str, text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    editor.hash(&mut h);
    text.hash(&mut h);
    h.finish()
}

/// Browser DOM context loop: polls the local Chrome DevTools endpoint and
/// publishes exact page text + editor contents as the screen context whenever
/// they change. No-op (2s backoff) when no debugging-port browser exists.
async fn dom_loop(app: AppHandle, session_id: String, stop: Arc<AtomicBool>, screen: Arc<RwLock<ScreenContext>>) {
    let client = reqwest::Client::builder().timeout(Duration::from_millis(900)).build().unwrap_or_default();
    let mut last_hash: u64 = 0;
    let mut last_url = String::new();
    let mut since_emit = 0u32;
    while !stop.load(Ordering::Relaxed) {
        let (fg_hwnd, fg_title) = screen_ocr::foreground().unwrap_or((0, String::new()));
        let overlay = app.state::<AppState>().overlay_hwnd.load(Ordering::Relaxed);
        match crate::win32::page_dom::poll_once(&client, &fg_title).await {
            // Only the foreground page publishes: a background tab must never
            // hijack screen context from the app actually in front.
            Some(dom) if fg_hwnd != overlay && crate::win32::page_dom::foreground_match(&dom.title, &fg_title) => {
                let hash = dom_hash(&dom.url, &dom.editor, &dom.text);
                let now = now_ms();
                if hash == last_hash && dom.url == last_url {
                    // Unchanged: bump freshness only (keeps OCR suppressed). Every
                    // ~3.2s re-emit the same context: the frontend preset flip and
                    // its solve gate observe awareness on emits, and a preset that
                    // flips coding on this emit is still solve-disabled for it.
                    if let Ok(mut s) = screen.write() {
                        if s.source == "dom" {
                            s.captured_at = now;
                        }
                    }
                    since_emit += 1;
                    if since_emit >= 4 {
                        since_emit = 0;
                        if let Ok(s) = screen.read() {
                            if s.source == "dom" {
                                let _ = app.emit("screen:context", &s.clone());
                            }
                        }
                    }
                } else {
                    since_emit = 0;
                    last_hash = hash;
                    last_url = dom.url.clone();
                    let title = if dom.title.is_empty() { fg_title.clone() } else { dom.title.clone() };
                    let ctx = ScreenContext {
                        window_title: title.clone(),
                        text: crate::win32::page_dom::page_text(&dom),
                        captured_at: now,
                        phash: hash,
                        ocr_ms: 0.0,
                        url: dom.url.clone(),
                        source: "dom".into(),
                        editor: dom.editor.clone(),
                        editor_kind: dom.editor_kind.clone(),
                    };
                    if let Ok(mut s) = screen.write() {
                        *s = ctx.clone();
                    }
                    let audit = format!("{}\n\n## Editor (exact contents, {})\n{}", ctx.text, dom.editor_kind, dom.editor);
                    let (sid, db) = (session_id.clone(), app.state::<AppState>().db.clone());
                    let _ = db
                        .call(move |c| {
                            c.execute(
                                "INSERT INTO screen_snapshots(session_id,capture_type,window_title,ocr_text,image_phash,captured_at) VALUES (?1,'dom_context',?2,?3,?4,?5)",
                                rusqlite::params![sid, title, audit, format!("{hash:016x}"), now],
                            )?;
                            Ok(())
                        })
                        .await;
                    let _ = app.emit("screen:context", &ctx);
                }
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
            _ => {
                tokio::time::sleep(Duration::from_millis(2000)).await;
            }
        }
    }
}

async fn transcript_loop(app: AppHandle, mut rx: tokio::sync::mpsc::Receiver<TranscriptDelta>) {
    let mut last_spec = Instant::now() - Duration::from_secs(5);
    // End-of-turn debounce: a qualifying final arms a short hold; any further interviewer speech disarms it,
    // so we answer once they've actually stopped (Cluely-style), with the whole turn as the question.
    let mut pending: Option<(tauri::async_runtime::JoinHandle<()>, Arc<AtomicBool>)> = None;
    let mut last_fired = String::new();
    // Flux EagerEndOfTurn starts the answer before EndOfTurn confirms it: (eager transcript, answer task).
    let mut spec: Option<(String, tauri::async_runtime::JoinHandle<()>)> = None;
    while let Some(d) = rx.recv().await {
        let _ = app.emit("stt:transcript", &d);
        if d.speaker == SpeakerChannel::Interviewer && !d.text.trim().is_empty() {
            if let Some((h, started)) = pending.take() {
                if !started.load(Ordering::Relaxed) {
                    h.abort();
                }
            }
        }
        let state = app.state::<AppState>();
        let guard = state.live.lock().await;
        let Some(rt) = guard.as_ref() else { break };
        // Drop the speculative answer once the interviewer's turn moves past what it answered (TurnResumed
        // with new words, or an EndOfTurn transcript that differs). Same text = it was the right answer.
        if d.speaker == SpeakerChannel::Interviewer && !d.eager && spec.as_ref().is_some_and(|(t, _)| d.is_final || t != &d.text) {
            if let Some((t, h)) = spec.take() {
                if t != d.text {
                    h.abort();
                    last_fired.clear();
                    if let Some(id) = rt.current_stream.lock().ok().and_then(|mut c| c.take()) {
                        crate::state::cancel_stream(&app, Some(&id));
                    }
                }
            }
        }
        if !d.is_final {
            if d.eager && d.speaker == SpeakerChannel::Interviewer {
                let turn = interviewer_turn(&rt.segs, &d.text);
                let auto = rt.status.lock().map(|s| s.auto_answer).unwrap_or(false);
                if auto && turn != last_fired && !rt.triggers_paused.load(Ordering::Relaxed) && vad::worth_answering(&turn) {
                    last_fired = turn.clone();
                    let speech_end = Instant::now().checked_sub(Duration::from_secs_f64(d.audio_latency_ms / 1000.0));
                    let (app2, lat) = (app.clone(), d.audio_latency_ms);
                    let h = tauri::async_runtime::spawn(async move {
                        if let Err(e) = answer(&app2, "auto_eager", None, Some(turn), speech_end, Some(lat)).await {
                            let _ = app2.emit("app:error", format!("auto-answer: {e:#}"));
                        }
                    });
                    spec = Some((d.text.clone(), h));
                }
            }
            if d.speaker == SpeakerChannel::Interviewer {
                if let Ok(mut p) = rt.partial.lock() {
                    *p = d.text.clone();
                }
                // Speculative pre-retrieval on a stable partial, at most every 700 ms
                // (fresher partials → speculative cache hit rate up, answer latency down).
                if (rt.session.project_id.is_some() || rt.session.mode == "bound")
                    && d.text.split_whitespace().count() >= 5
                    && last_spec.elapsed() >= Duration::from_millis(700)
                {
                    last_spec = Instant::now();
                    let (spec, text, app2) = (rt.spec.clone(), d.text.clone(), app.clone());
                    let pid_opt = rt.session.project_id.clone();
                    tauri::async_runtime::spawn(async move {
                        let st = app2.state::<AppState>();
                        let res = match &pid_opt {
                            Some(pid) => crate::workspace::engine::retrieve(&st, pid, &text, 6).await,
                            None => crate::workspace::engine::retrieve_all(&st, &text, 6).await,
                        };
                        if let Ok((hits, _, _)) = res {
                            spec.put(&text, hits);
                        }
                    });
                }
            }
            continue;
        }
        // The interviewer's whole turn (finals since the candidate last spoke, ≤30 s) is the question,
        // so multi-sentence questions ("We use Redis. Why not Postgres?") aren't answered from the tail only.
        if let Ok(mut segs) = rt.segs.lock() {
            segs.push_back(Seg { speaker: d.speaker, text: d.text.clone(), at: Instant::now() });
            while segs.len() > 200 {
                segs.pop_front();
            }
        }
        let turn = interviewer_turn(&rt.segs, "");
        if d.speaker == SpeakerChannel::Interviewer {
            if let Ok(mut p) = rt.partial.lock() {
                p.clear();
            }
        }
        let score = if d.speaker == SpeakerChannel::Interviewer { vad::question_score(&d.text).max(vad::question_score(&turn)) } else { 0.0 };
        // Flux's EndOfTurn is a semantic turn decision, so statements/requests count, not just regex questions.
        let flux = d.engine == "deepgram_flux";
        let is_q = score >= vad::QUESTION_THRESHOLD || (flux && d.speaker == SpeakerChannel::Interviewer && vad::worth_answering(&turn));
        let (sid, dd) = (rt.session.id.clone(), d.clone());
        let started = d.timestamp_ms - d.audio_latency_ms as i64;
        let auto = rt.status.lock().map(|s| s.auto_answer).unwrap_or(false);
        let fire = is_q && auto && turn != last_fired && !rt.triggers_paused.load(Ordering::Relaxed);
        // Release the live lock before any await: persistence must never delay an answer.
        drop(guard);
        let db = state.db.clone();
        tauri::async_runtime::spawn(async move {
            let _ = db
                .call(move |c| {
                    c.execute(
                        "INSERT INTO transcript_segments(session_id,speaker,text,confidence,is_question,started_ms,ended_ms) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                        rusqlite::params![sid, dd.speaker.as_str(), dd.text, dd.confidence, is_q as i32, started, dd.timestamp_ms],
                    )?;
                    Ok(())
                })
                .await;
        });
        if fire {
            last_fired = turn.clone();
            let speech_end = Instant::now().checked_sub(Duration::from_secs_f64(d.audio_latency_ms / 1000.0));
            // A clear question ends the turn sooner than an open request ("walk me through…") that may continue.
            // Flux already waited for end-of-turn: no extra hold.
            let hold = Duration::from_millis(if flux { 0 } else if turn.trim_end().ends_with('?') { 600 } else { 900 });
            let (app2, lat, started) = (app.clone(), d.audio_latency_ms, Arc::new(AtomicBool::new(false)));
            let s2 = started.clone();
            let h = tauri::async_runtime::spawn(async move {
                tokio::time::sleep(hold).await;
                s2.store(true, Ordering::Relaxed);
                if let Err(e) = answer(&app2, "auto_q", None, Some(turn), speech_end, Some(lat)).await {
                    let _ = app2.emit("app:error", format!("auto-answer: {e:#}"));
                }
            });
            pending = Some((h, started));
        }
    }
}

/// The interviewer's whole turn: their finals since the candidate last spoke (≤30 s), plus `tail`, so
/// multi-sentence questions ("We use Redis. Why not Postgres?") aren't answered from the tail only.
fn interviewer_turn(segs: &Mutex<VecDeque<Seg>>, tail: &str) -> String {
    let Ok(segs) = segs.lock() else { return tail.to_string() };
    let mut run: Vec<&str> = segs
        .iter()
        .rev()
        .take_while(|s| s.speaker == SpeakerChannel::Interviewer && s.at.elapsed() <= Duration::from_secs(30))
        .map(|s| s.text.as_str())
        .collect();
    run.reverse();
    if !tail.is_empty() {
        run.push(tail);
    }
    run.join(" ")
}

struct Snap {
    session: LiveSession,
    brief: Option<String>,
    segs: Arc<Mutex<VecDeque<Seg>>>,
    partial: Arc<Mutex<String>>,
    history: Arc<Mutex<VecDeque<i16>>>,
    screen: Arc<RwLock<ScreenContext>>,
    spec: Arc<SpeculativeCache>,
    stats: Vec<Arc<wasapi::AudioStats>>,
    status: Arc<Mutex<LiveStatus>>,
    qa: Arc<Mutex<VecDeque<(String, String)>>>,
}

const LIVE_PROMPT: &str = "You are a real-time technical walkthrough copilot. The user is the candidate/presenter defending \
their own engineering work. Answer the interviewer's latest question with concise, speakable talking points: lead with a 1-sentence \
direct answer, then 2-4 bullets with concrete specifics (design decision, trade-off, failure mode, numbers). Cite code as \
`path:line` ONLY when it appears in the provided context; never invent project details. For questions beyond the project (languages, \
libraries, system design, current versions or news), answer from live web search and your own knowledge and name the source site. \
Keep it under 140 words. Markdown.";

const SOLVE_VISION_USER: &str = "Solve the coding problem shown in the screenshot. Read the full statement, constraints, examples and stub signature in the image; use the OCR text only as a supplement. Output only the complete runnable solution in the stub's language.";

const SOLVE_PROMPT: &str = "You are solving the coding problem shown in the screenshot (supplemented by OCR text). \
Read the FULL problem statement, every constraint, all examples (input/output/explanation) and the stub signature/language before answering. \
Before writing the code, silently re-read the image and verify your planned solution against EVERY example shown; if it fails one, fix the approach first. \
Respect the constraints (large N means O(n log n) or better), edge cases (empty input, duplicates, negatives, overflow) and index bases. \
Copy the function/class NAME and signature EXACTLY as shown in the stub (character for character — the OCR supplement contains the same stub text; match it, do not invent a plausible name). \
Output ONLY the complete runnable solution in a single fenced code block in the stub's language, exactly matching the required function/class signature. \
No prose before or after the code, no placeholder stubs, no truncated logic. If it is multiple choice, give the letter first, then one line why. \
If part of the problem is cut off or unreadable, solve from what is visible and keep the solution signature-compatible.";

/// DOM solve: the prompt carries the EXACT page text and the EXACT editor
/// contents (no screenshot, no OCR). Fix-aware: when the editor already holds
/// an attempt (possibly buggy, possibly with failing test output visible in
/// the page text), answer with only the corrected function so the operator
/// replaces just that region — never dump the whole file back.
const SOLVE_DOM_PROMPT: &str = "You are solving or fixing the coding problem on this page. You are given the exact page text (statement, constraints, examples, any visible test/run output) and the exact current editor contents. \
Read everything before answering and verify your solution silently against EVERY example shown. \
Copy the function/class NAME and signature character-for-character from the editor/stub — never rename, respell, or change parameter names. \
Decide the output shape from the editor state: \
(1) If the editor holds only a pristine stub (empty/to-do function body): output ONLY the complete function (exact signature) in one fenced code block. \
(2) If the editor already holds an attempted solution and the page shows failing tests, errors, or wrong output: output ONLY the corrected function (exact signature, complete) in one fenced code block, fixing the logic — do not repeat surrounding file code (includes, main, helpers) that is already correct in the editor. \
(3) If the editor holds an attempt with no visible failure info: output ONLY the complete function if your logic differs from the editor's; if the editor's logic is already correct, output it unchanged. \
No prose before or after the code, no placeholder stubs, no truncated logic. Respect constraints (large N means O(n log n) or better), empty/duplicate/negative/overflow edges and index bases. \
If the page is not a coding problem (multiple choice, form, short answer): give the precise answer from the page text — letter first for multiple choice, then one line why.";

/// Strip browser-chrome/noise lines from OCR before it supplements a solve:
/// raw OCR mixes the problem with tabs, address bars and page furniture, and
/// the noise measurably degrades solve accuracy. Pure + unit-tested.
fn clean_ocr_for_solve(text: &str) -> String {
    text.lines()
        .filter_map(|l| {
            let t = l.trim();
            if t.is_empty() {
                return None;
            }
            let low = t.to_lowercase();
            // URL/address-bar lines and known chrome furniture.
            if low.starts_with("http://") || low.starts_with("https://") || low.contains("://") {
                return None;
            }
            if matches!(low.as_str(), "new tab" | "search or type a url" | "search or enter address") {
                return None;
            }
            // Pure page-number / separator noise (no letters at all).
            if !t.chars().any(|c| c.is_alphabetic()) {
                return None;
            }
            Some(t)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Extract the authoritative stub function name from OCR text. Vision models
/// misread long camelCase names off screenshots (observed: `countRespinse…`
/// for `countResponseTimeRegressions`, and title-derived names where the stub
/// differs from the problem title). Windows OCR reads the editor stub comment
/// reliably, so pin its extracted name into the prompt verbatim.
fn stub_signature_hint(text: &str) -> Option<String> {
    let is_ident = |s: &str| {
        s.len() >= 3
            && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    // "Complete the '<name>' function below" / "the '<name>' function …"
    for marker in ["' function below", "' function"] {
        if let Some(idx) = text.find(marker) {
            if let Some(open) = text[..idx].rfind('\'') {
                let name = &text[open + 1..idx];
                if is_ident(name) && name.len() >= 6 {
                    return Some(name.to_string());
                }
            }
        }
    }
    // Signature line: `<type> <name>(` at line start (C/Java/C#/Go) or `def <name>(`.
    for line in text.lines() {
        let t = line.trim();
        let Some(paren) = t.find('(') else { continue };
        let before = &t[..paren];
        let ident: String = before.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().chars().rev().collect();
        let head = before.trim_start();
        let typed = ["int ", "void", "long", "double", "bool", "char", "float", "def ", "func ", "public", "private", "static", "unsigned"]
            .iter()
            .any(|k| head.starts_with(k));
        if typed && is_ident(&ident) {
            return Some(ident);
        }
    }
    None
}

/// Heuristic for the manual vision hotkey: is the current screen a coding
/// problem (route to the precise solve path) or a general screen (spoken
/// vision answer)? Mirrors the frontend questionScore idea, server-side.
fn looks_like_coding_problem(screen_text: &str, title: &str) -> bool {
    let t = format!("{title}\n{screen_text}").to_lowercase();
    if screen_text.chars().count() < 200 {
        return false;
    }
    const PLATFORM: &[&str] = &["hackerrank", "codility", "codesignal", "coderpad", "leetcode", "hackerearth", "testdome", "devskiller", "qualified.io", "karat"];
    if PLATFORM.iter().any(|p| t.contains(p)) {
        return true;
    }
    let code_hits = ["function", "return", "class ", "def ", "const ", "int main", "public static", "examples", "constraints", "example 1", "input format", "output format", "solve(", "solution("]
        .iter()
        .filter(|k| t.contains(**k))
        .count();
    let cue_hits = ["given", "implement", "write a", "complete the", "return the", "find the", "calculate"].iter().filter(|k| t.contains(**k)).count();
    code_hits >= 2 && cue_hits >= 1
}

/// Build the prompt from transcript, screen OCR, (optional) vision snapshot and RAG, then stream it to the HUD.
pub async fn answer(app: &AppHandle, trigger: &str, prompt_override: Option<String>, question: Option<String>, speech_end: Option<Instant>, stt_ms: Option<f64>) -> anyhow::Result<String> {
    let t_trigger = Instant::now();
    let state = app.state::<AppState>();
    // Snapshot the (Arc) handles and release the live lock at once: holding it across RAG/vision awaits
    // stalled the transcript loop, which is what made live captions freeze while an answer was prepared.
    let snap = {
        let guard = state.live.lock().await;
        let rt = guard.as_ref().ok_or_else(|| anyhow::anyhow!("no live session"))?;
        if let Some(prev) = rt.current_stream.lock().ok().and_then(|mut c| c.take()) {
            crate::state::cancel_stream(app, Some(&prev));
        }
        Snap {
            session: rt.session.clone(),
            brief: rt.brief.clone(),
            segs: rt.segs.clone(),
            partial: rt.partial.clone(),
            history: rt.history.clone(),
            screen: rt.screen.clone(),
            spec: rt.spec.clone(),
            stats: rt.stats.clone(),
            status: rt.status.clone(),
            qa: rt.qa.clone(),
        }
    };
    let rt = &snap;
    let recent = |secs: u64| -> String {
        rt.segs
            .lock()
            .map(|s| {
                s.iter()
                    .filter(|x| x.at.elapsed() <= Duration::from_secs(secs))
                    .map(|x| format!("[{}] {}", if x.speaker == SpeakerChannel::Interviewer { "Interviewer" } else { "Candidate" }, x.text))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    };
    let partial = rt.partial.lock().map(|p| p.clone()).unwrap_or_default();
    let mut q = prompt_override.or(question).unwrap_or_else(|| {
        let last15 = recent(15);
        let interviewer: Vec<&str> = last15.lines().filter(|l| l.starts_with("[Interviewer]")).collect();
        let mut s = interviewer.join("\n");
        if !partial.is_empty() {
            s.push_str(&format!("\n[Interviewer, in progress] {partial}"));
        }
        s
    });
    let mut stt_ms = stt_ms;
    if q.trim().is_empty() && trigger.starts_with("manual") {
        // No transcript yet → transcribe the last 15 s of the interviewer rolling buffer directly.
        let pcm: Vec<i16> = rt.history.lock().map(|h| h.iter().rev().take(RATE as usize * 15).rev().copied().collect()).unwrap_or_default();
        if pcm.len() > RATE as usize / 2 {
            let t = Instant::now();
            let wav = stt::wav_bytes(&pcm)?;
            let text = match state.auth.resolve("groq").await {
                Ok(crate::llm::AuthCredential::ApiKey { secret }) => {
                    use stt::UtteranceTranscriber;
                    stt::groq::GroqWhisper::new(zeroize::Zeroizing::new(secret)).transcribe(wav).await
                }
                _ => {
                    use stt::UtteranceTranscriber;
                    stt::whisper_sidecar::SidecarTranscriber(state.sidecar(app)).transcribe(wav).await
                }
            };
            stt_ms = Some(t.elapsed().as_secs_f64() * 1000.0);
            q = text.unwrap_or_default();
        }
    }
    if q.trim().is_empty() {
        q = "Summarise what is on screen and suggest what I should say next.".into();
    }
    let screen = rt.screen.read().map(|s| s.clone()).unwrap_or_default();

    // Coding-platform solves are grounded on the screenshot only: project RAG
    // against an external problem statement retrieves irrelevant chunks and
    // poisons the answer, so `solve_vision` skips RAG (and the frozen brief).
    let is_solve_vision = trigger == "solve_vision";
    let is_vision = is_solve_vision || trigger == "vision_shot";
    // DOM solve: fresh exact page/editor text replaces the screenshot entirely
    // (no image ingest, no OCR identifier guessing). Vision remains the
    // fallback whenever the DOM context is absent or stale.
    let dom_fresh = screen.source == "dom" && now_ms() - screen.captured_at < 15_000;
    let dom_solve = is_solve_vision && dom_fresh && (!screen.editor.trim().is_empty() || screen.text.chars().count() > 300);
    if dom_solve {
        q = "Solve or fix the coding problem using the exact page text and exact editor contents provided. Follow the output-shape rules: corrected function only when the editor already holds an attempt; complete function only when the stub is pristine.".into();
    }

    // RAG + web search concurrently: web results were previously fetched
    // serially inside route_stream (up to +3s TTFT on every live answer).
    // Fresh web context is injected into the user message here instead, and
    // route_stream skips its own gather (req.web_query = None below).
    let web_on = !is_solve_vision && state.settings().await.web_search && q.chars().count() > 12;
    let rag_fut = async {
        // RAG (bound mode only): speculative L1 cache hit or fresh hybrid search.
        let (mut hits, mut embed_ms, mut search_ms): (Vec<SearchHit>, Option<f64>, Option<f64>) = (vec![], None, None);
        if !is_solve_vision && (rt.session.project_id.is_some() || rt.session.mode == "bound") {
            if let Some(cached) = rt.spec.get(&q) {
                hits = cached;
                embed_ms = Some(0.0);
                search_ms = Some(0.0);
            } else {
                let probe = format!("{q}\n{}", crate::workspace::engine::truncate(&screen.text, 400));
                let res = match &rt.session.project_id {
                    Some(pid) => crate::workspace::engine::retrieve(&state, pid, &probe, 6).await,
                    None => crate::workspace::engine::retrieve_all(&state, &probe, 6).await,
                };
                if let Ok((h, e, s)) = res {
                    hits = h;
                    embed_ms = Some(e);
                    search_ms = Some(s);
                }
            }
        }
        (hits, embed_ms, search_ms)
    };
    let web_fut = async {
        if web_on {
            let wq = crate::llm::web::WebQuery::from_question(&q, false);
            let rs = crate::llm::web::gather(state.auth.as_ref(), &wq, 5).await;
            if rs.is_empty() { String::new() } else { crate::llm::web::format_results(&rs) }
        } else {
            String::new()
        }
    };
    let ((hits, embed_ms, search_ms), web_text) = tokio::join!(rag_fut, web_fut);

    let mut attachments = vec![];
    if is_vision && !dom_solve {
        let overlay = state.overlay_hwnd.load(Ordering::Relaxed);
        // Solves get 1920px (dense constraint/example text); manual shots 1600px.
        // At 1280 the small text is illegible to the vision model (wrong-answer root cause).
        let cap_w = if is_solve_vision { 1920 } else { 1600 };
        let shot = tokio::task::spawn_blocking(move || -> anyhow::Result<(String, Vec<String>)> {
            let (hwnd, title) = screen_ocr::foreground().filter(|f| f.0 != overlay).unwrap_or((0, "Screen".into()));
            let frame = screen_ocr::capture(hwnd)?;
            let mut shots = vec![screen_ocr::webp_base64(&frame, cap_w)?];
            if is_solve_vision {
                // Second attachment: native-res left-pane crop (problem + stub).
                if let Ok(crop) = screen_ocr::webp_base64_left_crop(&frame, 0.55, 1600) {
                    shots.push(crop);
                }
            }
            Ok((title, shots))
        })
        .await??;
        let (sid, title) = (rt.session.id.clone(), shot.0.clone());
        let _ = state
            .db
            .call(move |c| {
                c.execute(
                    "INSERT INTO screen_snapshots(session_id,capture_type,window_title,captured_at) VALUES (?1,'vision_hotkey',?2,?3)",
                    rusqlite::params![sid, title, now_ms()],
                )?;
                Ok(())
            })
            .await;
        for b64 in shot.1 {
            attachments.push(MediaAttachment { mime_type: "image/jpeg".into(), base64_data: b64 });
        }
    }

    // Solve runs get a coding-solve system prompt and NO project brief: the
    // brief (own-repo walkthrough posture, <140 words) actively fights a
    // complete-code answer for an external problem page.
    let mut messages = vec![ChatMessage::system(if dom_solve { SOLVE_DOM_PROMPT } else if is_solve_vision { SOLVE_PROMPT } else { LIVE_PROMPT }, true)];
    if !is_solve_vision {
        if let Some(b) = &rt.brief {
            messages.push(ChatMessage::system(b.clone(), true)); // frozen, prompt-cached prefix
        }
    }
    let earlier = rt
        .qa
        .lock()
        .map(|qa| {
            // Last 2 exchanges only: with the brief + RAG + screen this keeps
            // total input ~3-4k tokens (was 5-8.7k, several seconds of TTFT).
            let n = qa.len().saturating_sub(2);
            qa.iter()
                .skip(n)
                .map(|(q, a)| format!("Q: {}\nA: {}", crate::workspace::engine::truncate(q, 200), crate::workspace::engine::truncate(a, 500)))
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default();
    let tr = crate::workspace::engine::truncate;
    let screen_for_prompt = if dom_solve {
        // Exact editor first (authoritative), then page text (statement/tests).
        format!(
            "{}\n\n## Editor (exact contents{})\n{}",
            tr(&screen.text, 8000),
            if screen.editor_kind.is_empty() { String::new() } else { format!(", via {}", screen.editor_kind) },
            tr(&screen.editor, 12000),
        )
    } else if is_solve_vision {
        clean_ocr_for_solve(&screen.text)
    } else if screen.source == "dom" && !screen.editor.trim().is_empty() {
        format!("{}\n\n## Editor (exact contents, excerpt)\n{}", tr(&screen.text, 1400), tr(&screen.editor, 600))
    } else {
        screen.text.clone()
    };
    let web_section = if web_text.is_empty() { String::new() } else { format!("\n\n## Web search (fresh)\n{web_text}") };
    // Pin the OCR-read stub name: vision misreads long identifiers, OCR of the
    // editor comment does not. The model must copy this name character-exact.
    let stub_section = if is_solve_vision {
        // DOM editor text is exact — prefer it; OCR text remains the fallback pin.
        let hint = if dom_solve { stub_signature_hint(&screen.editor).or_else(|| stub_signature_hint(&screen.text)) } else { stub_signature_hint(&screen.text) };
        match hint {
            Some(name) => format!("\n\n## Stub signature (authoritative)\nThe function to complete is named exactly `{name}`. Use exactly this name — do not rename or respell it."),
            None => String::new(),
        }
    } else {
        String::new()
    };
    let user = format!(
        "## Earlier in this session\n{}\n\n## Recent transcript (30s)\n{}\n\n## Screen ({}) {}\n{}{}\n\n## Retrieved project context\n{}{}\n\n## Question\n{}",
        if earlier.is_empty() { "(none)" } else { &earlier },
        recent(30),
        screen.window_title,
        if screen.source == "dom" { "exact page text" } else { "OCR" },
        crate::workspace::engine::truncate(&screen_for_prompt, if dom_solve { 16000 } else if is_solve_vision { 8000 } else { 2000 }),
        stub_section,
        if hits.is_empty() { "(none)".to_string() } else { crate::workspace::engine::format_hits(&hits, 7000) },
        web_section,
        q
    );
    messages.push(ChatMessage { role: "user".into(), content: user, cache_control: false, attachments: attachments.clone() });
    // Web already gathered above (concurrent with RAG); solves never web-search.
    // "__solve__" sentinel: route_stream reorders vision providers strongest-first.
    let req = CompletionRequest { model: if is_solve_vision { "__solve__".into() } else { String::new() }, messages, temperature: if is_solve_vision { 0.2 } else { 0.3 }, max_tokens: if is_solve_vision { 1200 } else { 600 }, json_schema: None, web_query: None };

    let session_id = rt.session.id.clone();
    let project_id = rt.session.project_id.clone();
    let chunk_ids: Vec<String> = hits.iter().map(|h| h.chunk_uid.clone()).collect();
    let citations: Vec<String> = hits.iter().map(|h| format!("{}:{}-{}", h.file_path, h.start_line, h.end_line)).collect();
    let jitter = rt.stats.first().map(|s| s.jitter_ms());
    let dropped: i64 = rt.stats.iter().map(|s| s.dropped_frames.load(Ordering::Relaxed) as i64).sum();
    let status = rt.status.clone();
    let qa = rt.qa.clone();
    if let Ok(mut s) = status.lock() {
        s.answering = true;
        s.last_question = Some(q.clone());
    }
    emit_status(app, &status);
    let start_payload = serde_json::json!({"question": q, "trigger": trigger, "citations": citations});
    hotkeys::set_escape(app, true);
    let (trigger_s, q2) = (trigger.to_string(), q.clone());
    let t_origin = speech_end.unwrap_or(t_trigger);
    let handle = spawn_llm_stream(app, req, !attachments.is_empty(), move |app, res: anyhow::Result<StreamOutcome>| {
        hotkeys::set_escape(&app, false);
        if let Ok(mut s) = status.lock() {
            s.answering = false;
        }
        emit_status(&app, &status);
        let Ok(o) = res else { return };
        if !o.text.trim().is_empty() {
            if let Ok(mut qa) = qa.lock() {
                qa.push_back((q2.clone(), o.text.clone()));
                while qa.len() > 6 {
                    qa.pop_front();
                }
            }
        }
        let mut ev = TelemetryEvent {
            session_id: Some(session_id.clone()),
            project_id,
            trigger_type: trigger_s.clone(),
            audio_capture_ms: Some(20.0),
            vad_ms: speech_end.map(|_| 250.0),
            stt_ms,
            rag_embed_ms: embed_ms,
            rag_search_ms: search_ms,
            llm_ttft_ms: o.ttft_ms,
            llm_total_ms: Some(o.total_ms),
            end_to_end_ttft_ms: o.first_token_at.map(|t| t.duration_since(t_origin).as_secs_f64() * 1000.0),
            audio_jitter_ms: jitter,
            dropped_frames: dropped,
            input_tokens: o.usage.input_tokens as i64,
            cached_tokens: o.usage.cached_tokens as i64,
            output_tokens: o.usage.output_tokens as i64,
            estimated_cost_usd: o.usage.cost_usd,
            retrieved_chunk_ids: Some(serde_json::to_string(&chunk_ids).unwrap_or_default()),
            ..Default::default()
        };
        let db = app.state::<AppState>().db.clone();
        let _ = db.blocking(|c| {
            collector::insert(c, &mut ev)?;
            c.execute(
                "INSERT INTO live_answers(session_id,trigger_type,question,answer,provider,citations_json,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                rusqlite::params![session_id, trigger_s, q2, o.text, o.provider, serde_json::to_string(&citations.iter().chain(o.sources.iter().map(|w| &w.url)).collect::<Vec<_>>()).unwrap_or_default(), now_ms()],
            )?;
            Ok(())
        });
        let _ = app.emit("telemetry:span", &ev);
    });
    let mut start_payload = start_payload;
    start_payload["handle_id"] = serde_json::json!(handle);
    let _ = app.emit("answer:start", start_payload);
    if let Some(live) = state.live.lock().await.as_ref() {
        // Newest answer wins: if another started while this one was being prepared, stop it.
        if let Some(old) = live.current_stream.lock().ok().and_then(|mut c| c.replace(handle.clone())) {
            crate::state::cancel_stream(app, Some(&old));
        }
    }
    Ok(handle)
}

pub async fn close(app: &AppHandle) -> anyhow::Result<Option<String>> {
    // Hide FIRST (before any teardown): the HUD must vanish the instant the
    // operator exits, not after inject/capture teardown finishes. This also
    // disarms the peek resurrect guard before the session slot is taken.
    crate::win32::peek::set_session_live(false);
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.hide();
    }
    let state = app.state::<AppState>();
    let Some(rt) = state.live.lock().await.take() else { return Ok(None) };
    crate::stealth::typer::abort();
    crate::stealth::focus::forget();
    rt.stop.store(true, Ordering::Relaxed);
    for t in &rt.tasks {
        t.abort();
    }
    crate::state::cancel_stream(app, None);
    bootstrap::keep_awake(false);
    if let Some(t) = app.tray_by_id("main") {
        let _ = t.set_visible(true);
    }
    // Hooks stay installed in the target processes but idle: `enabled` is cleared and the geometry
    // is zeroed.  Removing detours live is riskier than leaving them as passthrough.
    crate::win32::kernel::clear();
    if let Some(r) = &rt.relay {
        r.shutdown();
    }
    crate::win32::inject::stop();
    crate::win32::capture::teardown();
    stealth::teardown();
    crate::win32::peek::set(false);
    hotkeys::unregister(app);
    crate::win32::set_live_priority(false);
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = w.hide();
        let _ = w.set_ignore_cursor_events(false);
    }
    state.sidecar(app).shutdown().await;
    let sid = rt.session.id.clone();
    state
        .db
        .call(move |c| {
            c.execute("UPDATE live_sessions SET ended_at=?2 WHERE id=?1", rusqlite::params![sid, now_ms()])?;
            Ok(())
        })
        .await?;
    let export = export_session(&state, &rt.session.id, "md").await.ok().map(|p| p.to_string_lossy().to_string());
    if rt.session.project_id.is_some() || rt.session.mode == "bound" {
        if let Some(w) = app.get_webview_window("workspace") {
            let _ = w.show();
            let _ = w.set_focus();
        }
        state.set_mode(Mode::ModeA);
    } else {
        state.set_mode(Mode::IdleTray);
    }
    update_stealth(app, |s| {
        s.excluded_from_capture = false;
        s.click_through_enabled = false;
        s.panic_hidden = false;
    });
    let _ = app.emit("session:status", LiveStatus::default());
    Ok(export)
}

/// Speaker-labelled transcript + answers + OCR snapshots + telemetry as Markdown or JSON (FR-B8).
pub async fn export_session(state: &AppState, session_id: &str, format: &str) -> anyhow::Result<std::path::PathBuf> {
    let sid = session_id.to_string();
    let fmt = format.to_string();
    state
        .db
        .call(move |c| {
            let segs: Vec<(String, String, i64)> = c
                .prepare("SELECT speaker,text,ended_ms FROM transcript_segments WHERE session_id=?1 ORDER BY id")?
                .query_map([&sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            let answers: Vec<(String, String, String, i64)> = c
                .prepare("SELECT trigger_type,question,answer,created_at FROM live_answers WHERE session_id=?1 ORDER BY id")?
                .query_map([&sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<_, _>>()?;
            let shots: Vec<(String, Option<String>, Option<String>, i64)> = c
                .prepare("SELECT capture_type,window_title,ocr_text,captured_at FROM screen_snapshots WHERE session_id=?1 ORDER BY id")?
                .query_map([&sid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<_, _>>()?;
            let tel = collector::list(c, Some(&sid), 10_000)?;
            let dir = crate::state::app_data_dir().join("exports");
            std::fs::create_dir_all(&dir)?;
            let path = dir.join(format!("session_{sid}.{}", if fmt == "json" { "json" } else { "md" }));
            if fmt == "json" {
                let v = serde_json::json!({
                    "session_id": sid,
                    "transcript": segs.iter().map(|(s, t, ms)| serde_json::json!({"speaker": s, "text": t, "ended_ms": ms})).collect::<Vec<_>>(),
                    "answers": answers.iter().map(|(tr, q, a, ms)| serde_json::json!({"trigger": tr, "question": q, "answer": a, "created_at": ms})).collect::<Vec<_>>(),
                    "screen": shots.iter().map(|(k, w, t, ms)| serde_json::json!({"type": k, "window": w, "text": t, "captured_at": ms})).collect::<Vec<_>>(),
                    "telemetry": tel,
                    "summary": collector::summarize(&tel),
                });
                std::fs::write(&path, serde_json::to_string_pretty(&v)?)?;
            } else {
                let mut md = format!("# AegisDesk Session {sid}\n\n## Transcript\n");
                for (s, t, ms) in &segs {
                    md.push_str(&format!("- `{ms}` **[{}]** {t}\n", if s == "interviewer" { "Interviewer" } else { "Candidate" }));
                }
                md.push_str("\n## AI Answers\n");
                for (tr, q, a, ms) in &answers {
                    md.push_str(&format!("### `{ms}` ({tr}) {q}\n{a}\n\n"));
                }
                md.push_str("\n## Screen Snapshots\n");
                for (k, w, t, ms) in &shots {
                    md.push_str(&format!("- `{ms}` {k} — {}: {}\n", w.clone().unwrap_or_default(), t.clone().unwrap_or_default().chars().take(200).collect::<String>().replace('\n', " ")));
                }
                let s = collector::summarize(&tel);
                md.push_str(&format!(
                    "\n## Telemetry\nTTFT p50 {:.0} ms · p95 {:.0} ms · n={} · cost ${:.4} · cache {:.1}%\n",
                    s.ttft.p50, s.ttft.p95, s.ttft.n, s.total_cost_usd, s.cache_savings_pct
                ));
                std::fs::write(&path, md)?;
            }
            Ok(path)
        })
        .await
}

pub async fn set_stealth_opts(app: &AppHandle, click_through: Option<bool>, opacity: Option<f32>, panic_hide: Option<bool>) -> anyhow::Result<stealth::StealthStatus> {
    let state = app.state::<AppState>();
    let overlay = app.get_webview_window("overlay").ok_or_else(|| anyhow::anyhow!("overlay window missing"))?;
    if let Some(ct) = click_through {
        overlay.set_ignore_cursor_events(ct)?;
        stealth::set_interactive(!ct);
        update_stealth(app, |s| s.click_through_enabled = ct);
    }
    if let Some(o) = opacity {
        let o = o.clamp(0.2, 1.0);
        update_stealth(app, |s| s.opacity = o);
        crate::win32::capture::set_alpha(o);
    }
    if let Some(hide) = panic_hide {
        if let Some(rt) = state.live.lock().await.as_ref() {
            rt.triggers_paused.store(hide, Ordering::Relaxed);
        }
        if hide {
            overlay.hide()?;
            crate::win32::capture::set_live(false);
            crate::state::cancel_stream(app, None);
        } else {
            let ok = tokio::task::spawn_blocking(|| {
                stealth::assert_all();
                crate::win32::affinity::verify_visible(&tracked_hwnds())
            })
            .await
            .unwrap_or(false);
            update_stealth(app, |s| {
                s.excluded_from_capture = ok;
                s.last_verified_unix_ms = now_ms();
            });
            if ok || !state.settings().await.safety_autohide {
                overlay.show()?;
                publish_overlay_geometry(app);
                crate::win32::capture::set_live(true);
            }
        }
        update_stealth(app, |s| s.panic_hidden = hide);
    }
    Ok(state.stealth.lock().map(|s| s.clone()).unwrap_or_default())
}

pub async fn force_ocr(app: &AppHandle) {
    let state = app.state::<AppState>();
    let ctx = state.live.lock().await.as_ref().map(|rt| (rt.session.id.clone(), rt.screen.clone()));
    if let Some((sid, screen)) = ctx {
        let app2 = app.clone();
        let _ = tokio::task::spawn_blocking(move || ocr_pass(&app2, &sid, &screen, true)).await;
    }
}

pub async fn set_auto_answer(app: &AppHandle, on: bool) {
    if let Some(rt) = app.state::<AppState>().live.lock().await.as_ref() {
        if let Ok(mut s) = rt.status.lock() {
            s.auto_answer = on;
        }
        emit_status(app, &rt.status);
    }
}

pub async fn status(app: &AppHandle) -> LiveStatus {
    let state = app.state::<AppState>();
    let guard = state.live.lock().await;
    match guard.as_ref() {
        Some(rt) => {
            let mut s = rt.status.lock().map(|s| s.clone()).unwrap_or_default();
            s.dropped_frames = rt.stats.iter().map(|x| x.dropped_frames.load(Ordering::Relaxed)).sum();
            s.audio_recoveries = rt.stats.iter().map(|x| x.recoveries.load(Ordering::Relaxed)).sum();
            s.jitter_ms = rt.stats.first().map(|x| x.jitter_ms()).unwrap_or(0.0);
            let sc = rt.screen.read().map(|x| (x.window_title.clone(), x.text.len())).unwrap_or_default();
            s.screen_title = Some(sc.0);
            s.screen_chars = sc.1;
            s.mic_muted = state.mic_muted.load(Ordering::Relaxed);
            s
        }
        None => LiveStatus::default(),
    }
}

/// Self-mute toggle (pill button + Ctrl+Shift+M): candidate-mic frames are drained
/// before VAD/STT while on, so nothing the operator says is transcribed or answered.
pub fn set_muted(app: &AppHandle, on: bool) -> bool {
    app.state::<AppState>().mic_muted.store(on, Ordering::Relaxed);
    tracing::info!("mic muted={on}");
    on
}

/// Toggle HUD typing mode (see `stealth::set_typing`). Runs on the UI thread that owns the HWND.
pub fn set_typing(app: &AppHandle, on: bool) -> anyhow::Result<()> {
    let raw = app.state::<AppState>().overlay_hwnd.load(Ordering::Relaxed);
    if raw == 0 {
        anyhow::bail!("overlay not live");
    }
    let app2 = app.clone();
    app.run_on_main_thread(move || {
        if stealth::set_typing(raw, on) {
            if let Some(w) = app2.get_webview_window("overlay") {
                let _ = w.set_focus();
            }
        }
    })?;
    Ok(())
}

pub fn on_hotkey(app: AppHandle, action: hotkeys::Action) {
    tauri::async_runtime::spawn(async move {
        use hotkeys::Action::*;
        let r: anyhow::Result<()> = async {
            match action {
                PanicHide => {
                    let hidden = app.state::<AppState>().stealth.lock().map(|s| s.panic_hidden).unwrap_or(false);
                    set_stealth_opts(&app, None, None, Some(!hidden)).await?;
                }
                ToggleClickThrough => {
                    let ct = app.state::<AppState>().stealth.lock().map(|s| s.click_through_enabled).unwrap_or(false);
                    set_stealth_opts(&app, Some(!ct), None, None).await?;
                }
                ManualAnswer => {
                    answer(&app, "manual_hotkey", None, None, None, None).await?;
                }
                VisionShot => {
                    // Manual refire: on a coding-problem screen this routes to the
                    // precise solve path (also the escape hatch when an auto-solve
                    // was wrong — no dedupe window applies to the hotkey).
                    let coding = {
                        let st = app.state::<AppState>();
                        let guard = st.live.lock().await;
                        guard
                            .as_ref()
                            .and_then(|rt| rt.screen.read().ok().map(|s| looks_like_coding_problem(&s.text, &s.window_title)))
                            .unwrap_or(false)
                    };
                    if coding {
                        answer(&app, "solve_vision", Some(SOLVE_VISION_USER.into()), None, None, None).await?;
                    } else {
                        answer(&app, "vision_shot", None, None, None, None).await?;
                    }
                }
                OcrNow => force_ocr(&app).await,
                Nudge(dx, dy) => {
                    if let Some(w) = app.get_webview_window("overlay") {
                        let p = w.outer_position()?;
                        w.set_position(tauri::PhysicalPosition::new(p.x + dx, p.y + dy))?;
                    }
                }
                Cancel => {
                    crate::state::cancel_stream(&app, None);
                }
                Restore => {
                    if let Some(t) = app.tray_by_id("main") {
                        let _ = t.set_visible(true);
                    }
                    if let Some(w) = app.get_webview_window("workspace") {
                        let _ = w.show();
                        let _ = w.unminimize();
                        let _ = w.set_focus();
                    }
                }
                ToggleMute => {
                    let cur = app.state::<AppState>().mic_muted.load(Ordering::Relaxed);
                    set_muted(&app, !cur);
                    let _ = app.emit("session:status", status(&app).await);
                }
                ExitToWorkspace => {
                    // End the live session and land in Mode A (workspace beats tray here:
                    // the operator asked to go back to project context, not to idle).
                    let _ = close(&app).await;
                    // Belt-and-braces: nothing may leave the HUD pill on screen.
                    crate::win32::peek::set_session_live(false);
                    if let Some(w) = app.get_webview_window("overlay") {
                        let _ = w.hide();
                    }
                    if let Some(w) = app.get_webview_window("workspace") {
                        let _ = w.show();
                        let _ = w.unminimize();
                        let _ = w.set_focus();
                    }
                    if let Some(t) = app.tray_by_id("main") {
                        let _ = t.set_visible(false);
                    }
                    app.state::<AppState>().set_mode(Mode::ModeA);
                }
                TypeAnswer => {
                    // C = paste (clipboard, visible in the replay), V = type
                    // (SendInput, invisible). Remember the foreground window
                    // now: a global hotkey does not focus the HUD, so this is
                    // still the target editor. The HUD then forwards its
                    // current answer text to `stealth_type`, which restores
                    // this window before the first keystroke.
                    crate::stealth::focus::remember();
                    tracing::info!("type_answer hotkey received");
                    let _ = app.emit("hud:command", "type_answer");
                }
                Hud(cmd) => {
                    let _ = app.emit("hud:command", cmd);
                }
                // Hold-to-peek is handled entirely inside the hotkey layer (`peek::set`), so it never
                // reaches the session dispatcher.  Nothing to do here.
                Peek => {}
                Reset => {
                    crate::state::cancel_stream(&app, None);
                    if let Some(rt) = app.state::<AppState>().live.lock().await.as_ref() {
                        let _ = rt.qa.lock().map(|mut q| q.clear());
                        let _ = rt.segs.lock().map(|mut s| s.clear());
                        let _ = rt.partial.lock().map(|mut p| p.clear());
                    }
                    let _ = app.emit("hud:command", "reset");
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = r {
            let _ = app.emit("app:error", e.to_string());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_ocr_drops_chrome_keeps_problem() {
        let raw = "https://www.hackerrank.com/challenges/x\nNew Tab\n\nGiven an array of integers, find the maximum subarray sum.\nExamples\nInput: [1, -2, 3]\n42";
        let out = clean_ocr_for_solve(raw);
        assert!(!out.contains("hackerrank.com"));
        assert!(!out.contains("New Tab"));
        assert!(out.contains("maximum subarray"));
        assert!(out.contains("Input:"));
    }

    #[test]
    fn stub_hint_reads_editor_comment_and_signature() {
        // The real HackerRank Prep Kit stub (OCR-proven): title-derived names are wrong.
        assert_eq!(
            stub_signature_hint("Complete the 'countResponseTimeRegressions' function below.\nint countResponseTimeRegressions(int responseTimes_count, int* responseTimes) {"),
            Some("countResponseTimeRegressions".to_string())
        );
        assert_eq!(stub_signature_hint("def maxSumOneDeletion(arr):"), Some("maxSumOneDeletion".to_string()));
        assert_eq!(stub_signature_hint("just some prose without code"), None);
    }

    #[test]
    fn coding_problem_detection() {
        let problem = "Write a function that returns the sum. Given the examples and constraints below, implement solve(a, b) to return the result. ".repeat(3);
        assert!(looks_like_coding_problem(&problem, "Editor"));
        assert!(looks_like_coding_problem(&"some problem statement text here. ".repeat(8), "HackerRank | Problem"));
        assert!(!looks_like_coding_problem("A pleasant chat about the weather and weekend plans with the team over coffee.", "Notes"));
    }
}
