//! Tier 3: bundled whisper.cpp `whisper-server` sidecar on 127.0.0.1:<ephemeral>. Supervised: restarts with backoff
//! (max 3/min), health-polled, and bound to a kill-on-close Job Object so it dies with the app.
use super::UtteranceTranscriber;
use async_trait::async_trait;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;
use tokio::sync::Mutex;

pub struct WhisperSidecar {
    app: AppHandle,
    models_dir: PathBuf,
    pub model_file: std::sync::Mutex<String>,
    running: Mutex<Option<(u16, CommandChild)>>,
    restarts: std::sync::Mutex<VecDeque<Instant>>,
    http: reqwest::Client,
}

impl WhisperSidecar {
    pub fn new(app: AppHandle, models_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            app,
            models_dir,
            model_file: std::sync::Mutex::new("ggml-base.en-q5_1.bin".into()),
            running: Mutex::new(None),
            restarts: std::sync::Mutex::new(VecDeque::new()),
            http: crate::llm::http_client(),
        })
    }

    pub async fn port(self: &Arc<Self>) -> anyhow::Result<u16> {
        let mut guard = self.running.lock().await;
        if let Some((port, _)) = guard.as_ref() {
            return Ok(*port);
        }
        let backoff = {
            let mut r = self.restarts.lock().map_err(|_| anyhow::anyhow!("poisoned"))?;
            while r.front().is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
                r.pop_front();
            }
            anyhow::ensure!(r.len() < 3, "whisper-server restarted 3x in the last minute; giving up");
            let wait = r.back().map(|last| Duration::from_millis(250u64 << r.len()).saturating_sub(last.elapsed()));
            r.push_back(Instant::now());
            wait
        };
        if let Some(w) = backoff {
            tokio::time::sleep(w).await; // exponential backoff between restarts
        }
        let model_name = self.model_file.lock().map(|m| m.clone()).unwrap_or_default();
        let model = self.models_dir.join(&model_name);
        anyhow::ensure!(model.exists(), "whisper model missing: {} (run scripts/fetch-whisper-sidecar.ps1)", model.display());
        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let (mut events, child) = self
            .app
            .shell()
            .sidecar("whisper-server")?
            .args(["--host", "127.0.0.1", "--port", &port.to_string(), "-m", &model.to_string_lossy()])
            .spawn()?;
        crate::win32::job::adopt(child.pid());
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            while let Some(ev) = events.recv().await {
                if let CommandEvent::Terminated(t) = ev {
                    tracing::warn!("whisper-server terminated: {:?}", t.code);
                    *me.running.lock().await = None;
                    break;
                }
            }
        });
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            if let Ok(r) = self.http.get(format!("http://127.0.0.1:{port}/health")).send().await {
                if r.status().is_success() {
                    break;
                }
            }
            anyhow::ensure!(Instant::now() < deadline, "whisper-server health timeout");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        *guard = Some((port, child));
        Ok(port)
    }

    pub async fn shutdown(&self) {
        if let Some((_, child)) = self.running.lock().await.take() {
            let _ = child.kill();
        }
    }
}

pub struct SidecarTranscriber(pub Arc<WhisperSidecar>);

#[async_trait]
impl UtteranceTranscriber for SidecarTranscriber {
    fn name(&self) -> &'static str {
        "whisper_sidecar"
    }
    async fn transcribe(&self, wav: Vec<u8>) -> anyhow::Result<String> {
        let port = self.0.port().await?;
        let form = reqwest::multipart::Form::new()
            .part("file", reqwest::multipart::Part::bytes(wav).file_name("utt.wav").mime_str("audio/wav")?)
            .text("response_format", "json")
            .text("temperature", "0.0");
        let resp = self.0.http.post(format!("http://127.0.0.1:{port}/inference")).multipart(form).send().await?;
        if !resp.status().is_success() {
            return Err(crate::llm::read_error("whisper_sidecar", resp).await);
        }
        let v: serde_json::Value = resp.json().await?;
        Ok(v["text"].as_str().unwrap_or_default().to_string())
    }
}
