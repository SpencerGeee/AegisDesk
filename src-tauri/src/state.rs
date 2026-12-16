//! Decoupled AppState + Mode Coordinator. Mode A and Mode B share ONLY this struct and SQLite (projects.id).
use crate::db::{project_repo as repo, Db};
use crate::llm::{self, CompletionRequest, ProviderConfig, VaultCredentials};
use crate::stt::{whisper_sidecar::WhisperSidecar, SttPreference};
use crate::win32::stealth::StealthStatus;
use crate::workspace::embedder::Embedder;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub fn app_data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("AegisDesk")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    IdleTray,
    ModeA,
    ModeBStandalone,
    ModeBBound,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub providers: Vec<ProviderConfig>,
    pub stt_preference: SttPreference,
    pub auto_answer: bool,
    pub hud_opacity: f32,
    pub whisper_model: String,
    pub ocr_enabled: bool,
    pub safety_autohide: bool,
    pub capture_candidate_mic: bool,
    /// Live web search for questions outside the repo (native grounding or injected results).
    #[serde(default = "yes")]
    pub web_search: bool,
    /// Bumped when a new default provider ships, so saved chains pick it up once (and a later removal sticks).
    #[serde(default)]
    pub providers_rev: u32,
    /// GitHub OAuth App client ID for device-flow sign-in (public value, not a secret).
    #[serde(default)]
    pub github_client_id: String,
    /// Last project bound to a live overlay launch; tray/CLI launches auto-bind it
    /// so repo context is the default, not an accident of which button was pressed.
    #[serde(default)]
    pub last_project_id: Option<String>,
}

pub const PROVIDERS_REV: u32 = 2;

fn yes() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            providers: llm::default_providers(),
            stt_preference: SttPreference::Auto,
            auto_answer: true,
            hud_opacity: 0.88,
            whisper_model: "ggml-base.en-q5_1.bin".into(),
            ocr_enabled: true,
            safety_autohide: true,
            capture_candidate_mic: true,
            web_search: true,
            providers_rev: PROVIDERS_REV,
            github_client_id: String::new(),
            last_project_id: None,
        }
    }
}

pub struct AppState {
    pub db: Db,
    pub auth: Arc<VaultCredentials>,
    pub embedder: Arc<Embedder>,
    pub models_dir: PathBuf,
    pub mode: Mutex<Mode>,
    pub streams: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    pub stealth: Mutex<StealthStatus>,
    pub overlay_hwnd: AtomicIsize,
    /// Self-mute: candidate-mic frames are drained before VAD/STT while true.
    pub mic_muted: Arc<AtomicBool>,
    pub live: tokio::sync::Mutex<Option<crate::session::LiveRuntime>>,
    pub sidecar: OnceLock<Arc<WhisperSidecar>>,
}

impl AppState {
    pub fn new() -> anyhow::Result<Self> {
        let root = app_data_dir();
        let models_dir = root.join("models");
        std::fs::create_dir_all(&models_dir)?;
        Ok(Self {
            db: Db::open(&root.join("aegisdesk.db"))?,
            auth: Arc::new(VaultCredentials),
            embedder: Arc::new(Embedder::new(models_dir.clone())),
            models_dir,
            mode: Mutex::new(Mode::IdleTray),
            streams: Mutex::new(HashMap::new()),
            stealth: Mutex::new(StealthStatus { opacity: 0.88, ..Default::default() }),
            overlay_hwnd: AtomicIsize::new(0),
            mic_muted: Arc::new(AtomicBool::new(false)),
            live: tokio::sync::Mutex::new(None),
            sidecar: OnceLock::new(),
        })
    }

    pub async fn settings(&self) -> AppSettings {
        let mut s: AppSettings = self.db.call(|c| repo::get_setting::<AppSettings>(c, "app")).await.ok().flatten().unwrap_or_default();
        let rev = s.providers_rev;
        if rev < 1 {
            // rev 1: OpenCode Zen (free models) leads the chain.
            if !s.providers.iter().any(|p| p.credential_id.as_deref() == Some("opencode_zen")) {
                s.providers.insert(0, llm::zen());
            }
        }
        if rev < 2 {
            // rev 2: FreeLLMAPI local-router entries (disabled until the user pastes the unified key
            // and starts the local server). Appended so an existing tuned chain keeps its order.
            if !s.providers.iter().any(|p| p.credential_id.as_deref() == Some("freellmapi")) {
                s.providers.extend(llm::freellmapi_providers());
            }
        }
        if rev < PROVIDERS_REV {
            s.providers_rev = PROVIDERS_REV;
        }
        s
    }

    pub fn set_mode(&self, m: Mode) {
        if let Ok(mut g) = self.mode.lock() {
            *g = m;
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode.lock().map(|g| *g).unwrap_or(Mode::IdleTray)
    }

    pub fn sidecar(&self, app: &AppHandle) -> Arc<WhisperSidecar> {
        self.sidecar.get_or_init(|| WhisperSidecar::new(app.clone(), self.models_dir.clone())).clone()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TokenEvent {
    pub handle_id: String,
    pub delta_text: String,
    pub is_final: bool,
    pub usage: Option<Usage>,
    pub error: Option<String>,
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<llm::web::WebSource>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u32,
    pub cached_tokens: u32,
    pub output_tokens: u32,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Default)]
pub struct StreamOutcome {
    pub text: String,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    pub ttft_ms: Option<f64>,
    pub total_ms: f64,
    /// Instant the first token reached the IPC emitter (HUD paint ≈ +1 rAF).
    pub first_token_at: Option<Instant>,
    pub sources: Vec<llm::web::WebSource>,
}

/// Stream an LLM completion to the UI as `llm:token` events batched at ~16 ms (60 fps). Returns the handle id
/// immediately; `on_done` receives the full text + usage for persistence/telemetry. Cancel via `cancel_stream`.
pub fn spawn_llm_stream<F>(app: &AppHandle, req: CompletionRequest, vision: bool, on_done: F) -> String
where
    F: FnOnce(AppHandle, anyhow::Result<StreamOutcome>) + Send + 'static,
{
    let handle_id = crate::db::new_id();
    let hid = handle_id.clone();
    let app2 = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let state = app2.state::<AppState>();
        let chain = state.settings().await.providers;
        let emit = |delta: String, is_final: bool, usage: Option<Usage>, error: Option<String>, provider: Option<String>| {
            let _ = app2.emit("llm:token", TokenEvent { handle_id: hid.clone(), delta_text: delta, is_final, usage, error, provider, sources: None });
        };
        let t0 = Instant::now();
        let result: anyhow::Result<StreamOutcome> = async {
            let mut routed = llm::route_stream(&chain, state.auth.as_ref(), req, vision).await?;
            let mut out = StreamOutcome { provider: routed.provider_label.clone(), model: routed.model.clone(), ..Default::default() };
            let mut buf = String::new();
            let mut last_emit = Instant::now();
            while let Some(chunk) = routed.stream.next().await {
                let c = chunk?;
                if let Some(v) = c.input_tokens { out.usage.input_tokens = v; }
                if let Some(v) = c.cached_tokens { out.usage.cached_tokens = v; }
                if let Some(v) = c.output_tokens { out.usage.output_tokens = v; }
                if !c.sources.is_empty() {
                    for s in c.sources {
                        if !out.sources.contains(&s) { out.sources.push(s); }
                    }
                    let _ = app2.emit("llm:token", TokenEvent { handle_id: hid.clone(), delta_text: String::new(), is_final: false, usage: None, error: None, provider: None, sources: Some(out.sources.clone()) });
                }
                if c.delta_text.is_empty() { continue; }
                if out.ttft_ms.is_none() {
                    out.ttft_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
                    out.first_token_at = Some(Instant::now());
                    emit(c.delta_text.clone(), false, None, None, Some(out.provider.clone()));
                    last_emit = Instant::now();
                } else {
                    buf.push_str(&c.delta_text);
                    if last_emit.elapsed() >= Duration::from_millis(16) {
                        emit(std::mem::take(&mut buf), false, None, None, None);
                        last_emit = Instant::now();
                    }
                }
                out.text.push_str(&c.delta_text);
            }
            if !buf.is_empty() {
                emit(buf, false, None, None, None);
            }
            out.total_ms = t0.elapsed().as_secs_f64() * 1000.0;
            out.usage.cost_usd = llm::estimate_cost(&out.model, out.usage.input_tokens, out.usage.cached_tokens, out.usage.output_tokens);
            Ok(out)
        }
        .await;
        match &result {
            Ok(o) => emit(String::new(), true, Some(o.usage.clone()), None, Some(o.provider.clone())),
            Err(e) => emit(String::new(), true, None, Some(e.to_string()), None),
        }
        if let Ok(mut s) = state.streams.lock() {
            s.remove(&hid);
        }
        on_done(app2.clone(), result);
    });
    if let Ok(mut s) = app.state::<AppState>().streams.lock() {
        s.insert(handle_id.clone(), task.inner().abort_handle());
    }
    handle_id
}

pub fn cancel_stream(app: &AppHandle, handle_id: Option<&str>) -> usize {
    let state = app.state::<AppState>();
    let Ok(mut s) = state.streams.lock() else { return 0 };
    let ids: Vec<String> = match handle_id {
        Some(h) => vec![h.to_string()],
        None => s.keys().cloned().collect(),
    };
    let mut n = 0;
    for id in ids {
        if let Some(h) = s.remove(&id) {
            h.abort();
            let _ = app.emit("llm:token", TokenEvent { handle_id: id, delta_text: String::new(), is_final: true, usage: None, error: Some("cancelled".into()), provider: None, sources: None });
            n += 1;
        }
    }
    n
}
