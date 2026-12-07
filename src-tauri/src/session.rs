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
    last_auto: Mutex<Option<Instant>>,
    triggers_paused: AtomicBool,
    stats: Vec<Arc<wasapi::AudioStats>>,
    status: Arc<Mutex<LiveStatus>>,
    current_stream: Mutex<Option<String>>,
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
fn install_stealth(app: &AppHandle) -> anyhow::Result<bool> {
    let win = app.get_webview_window("overlay").ok_or_else(|| anyhow::anyhow!("overlay window missing"))?;
    let raw = win.hwnd()?.0 as isize;
    app.state::<AppState>().overlay_hwnd.store(raw, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let app2 = app.clone();
    app.run_on_main_thread(move || {
        let app3 = app2.clone();
        let ok = stealth::install(raw, move |ok| {
            update_stealth(&app3, |s| {
                s.excluded_from_capture = ok;
                s.dwm_recovery_count += 1;
                s.last_verified_unix_ms = now_ms();
            });
        });
        let _ = tx.send(ok);
    })?;
    let locked = rx.recv_timeout(Duration::from_secs(3)).unwrap_or(false);
    // The install path only tries once; reconcile all tracked top-levels here before the first show.
    let reconciled = stealth::assert_all() > 0;
    Ok(locked || reconciled)
}

pub async fn launch(app: &AppHandle, project_id: Option<String>, pref: SttPreference) -> anyhow::Result<LiveSession> {
    let state = app.state::<AppState>();
    if let Some(rt) = state.live.lock().await.as_ref() {
        return Ok(rt.session.clone());
    }
    let settings = state.settings().await;
    let (brief, brief_hash) = match &project_id {
        Some(pid) => {
            let (b, h) = crate::workspace::engine::freeze_brief(&state, pid).await?;
            (Some(b), Some(h))
        }
        None => (None, None),
    };
    let first = settings.providers.iter().find(|p| p.enabled).cloned();
    let session = LiveSession {
        id: new_id(),
        project_id: project_id.clone(),
        mode: if project_id.is_some() { "bound" } else { "standalone" }.into(),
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

    // Window choreography: bound handoff hides the workspace to the tray.
    if project_id.is_some() {
        if let Some(w) = app.get_webview_window("workspace") {
            let _ = w.hide();
        }
    }
    let overlay = app.get_webview_window("overlay").ok_or_else(|| anyhow::anyhow!("overlay window missing"))?;
    if let Ok(Some(m)) = overlay.current_monitor() {
        let _ = overlay.set_position(tauri::PhysicalPosition::new(m.position().x + m.size().width as i32 - 520, m.position().y + 80));
    }
    // Apply affinity BEFORE first show so the HUD never appears in a capture.
    let locked = install_stealth(app)?;
    update_stealth(app, |s| {
        s.excluded_from_capture = locked;
        s.panic_hidden = false;
        s.opacity = settings.hud_opacity;
        s.last_verified_unix_ms = now_ms();
    });
    if locked || !settings.safety_autohide {
        overlay.show()?;
    }
    state.set_mode(if project_id.is_some() { Mode::ModeBBound } else { Mode::ModeBStandalone });
    bootstrap::keep_awake(true);
    let hotkey_errors = hotkeys::register(app);

    let status = Arc::new(Mutex::new(LiveStatus {
        session: Some(session.clone()),
        auto_answer: settings.auto_answer,
        hotkey_errors,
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
        last_auto: Mutex::new(None),
        triggers_paused: AtomicBool::new(false),
        stats: vec![],
        status: status.clone(),
        current_stream: Mutex::new(None),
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
                let ok = tokio::task::spawn_blocking(stealth::assert_all).await.unwrap_or(0) > 0;
                if !ok && st.settings().await.safety_autohide {
                    if let Some(w) = app2.get_webview_window("overlay") {
                        let _ = w.hide();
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
        let (stop_p, hist, models, status_p) = (stop.clone(), rt.history.clone(), state.models_dir.clone(), status.clone());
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
    emit_status(app, &status);
    *state.live.lock().await = Some(rt);
    Ok(session)
}

fn ocr_pass(app: &AppHandle, session_id: &str, screen: &RwLock<ScreenContext>, force: bool) -> anyhow::Result<bool> {
    let overlay = app.state::<AppState>().overlay_hwnd.load(Ordering::Relaxed);
    let Some((hwnd, title)) = screen_ocr::foreground() else { return Ok(false) };
    if hwnd == overlay {
        return Ok(false);
    }
    let frame = screen_ocr::capture(hwnd)?;
    let hash = screen_ocr::dhash(&screen_ocr::to_rgba(&frame));
    let prev = screen.read().map(|s| (s.phash, s.window_title.clone())).unwrap_or_default();
    if !force && prev.0 == hash && prev.1 == title {
        return Ok(false); // static frame
    }
    let t = Instant::now();
    let text = screen_ocr::ocr(&frame)?;
    let ctx = ScreenContext { window_title: title.clone(), text: text.clone(), captured_at: now_ms(), phash: hash, ocr_ms: t.elapsed().as_secs_f64() * 1000.0 };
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

async fn transcript_loop(app: AppHandle, mut rx: tokio::sync::mpsc::Receiver<TranscriptDelta>) {
    let mut last_spec = Instant::now() - Duration::from_secs(5);
    while let Some(d) = rx.recv().await {
        let _ = app.emit("stt:transcript", &d);
        let state = app.state::<AppState>();
        let guard = state.live.lock().await;
        let Some(rt) = guard.as_ref() else { break };
        if !d.is_final {
            if d.speaker == SpeakerChannel::Interviewer {
                if let Ok(mut p) = rt.partial.lock() {
                    *p = d.text.clone();
                }
                // Speculative pre-retrieval on a stable partial, at most every 1.2 s.
                if let Some(pid) = rt.session.project_id.clone() {
                    if d.text.split_whitespace().count() >= 5 && last_spec.elapsed() >= Duration::from_millis(1200) {
                        last_spec = Instant::now();
                        let (spec, text, app2) = (rt.spec.clone(), d.text.clone(), app.clone());
                        tauri::async_runtime::spawn(async move {
                            let st = app2.state::<AppState>();
                            if let Ok((hits, _, _)) = crate::workspace::engine::retrieve(&st, &pid, &text, 6).await {
                                spec.put(&text, hits);
                            }
                        });
                    }
                }
            }
            continue;
        }
        if let Ok(mut segs) = rt.segs.lock() {
            segs.push_back(Seg { speaker: d.speaker, text: d.text.clone(), at: Instant::now() });
            while segs.len() > 200 {
                segs.pop_front();
            }
        }
        if d.speaker == SpeakerChannel::Interviewer {
            if let Ok(mut p) = rt.partial.lock() {
                p.clear();
            }
        }
        let score = if d.speaker == SpeakerChannel::Interviewer { vad::question_score(&d.text) } else { 0.0 };
        let is_q = score >= vad::QUESTION_THRESHOLD;
        let (sid, dd) = (rt.session.id.clone(), d.clone());
        let started = d.timestamp_ms - d.audio_latency_ms as i64;
        let _ = state
            .db
            .call(move |c| {
                c.execute(
                    "INSERT INTO transcript_segments(session_id,speaker,text,confidence,is_question,started_ms,ended_ms) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    rusqlite::params![sid, dd.speaker.as_str(), dd.text, dd.confidence, is_q as i32, started, dd.timestamp_ms],
                )?;
                Ok(())
            })
            .await;
        let auto = rt.status.lock().map(|s| s.auto_answer).unwrap_or(false);
        let cooled = rt.last_auto.lock().map(|l| l.is_none_or(|t| t.elapsed() >= Duration::from_millis(2500))).unwrap_or(false);
        if is_q && auto && cooled && !rt.triggers_paused.load(Ordering::Relaxed) {
            if let Ok(mut l) = rt.last_auto.lock() {
                *l = Some(Instant::now());
            }
            let speech_end = Instant::now().checked_sub(Duration::from_secs_f64(d.audio_latency_ms / 1000.0));
            drop(guard);
            let _ = answer(&app, "auto_q", None, Some(d.text.clone()), speech_end, Some(d.audio_latency_ms)).await;
        }
    }
}

const LIVE_PROMPT: &str = "You are a real-time technical walkthrough copilot. The user is the candidate/presenter defending \
their own engineering work. Answer the interviewer's latest question with concise, speakable talking points: lead with a 1-sentence \
direct answer, then 2-4 bullets with concrete specifics (design decision, trade-off, failure mode, numbers). Cite code as \
`path:line` ONLY when it appears in the provided context. If context is missing, say what you'd check rather than inventing details. \
Keep it under 140 words. Markdown.";

/// Build the prompt from transcript, screen OCR, (optional) vision snapshot and RAG, then stream it to the HUD.
pub async fn answer(app: &AppHandle, trigger: &str, prompt_override: Option<String>, question: Option<String>, speech_end: Option<Instant>, stt_ms: Option<f64>) -> anyhow::Result<String> {
    let t_trigger = Instant::now();
    let state = app.state::<AppState>();
    let guard = state.live.lock().await;
    let rt = guard.as_ref().ok_or_else(|| anyhow::anyhow!("no live session"))?;
    if let Some(prev) = rt.current_stream.lock().ok().and_then(|mut c| c.take()) {
        crate::state::cancel_stream(app, Some(&prev));
    }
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

    // RAG (bound mode only): speculative L1 cache hit or fresh hybrid search.
    let (mut hits, mut embed_ms, mut search_ms): (Vec<SearchHit>, Option<f64>, Option<f64>) = (vec![], None, None);
    if let Some(pid) = &rt.session.project_id {
        if let Some(cached) = rt.spec.get(&q) {
            hits = cached;
            embed_ms = Some(0.0);
            search_ms = Some(0.0);
        } else {
            let probe = format!("{q}\n{}", crate::workspace::engine::truncate(&screen.text, 400));
            if let Ok((h, e, s)) = crate::workspace::engine::retrieve(&state, pid, &probe, 6).await {
                hits = h;
                embed_ms = Some(e);
                search_ms = Some(s);
            }
        }
    }

    let mut attachments = vec![];
    if trigger == "vision_shot" {
        let overlay = state.overlay_hwnd.load(Ordering::Relaxed);
        let shot = tokio::task::spawn_blocking(move || -> anyhow::Result<(String, String)> {
            let (hwnd, title) = screen_ocr::foreground().filter(|f| f.0 != overlay).unwrap_or((0, "Screen".into()));
            let frame = screen_ocr::capture(hwnd)?;
            Ok((title, screen_ocr::webp_base64(&frame, 1280)?))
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
        attachments.push(MediaAttachment { mime_type: "image/webp".into(), base64_data: shot.1 });
    }

    let mut messages = vec![ChatMessage::system(LIVE_PROMPT, true)];
    if let Some(b) = &rt.brief {
        messages.push(ChatMessage::system(b.clone(), true)); // frozen, prompt-cached prefix
    }
    let user = format!(
        "## Recent transcript (30s)\n{}\n\n## Screen ({}) OCR\n{}\n\n## Retrieved project context\n{}\n\n## Question\n{}",
        recent(30),
        screen.window_title,
        crate::workspace::engine::truncate(&screen.text, 3000),
        if hits.is_empty() { "(none)".to_string() } else { crate::workspace::engine::format_hits(&hits, 12_000) },
        q
    );
    messages.push(ChatMessage { role: "user".into(), content: user, cache_control: false, attachments: attachments.clone() });
    let req = CompletionRequest { model: String::new(), messages, temperature: 0.3, max_tokens: 600, json_schema: None };

    let session_id = rt.session.id.clone();
    let project_id = rt.session.project_id.clone();
    let chunk_ids: Vec<String> = hits.iter().map(|h| h.chunk_uid.clone()).collect();
    let citations: Vec<String> = hits.iter().map(|h| format!("{}:{}-{}", h.file_path, h.start_line, h.end_line)).collect();
    let jitter = rt.stats.first().map(|s| s.jitter_ms());
    let dropped: i64 = rt.stats.iter().map(|s| s.dropped_frames.load(Ordering::Relaxed) as i64).sum();
    let status = rt.status.clone();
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
                rusqlite::params![session_id, trigger_s, q2, o.text, o.provider, serde_json::to_string(&citations).unwrap_or_default(), now_ms()],
            )?;
            Ok(())
        });
        let _ = app.emit("telemetry:span", &ev);
    });
    let mut start_payload = start_payload;
    start_payload["handle_id"] = serde_json::json!(handle);
    let _ = app.emit("answer:start", start_payload);
    if let Ok(mut c) = rt.current_stream.lock() {
        *c = Some(handle.clone());
    }
    Ok(handle)
}

pub async fn close(app: &AppHandle) -> anyhow::Result<Option<String>> {
    let state = app.state::<AppState>();
    let Some(rt) = state.live.lock().await.take() else { return Ok(None) };
    rt.stop.store(true, Ordering::Relaxed);
    for t in &rt.tasks {
        t.abort();
    }
    crate::state::cancel_stream(app, None);
    bootstrap::keep_awake(false);
    stealth::teardown();
    hotkeys::unregister(app);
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
    if rt.session.project_id.is_some() {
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
    }
    if let Some(hide) = panic_hide {
        if let Some(rt) = state.live.lock().await.as_ref() {
            rt.triggers_paused.store(hide, Ordering::Relaxed);
        }
        if hide {
            overlay.hide()?;
            crate::state::cancel_stream(app, None);
        } else {
            let ok = tokio::task::spawn_blocking(stealth::assert_all).await.unwrap_or(0) > 0;
            update_stealth(app, |s| {
                s.excluded_from_capture = ok;
                s.last_verified_unix_ms = now_ms();
            });
            if ok || !state.settings().await.safety_autohide {
                overlay.show()?;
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
            s
        }
        None => LiveStatus::default(),
    }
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
                    answer(&app, "vision_shot", None, None, None, None).await?;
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
            }
            Ok(())
        }
        .await;
        if let Err(e) = r {
            let _ = app.emit("app:error", e.to_string());
        }
    });
}
