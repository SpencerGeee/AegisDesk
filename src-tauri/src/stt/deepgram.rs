//! Tier 1: Deepgram Nova-3 streaming WebSocket (one socket per channel). Any close/error → Err → router failover.
use super::*;
use futures::{SinkExt, StreamExt};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use zeroize::Zeroizing;

pub struct Deepgram {
    key: Zeroizing<String>,
}

impl Deepgram {
    pub fn new(key: Zeroizing<String>) -> Self {
        Self { key }
    }
}

const URL: &str = "wss://api.deepgram.com/v1/listen?model=nova-3&encoding=linear16&sample_rate=16000&channels=1\
&interim_results=true&endpointing=300&utterance_end_ms=1000&smart_format=true&punctuate=true";

#[async_trait]
impl SttEngine for Deepgram {
    fn engine_name(&self) -> &'static str {
        "deepgram_nova3"
    }

    async fn run(&self, channel: SpeakerChannel, rx: &mut mpsc::Receiver<AudioFrame>, out: &mpsc::Sender<TranscriptDelta>) -> anyhow::Result<()> {
        let mut req = URL.into_client_request()?;
        req.headers_mut().insert("Authorization", format!("Token {}", self.key.as_str()).parse()?);
        let (ws, _) = tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::connect_async(req)).await??;
        let (mut tx, mut rxs) = ws.split();
        let mut keepalive = tokio::time::interval(Duration::from_secs(4));
        let mut last_audio = Instant::now();
        let mut committed = String::new();
        let mut speech_end: Option<Instant> = None;
        loop {
            tokio::select! {
                frame = rx.recv() => match frame {
                    Some(f) => {
                        if !f.speech && speech_end.is_none() { speech_end = Some(Instant::now()); }
                        if f.speech { speech_end = None; }
                        let bytes: Vec<u8> = f.pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
                        tx.send(Message::Binary(bytes.into())).await?;
                        last_audio = Instant::now();
                    }
                    None => {
                        let _ = tx.send(Message::Text(r#"{"type":"CloseStream"}"#.into())).await;
                        return Ok(());
                    }
                },
                _ = keepalive.tick() => {
                    if last_audio.elapsed() > Duration::from_secs(4) {
                        tx.send(Message::Text(r#"{"type":"KeepAlive"}"#.into())).await?;
                    }
                },
                msg = rxs.next() => {
                    let msg = match msg {
                        Some(m) => m?,
                        None => anyhow::bail!("deepgram socket closed"),
                    };
                    let text = match msg {
                        Message::Text(t) => t.to_string(),
                        Message::Close(c) => anyhow::bail!("deepgram closed: {c:?}"),
                        _ => continue,
                    };
                    let v: serde_json::Value = serde_json::from_str(&text)?;
                    // UtteranceEnd fires on word-gap even when noise keeps endpointing from ever
                    // sending speech_final, so a pending turn is never stuck un-finalised.
                    let utterance_end = v["type"] == "UtteranceEnd";
                    if !utterance_end && v["type"] != "Results" { continue; }
                    let alt = &v["channel"]["alternatives"][0];
                    let piece = alt["transcript"].as_str().unwrap_or_default();
                    let is_final = utterance_end || v["is_final"].as_bool().unwrap_or(false);
                    let speech_final = utterance_end || v["speech_final"].as_bool().unwrap_or(false);
                    let joined = |a: &str, b: &str| if a.is_empty() { b.to_string() } else if b.is_empty() { a.to_string() } else { format!("{a} {b}") };
                    if is_final { committed = joined(&committed, piece); }
                    let emit_final = speech_final && !committed.is_empty();
                    if utterance_end && !emit_final { continue; }
                    let text = if is_final { committed.clone() } else { joined(&committed, piece) };
                    if text.is_empty() { continue; }
                    out.send(TranscriptDelta {
                        speaker: channel,
                        text,
                        is_final: emit_final,
                        confidence: alt["confidence"].as_f64().unwrap_or(0.0) as f32,
                        audio_latency_ms: speech_end.map(|t| t.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0),
                        timestamp_ms: now_ms(),
                        engine: "deepgram_nova3".into(),
                    }).await?;
                    if emit_final { committed.clear(); }
                }
            }
        }
    }

    async fn health_check(&self) -> bool {
        !self.key.is_empty()
    }
}
