pub mod anthropic;
pub mod gemini;
pub mod openai_compat;
pub mod web;

use async_trait::async_trait;
use futures::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthCredential {
    ApiKey { secret: String },
    BearerToken { token: String, expires_at_unix: Option<i64> },
    None, // Local Ollama / vLLM
}

impl AuthCredential {
    pub fn secret(&self) -> Option<&str> {
        match self {
            AuthCredential::ApiKey { secret } => Some(secret),
            AuthCredential::BearerToken { token, .. } => Some(token),
            AuthCredential::None => None,
        }
    }
}

#[async_trait]
pub trait AuthCredentialProvider: Send + Sync {
    async fn resolve(&self, provider_id: &str) -> anyhow::Result<AuthCredential>;
    async fn store_secret(&self, provider_id: &str, secret: &str) -> anyhow::Result<()>;
    async fn delete_secret(&self, provider_id: &str) -> anyhow::Result<()>;
}

/// Windows Credential Manager first; `<ID>_API_KEY` env var as a dev/CI fallback (never persisted by us).
/// OAuthAdapter slot: add a `BearerToken` branch here once a provider offers officially supported third-party OAuth.
pub struct VaultCredentials;

#[async_trait]
impl AuthCredentialProvider for VaultCredentials {
    async fn resolve(&self, provider_id: &str) -> anyhow::Result<AuthCredential> {
        let id = provider_id.to_string();
        let secret: Option<Zeroizing<String>> =
            tokio::task::spawn_blocking(move || crate::win32::cred_vault::read(&id)).await??;
        if let Some(s) = secret {
            return Ok(AuthCredential::ApiKey { secret: s.to_string() });
        }
        match std::env::var(format!("{}_API_KEY", provider_id.to_uppercase())) {
            Ok(s) if !s.is_empty() => Ok(AuthCredential::ApiKey { secret: s }),
            _ => Ok(AuthCredential::None),
        }
    }
    async fn store_secret(&self, provider_id: &str, secret: &str) -> anyhow::Result<()> {
        let (id, s) = (provider_id.to_string(), Zeroizing::new(secret.to_string()));
        tokio::task::spawn_blocking(move || crate::win32::cred_vault::write(&id, &s)).await?
    }
    async fn delete_secret(&self, provider_id: &str) -> anyhow::Result<()> {
        let id = provider_id.to_string();
        tokio::task::spawn_blocking(move || crate::win32::cred_vault::delete(&id)).await?
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAttachment {
    pub mime_type: String,
    pub base64_data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub cache_control: bool,
    pub attachments: Vec<MediaAttachment>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>, cache: bool) -> Self {
        Self { role: "system".into(), content: content.into(), cache_control: cache, attachments: vec![] }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: "user".into(), content: content.into(), cache_control: false, attachments: vec![] }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompletionRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub temperature: f32,
    pub max_tokens: u32,
    pub json_schema: Option<serde_json::Value>,
    /// Live web search query; None = repo/model knowledge only. Ignored for JSON requests.
    #[serde(default)]
    pub web_query: Option<web::WebQuery>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StreamChunk {
    pub delta_text: String,
    pub input_tokens: Option<u32>,
    pub cached_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub is_final: bool,
    /// Web pages the answer was grounded on (native grounding or injected search).
    #[serde(default)]
    pub sources: Vec<web::WebSource>,
}

pub type TokenStream = Pin<Box<dyn Stream<Item = anyhow::Result<StreamChunk>> + Send>>;

/// HTTP status errors carry the status so the router can decide whether to retry/fail over.
#[derive(Debug, thiserror::Error)]
#[error("{provider} HTTP {status}: {body}")]
pub struct HttpError {
    pub provider: String,
    pub status: u16,
    pub retry_after_ms: Option<u64>,
    pub body: String,
}

#[async_trait]
pub trait LLMProvider: Send + Sync {
    fn provider_id(&self) -> &'static str;
    fn supports_vision(&self, model: &str) -> bool;
    fn supports_prompt_caching(&self, model: &str) -> bool;
    async fn stream_completion(&self, req: CompletionRequest) -> anyhow::Result<TokenStream>;
    /// Object-safe JSON completion; typed wrapper is `complete_typed`.
    async fn complete_json(&self, req: CompletionRequest) -> anyhow::Result<serde_json::Value> {
        let mut s = self.stream_completion(req).await?;
        let mut text = String::new();
        while let Some(c) = s.next().await {
            text.push_str(&c?.delta_text);
        }
        extract_json(&text)
    }
}

/// Pull the first JSON object/array out of model text (handles ```json fences and prose).
pub fn extract_json(text: &str) -> anyhow::Result<serde_json::Value> {
    if let Ok(v) = serde_json::from_str(text.trim()) {
        return Ok(v);
    }
    let start = text.find(['{', '[']).ok_or_else(|| anyhow::anyhow!("no JSON in model output"))?;
    let end = text.rfind(['}', ']']).ok_or_else(|| anyhow::anyhow!("no JSON end in model output"))?;
    Ok(serde_json::from_str(&text[start..=end])?)
}

pub async fn read_error(provider: &str, resp: reqwest::Response) -> anyhow::Error {
    let status = resp.status().as_u16();
    let retry_after_ms = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<f64>().ok())
        .map(|s| (s * 1000.0) as u64);
    let body = resp.text().await.unwrap_or_default();
    HttpError { provider: provider.into(), status, retry_after_ms, body: body.chars().take(500).collect() }.into()
}

/// One process-wide client (clones share the pool): every answer reuses a warm TCP+TLS+HTTP/2 connection instead
/// of paying a fresh handshake (~100-400 ms on a slow machine). HTTP/2 pings keep idle connections alive.
pub fn http_client() -> reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(300))
            .tcp_keepalive(Duration::from_secs(30))
            .tcp_nodelay(true)
            .http2_keep_alive_interval(Duration::from_secs(20))
            .http2_keep_alive_while_idle(true)
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default()
    })
    .clone()
}

/// Open (or refresh) pooled connections to the first enabled providers so the next answer skips DNS/TCP/TLS.
/// Unauthenticated GET of the API root: the status is irrelevant, only the live connection matters.
pub async fn prewarm(chain: &[ProviderConfig]) {
    let http = http_client();
    let hits = chain.iter().filter(|c| c.enabled).take(2).map(|c| {
        let req = http.get(&c.base_url).timeout(Duration::from_secs(5)).send();
        async move {
            let _ = req.await;
        }
    });
    futures::future::join_all(hits).await;
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenaiCompat,
    Gemini,
    Anthropic,
}

/// One entry of the user-configured fallback chain. `credential_id` names the Credential Manager entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub label: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub model: String,
    pub credential_id: Option<String>,
    pub enabled: bool,
}

pub const ZEN_BASE: &str = "https://opencode.ai/zen/v1";

pub const FREELLMAPI_BASE: &str = "http://127.0.0.1:3001/v1";

/// FreeLLMAPI (https://github.com/tashfeenahmed/freellmapi): a *local* OpenAI-compatible router the
/// user runs themselves (desktop app / Docker, default port 3001) pooling free tiers behind one
/// unified `freellmapi-…` key. Ships disabled: with no local server a request would just burn
/// retries before failover lands on a real provider — the user enables it after pasting the key.
/// Pinned ids are FreeLLMAPI routing strings, not upstream ids: `auto:fast` lets its router pick the
/// fastest ready model, `gemini-2.5-flash` / `qwen3-coder-free` are documented pinned families.
/// Any other ready id from its live `/models` list can be typed into the model field in Settings.
pub fn freellmapi_providers() -> Vec<ProviderConfig> {
    let p = |label: &str, model: &str| ProviderConfig {
        label: label.into(),
        kind: ProviderKind::OpenaiCompat,
        base_url: FREELLMAPI_BASE.into(),
        model: model.into(),
        credential_id: Some("freellmapi".into()),
        enabled: false,
    };
    vec![
        p("FreeLLMAPI · auto:fast", "auto:fast"),
        p("FreeLLMAPI · Gemini 2.5 Flash", "gemini-2.5-flash"),
        p("FreeLLMAPI · Qwen3 Coder", "qwen3-coder-free"),
    ]
}

/// OpenCode Zen: OpenAI-compatible gateway with free models (list changes; Settings fetches it live).
pub fn zen() -> ProviderConfig {
    ProviderConfig {
        label: "OpenCode Zen".into(),
        kind: ProviderKind::OpenaiCompat,
        base_url: ZEN_BASE.into(),
        model: "deepseek-v4.1-flash-free".into(),
        credential_id: Some("opencode_zen".into()),
        enabled: true,
    }
}

/// Providers that hit a quota/rate limit (or an upstream ban) are skipped until
/// an expiry, so a dead tier costs one fast failure instead of retry sleeps on
/// every answer. Persisted to `provider_cooldowns.json` in the app data dir:
/// without persistence every app restart re-pays the banned-provider attempts
/// on the first solve (~25-35s measured) before re-learning to skip them.
static COOLDOWN: std::sync::Mutex<Vec<(String, i64)>> = std::sync::Mutex::new(Vec::new());
static COOLDOWN_LOADED: std::sync::Once = std::sync::Once::new();

fn cooldowns_file() -> std::path::PathBuf {
    crate::state::app_data_dir().join("provider_cooldowns.json")
}

fn cooldowns_now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Parse persisted cooldowns, dropping expired entries. Pure (unit-tested).
fn parse_cooldowns(text: &str, now_ms: i64) -> Vec<(String, i64)> {
    let Ok(map) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(text) else {
        return vec![];
    };
    map.into_iter()
        .filter_map(|(label, v)| v.as_i64().filter(|until| *until > now_ms).map(|until| (label, until)))
        .collect()
}

fn ensure_cooldowns_loaded() {
    COOLDOWN_LOADED.call_once(|| {
        if let Ok(text) = std::fs::read_to_string(cooldowns_file()) {
            let loaded = parse_cooldowns(&text, cooldowns_now_ms());
            if let Ok(mut c) = COOLDOWN.lock() {
                for entry in loaded {
                    if !c.iter().any(|(l, _)| *l == entry.0) {
                        c.push(entry);
                    }
                }
            }
        }
    });
}

fn persist_cooldowns() {
    let snapshot: Vec<(String, i64)> = COOLDOWN.lock().map(|c| c.clone()).unwrap_or_default();
    let now = cooldowns_now_ms();
    let map: serde_json::Map<String, serde_json::Value> = snapshot
        .into_iter()
        .filter(|(_, until)| *until > now)
        .map(|(label, until)| (label, serde_json::json!(until)))
        .collect();
    let file = cooldowns_file();
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = file.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::json!(map).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &file);
    }
}

fn cooling(label: &str) -> bool {
    ensure_cooldowns_loaded();
    let now = cooldowns_now_ms();
    COOLDOWN.lock().map(|c| c.iter().any(|(l, until)| l == label && *until > now)).unwrap_or(false)
}

fn cool(label: &str, secs: u64) {
    ensure_cooldowns_loaded();
    if let Ok(mut c) = COOLDOWN.lock() {
        c.retain(|(l, _)| l != label);
        c.push((label.into(), cooldowns_now_ms() + (secs as i64) * 1000));
    }
    persist_cooldowns();
}

/// Labels currently skipped for quota, for the UI.
pub fn cooling_labels() -> Vec<String> {
    ensure_cooldowns_loaded();
    let now = cooldowns_now_ms();
    COOLDOWN.lock().map(|c| c.iter().filter(|(_, u)| *u > now).map(|(l, _)| l.clone()).collect()).unwrap_or_default()
}

pub fn default_providers() -> Vec<ProviderConfig> {
    let p = |label: &str, kind, base: &str, model: &str, cred: Option<&str>, enabled| ProviderConfig {
        label: label.into(),
        kind,
        base_url: base.into(),
        model: model.into(),
        credential_id: cred.map(Into::into),
        enabled,
    };
    let mut chain = vec![
        zen(),
        p("Gemini", ProviderKind::Gemini, "https://generativelanguage.googleapis.com/v1beta", "gemini-2.5-flash", Some("gemini"), true),
        p("Anthropic", ProviderKind::Anthropic, "https://api.anthropic.com/v1", "claude-haiku-5-5", Some("anthropic"), true),
        p("OpenAI", ProviderKind::OpenaiCompat, "https://api.openai.com/v1", "gpt-4o-mini", Some("openai"), true),
        p("OpenRouter", ProviderKind::OpenaiCompat, "https://openrouter.ai/api/v1", "openai/gpt-4o-mini", Some("openrouter"), true),
        p("Ollama (local)", ProviderKind::OpenaiCompat, "http://127.0.0.1:11434/v1", "llama3.1:8b", None, true),
    ];
    // FreeLLMAPI entries sit disabled at the tail (after Ollama): enable + key them in Settings to use.
    chain.extend(freellmapi_providers());
    chain
}

async fn build_provider(cfg: &ProviderConfig, auth: &dyn AuthCredentialProvider) -> anyhow::Result<Arc<dyn LLMProvider>> {
    let cred = match &cfg.credential_id {
        Some(id) => auth.resolve(id).await?,
        None => AuthCredential::None,
    };
    if cfg.credential_id.is_some() && cred.secret().is_none() {
        anyhow::bail!("{}: no API key in Credential Manager", cfg.label);
    }
    let key = cred.secret().map(|s| Zeroizing::new(s.to_string()));
    Ok(match cfg.kind {
        ProviderKind::OpenaiCompat => Arc::new(openai_compat::OpenAiCompat::new(&cfg.base_url, key)),
        ProviderKind::Gemini => Arc::new(gemini::Gemini::new(&cfg.base_url, key.unwrap_or_default())),
        ProviderKind::Anthropic => Arc::new(anthropic::Anthropic::new(&cfg.base_url, key.unwrap_or_default())),
    })
}

/// Bound on time-to-first-byte (response headers) for streaming sends. A provider that
/// hangs before headers — queued upstream behind a rate limit, dead gateway — must fail
/// over instead of stalling TTFT unbounded. Body streaming after headers is unaffected
/// (a reqwest total timeout would cut long answers). Elapsed maps to a plain anyhow
/// error, which `retryable()` treats as non-retryable: break to the next provider now.
pub const FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(20);

pub async fn send_bounded(f: impl std::future::Future<Output = reqwest::Result<reqwest::Response>>) -> anyhow::Result<reqwest::Response> {
    send_bounded_timeout(f, FIRST_BYTE_TIMEOUT).await
}

pub async fn send_bounded_timeout(
    f: impl std::future::Future<Output = reqwest::Result<reqwest::Response>>,
    bound: Duration,
) -> anyhow::Result<reqwest::Response> {
    match tokio::time::timeout(bound, f).await {
        Ok(r) => Ok(r?),
        Err(_) => Err(anyhow::anyhow!("timed out waiting for first byte")),
    }
}

fn retryable(e: &anyhow::Error) -> bool {
    // First-byte timeouts happen when a gateway (OmniRoute) is cold: one retry
    // after warm-up typically succeeds (measured 20s timeout -> 1.3s headers).
    if e.to_string().contains("timed out waiting for first byte") {
        return true;
    }
    match e.downcast_ref::<HttpError>() {
        Some(h) => matches!(h.status, 408 | 429 | 500 | 502 | 503 | 504 | 529),
        None => e.downcast_ref::<reqwest::Error>().is_some(),
    }
}

pub struct RoutedStream {
    pub provider_label: String,
    pub model: String,
    pub stream: TokenStream,
}

/// Cascade through the fallback chain: per provider, retry 429/5xx/network with 200ms → 600ms backoff (or Retry-After),
/// then move to the next enabled provider. Failover happens before the first token only.
/// Ranking for precise (solve) vision runs: stronger reasoners first.
/// Spoken answers keep chain order (fastest first); coding solves trade a
/// little latency for correctness (Smog's Fast/Precise listen-mode split).
fn solve_rank(model: &str) -> u8 {
    let m = model.to_lowercase();
    if m.contains("sonnet") {
        0
    } else if m.contains("opus") {
        1
    } else if m.contains("gpt-5") {
        2
    } else if m.contains("o3") || m.contains("o4-") {
        3
    } else if m.contains("-pro") || m.contains(" pro") {
        4
    } else if m.contains("haiku") {
        5
    } else if m.contains("gemini") {
        6
    } else {
        7
    }
}

pub async fn route_stream(chain: &[ProviderConfig], auth: &dyn AuthCredentialProvider, mut req: CompletionRequest, need_vision: bool) -> anyhow::Result<RoutedStream> {
    // Sentinel from the live solve path: reorder vision-capable providers
    // strongest-first instead of chain order (see solve_rank).
    let precise = req.model == "__solve__";
    if precise {
        req.model.clear();
    }
    let mut errors = vec![];
    // Global failover budget: without it, a long chain of hanging providers stacks
    // per-provider first-byte timeouts into minutes of TTFT (observed 221s).
    let started = std::time::Instant::now();
    // Precise solves get a wider budget: a banned upstream can burn ~15s per
    // attempt inside the router before its 401 lands, and aborting at 35s
    // left the working provider untried (observed: two Kiro 401s, then
    // budget exhausted, no answer at all).
    let failover_budget = Duration::from_secs(if precise { 90 } else { 35 });
    if req.json_schema.is_some() {
        req.web_query = None;
    }
    let mut injected: Option<(String, Vec<web::WebSource>)> = None; // fetched once, reused across failover
    // Pasted URLs, or deep mode with a page-content backend (Firecrawl/Tavily) -> inject for every provider.
    let inject_all = match &req.web_query {
        Some(w) => !w.urls.is_empty() || (w.deep && web::has_premium(auth).await),
        None => false,
    };
    // Cooling providers go last: still a chance if everything else is down.
    // Precise (solve) ranking applies WITHIN each group only — sorting the
    // whole list by rank would resurrect cooled/banned providers to the front
    // (observed: banned Kiro sonnet/haiku retried on every solve, +20s TTFT).
    let enabled: Vec<&ProviderConfig> = chain.iter().filter(|c| c.enabled).collect();
    let mut hot: Vec<&ProviderConfig> = enabled.iter().filter(|c| !cooling(&c.label)).copied().collect();
    let mut cold: Vec<&ProviderConfig> = enabled.iter().filter(|c| cooling(&c.label)).copied().collect();
    if precise && need_vision {
        hot.sort_by_key(|c| solve_rank(&c.model)); // stable: chain order breaks ties
        cold.sort_by_key(|c| solve_rank(&c.model));
    }
    hot.extend(cold);
    let ordered = hot;
    let mut tried_hot = false;
    for cfg in ordered {
        // Never budget-abort before at least one non-cooling provider was tried.
        if tried_hot && started.elapsed() > failover_budget {
            errors.push(format!("failover budget exhausted after {}s", started.elapsed().as_secs()));
            break;
        }
        let provider = match build_provider(cfg, auth).await {
            Ok(p) => p,
            Err(e) => {
                errors.push(e.to_string());
                continue;
            }
        };
        if need_vision && !provider.supports_vision(&cfg.model) {
            errors.push(format!("{}: model lacks vision", cfg.label));
            continue;
        }
        if !cooling(&cfg.label) {
            tried_hot = true;
        }
        req.model = cfg.model.clone();
        // Otherwise Gemini/Anthropic ground natively (model decides); OpenAI-compatible providers get results injected.
        let mut call = req.clone();
        let mut sources = vec![];
        if let Some(q) = req.web_query.as_ref().filter(|_| inject_all || cfg.kind == ProviderKind::OpenaiCompat) {
            if injected.is_none() {
                let rs = web::gather(auth, q, 5).await;
                injected = Some((if rs.is_empty() { String::new() } else { web::format_results(&rs) }, web::sources(&rs)));
            }
            if let Some((text, srcs)) = &injected {
                if let Some(last) = call.messages.iter_mut().rev().find(|m| m.role == "user") {
                    last.content.push_str(text);
                }
                sources = srcs.clone();
            }
            call.web_query = None;
        }
        for (attempt, backoff) in [200u64, 600, 0].iter().enumerate() {
            match provider.stream_completion(call.clone()).await {
                Ok(stream) => {
                    let stream: TokenStream = if sources.is_empty() {
                        stream
                    } else {
                        let first = StreamChunk { sources, ..Default::default() };
                        Box::pin(futures::stream::once(async move { Ok(first) }).chain(stream))
                    };
                    return Ok(RoutedStream { provider_label: cfg.label.clone(), model: cfg.model.clone(), stream });
                }
                Err(e) => {
                    // 401/403 = dead/banned upstream credential (e.g. OmniRoute Kiro
                    // connection banned): bench it hard and move on NOW — retrying
                    // just re-hammers the ban and stacks seconds onto TTFT. An
                    // explicit ban/suspension stays benched for an hour.
                    if let Some(h) = e.downcast_ref::<HttpError>().filter(|h| h.status == 401 || h.status == 403) {
                        let banned = ["banned", "suspend"].iter().any(|k| h.body.to_lowercase().contains(k));
                        cool(&cfg.label, if banned { 3600 } else { 300 });
                        errors.push(format!("{}: auth rejected (HTTP {})", cfg.label, h.status));
                        break;
                    }
                    // 429 = quota/rate limit: retrying the same provider just adds seconds. Bench it, move on now.
                    if let Some(h) = e.downcast_ref::<HttpError>().filter(|h| h.status == 429) {
                        let quota = ["quota", "exhaust", "limit reached", "freeusagelimit", "insufficient", "paused", "rate_limit"].iter().any(|k| h.body.to_lowercase().contains(k));
                        cool(&cfg.label, if quota { 600 } else { 60 });
                        errors.push(format!("{}: {}", cfg.label, if quota { "quota exhausted" } else { "rate limited" }));
                        break;
                    }
                    let retry = retryable(&e) && attempt < 2;
                    let wait = e.downcast_ref::<HttpError>().and_then(|h| h.retry_after_ms).unwrap_or(*backoff).min(5_000);
                    errors.push(format!("{}: {e}", cfg.label));
                    if !retry {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                }
            }
        }
    }
    anyhow::bail!("all LLM providers failed: {}", errors.join(" | "))
}

pub async fn route_json(chain: &[ProviderConfig], auth: &dyn AuthCredentialProvider, req: CompletionRequest) -> anyhow::Result<serde_json::Value> {
    let mut routed = route_stream(chain, auth, req, false).await?;
    let mut text = String::new();
    while let Some(c) = routed.stream.next().await {
        text.push_str(&c?.delta_text);
    }
    extract_json(&text)
}

pub async fn complete_typed<T: for<'de> Deserialize<'de>>(chain: &[ProviderConfig], auth: &dyn AuthCredentialProvider, req: CompletionRequest) -> anyhow::Result<T> {
    Ok(serde_json::from_value(route_json(chain, auth, req).await?)?)
}

/// Rough USD per 1M tokens (input, cached input, output). ponytail: static table; move to settings if prices churn.
pub fn estimate_cost(model: &str, input: u32, cached: u32, output: u32) -> f64 {
    let m = model.to_lowercase();
    // Free-router aliases (`auto`, `auto:fast`, …-free) cost nothing through the local gateway;
    // without this check `auto:fast`/`…-flash-free` would be billed at Flash rates in telemetry.
    let (i, c, o) = if m == "auto" || m.starts_with("auto:") || m.ends_with("-free") || m.contains(":free") {
        (0.0, 0.0, 0.0)
    } else if m.contains("flash") {
        (0.30, 0.075, 2.50)
    } else if m.contains("gemini") {
        (1.25, 0.31, 10.0)
    } else if m.contains("haiku") {
        (1.0, 0.10, 5.0)
    } else if m.contains("claude") {
        (3.0, 0.30, 15.0)
    } else if m.contains("mini") {
        (0.15, 0.075, 0.60)
    } else if m.contains("gpt") {
        (2.5, 1.25, 10.0)
    } else {
        (0.0, 0.0, 0.0) // local
    };
    let uncached = input.saturating_sub(cached) as f64;
    (uncached * i + cached as f64 * c + output as f64 * o) / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_fenced_json() {
        let v = extract_json("Here:\n```json\n{\"a\": [1,2]}\n```").unwrap();
        assert_eq!(v["a"][1], 2);
    }

    #[test]
    fn solve_rank_orders_stronger_reasoners_first() {
        let mut ms = vec!["kr/claude-haiku-4.5", "agy/gemini-3-flash", "kr/claude-sonnet-4.5", "kr/claude-opus-4.5"];
        ms.sort_by_key(|m| solve_rank(m));
        assert_eq!(ms, vec!["kr/claude-sonnet-4.5", "kr/claude-opus-4.5", "kr/claude-haiku-4.5", "agy/gemini-3-flash"]);
    }

    #[test]
    fn parse_cooldowns_drops_expired_and_garbage() {
        let v = parse_cooldowns(r#"{"banned": 9999999999999, "stale": 1000, "bad": "x"}"#, 1_700_000_000_000);
        assert_eq!(v, vec![("banned".to_string(), 9_999_999_999_999)]);
        assert!(parse_cooldowns("not json", 0).is_empty());
    }

    #[test]
    fn cost_counts_cached_tokens_cheaper() {
        assert!(estimate_cost("gemini-2.5-flash", 10_000, 8_000, 100) < estimate_cost("gemini-2.5-flash", 10_000, 0, 100));
    }
}
