//! Tier 1: Deepgram streaming WebSocket (one socket per channel). Any close/error → Err → router failover.
//! Interviewer → Flux (model-integrated end-of-turn: EagerEndOfTurn / TurnResumed / EndOfTurn), so the answer
//! trigger knows when they've actually finished. Candidate → Nova-3 (no turn logic needed on our own mic).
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

const NOVA_URL: &str = "wss://api.deepgram.com/v1/listen?model=nova-3&encoding=linear16&sample_rate=16000&channels=1\
&interim_results=true&endpointing=300&utterance_end_ms=1000&smart_format=true&punctuate=true";
// ponytail: thresholds fixed; eot 0.7 = Deepgram default, eager 0.5 = earlier speculative start (more TurnResumed).
// Make them settings if users need to trade false starts vs latency.
const FLUX_URL: &str = "wss://api.deepgram.com/v2/listen?model=flux-general-en&encoding=linear16&sample_rate=16000\
&eot_threshold=0.7&eager_eot_threshold=0.5";

/// Flux TurnInfo → (is_final, eager), or None for events that carry no new text decision.
fn flux_event(ev: &str) -> Option<(bool, bool)> {
    match ev {
        "EndOfTurn" => Some((true, false)),
        "EagerEndOfTurn" => Some((false, true)),
        "Update" | "TurnResumed" => Some((false, false)),
        _ => None,
    }
}

#[async_trait]
impl SttEngine for Deepgram {
    fn engine_name(&self) -> &'static str {
        "deepgram_nova3"
    }

    async fn run(&self, channel: SpeakerChannel, rx: &mut mpsc::Receiver<AudioFrame>, out: &mpsc::Sender<TranscriptDelta>) -> anyhow::Result<()> {
        let flux = channel == SpeakerChannel::Interviewer;
        let engine = if flux { "deepgram_flux" } else { "deepgram_nova3" };
        let mut req = (if flux { FLUX_URL } else { NOVA_URL }).into_client_request()?;
        req.headers_mut().insert("Authorization", format!("Token {}", self.key.as_str()).parse()?);
        let (ws, _) = tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::connect_async(req)).await??;
        let (mut tx, mut rxs) = ws.split();
        // Flux judges end-of-turn from audio, so gaps (loopback delivers nothing while the far end is silent)
        // are filled with real silence every 100 ms; Nova only needs a KeepAlive to hold the socket open.
        let mut keepalive = tokio::time::interval(Duration::from_millis(if flux { 100 } else { 4000 }));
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
                    if flux && last_audio.elapsed() >= Duration::from_millis(100) {
                        speech_end.get_or_insert_with(Instant::now);
                        tx.send(Message::Binary(vec![0u8; 3200].into())).await?; // 100 ms @ 16 kHz s16le
                    } else if !flux && last_audio.elapsed() > Duration::from_secs(4) {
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
                    let latency = speech_end.map(|t| t.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
                    if flux {
                        if v["type"] == "Error" { anyhow::bail!("deepgram flux error: {v}"); }
                        if v["type"] != "TurnInfo" { continue; }
                        let Some((is_final, eager)) = flux_event(v["event"].as_str().unwrap_or_default()) else { continue };
                        let text = v["transcript"].as_str().unwrap_or_default().trim().to_string();
                        if text.is_empty() { continue; }
                        out.send(TranscriptDelta {
                            speaker: channel,
                            text,
                            is_final,
                            confidence: v["end_of_turn_confidence"].as_f64().unwrap_or(0.0) as f32,
                            audio_latency_ms: latency,
                            timestamp_ms: now_ms(),
                            engine: engine.into(),
                            eager,
                        }).await?;
                        continue;
                    }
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
                        audio_latency_ms: latency,
                        timestamp_ms: now_ms(),
                        engine: engine.into(),
                        eager: false,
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

#[cfg(test)]
mod tests {
    use super::flux_event;

    #[test]
    fn flux_events_map_to_turn_decisions() {
        assert_eq!(flux_event("EndOfTurn"), Some((true, false)));
        assert_eq!(flux_event("EagerEndOfTurn"), Some((false, true)));
        assert_eq!(flux_event("TurnResumed"), Some((false, false)));
        assert_eq!(flux_event("StartOfTurn"), None);
    }
}
