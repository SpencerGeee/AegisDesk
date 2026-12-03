//! Tier 2: Groq Whisper Large v3 Turbo, dispatched per VAD utterance.
use super::UtteranceTranscriber;
use async_trait::async_trait;
use zeroize::Zeroizing;

pub struct GroqWhisper {
    key: Zeroizing<String>,
    http: reqwest::Client,
}

impl GroqWhisper {
    pub fn new(key: Zeroizing<String>) -> Self {
        Self { key, http: crate::llm::http_client() }
    }
}

#[async_trait]
impl UtteranceTranscriber for GroqWhisper {
    fn name(&self) -> &'static str {
        "groq_whisper"
    }
    async fn transcribe(&self, wav: Vec<u8>) -> anyhow::Result<String> {
        let form = reqwest::multipart::Form::new()
            .part("file", reqwest::multipart::Part::bytes(wav).file_name("utt.wav").mime_str("audio/wav")?)
            .text("model", "whisper-large-v3-turbo")
            .text("response_format", "json")
            .text("language", "en");
        let resp = self
            .http
            .post("https://api.groq.com/openai/v1/audio/transcriptions")
            .bearer_auth(self.key.as_str())
            .multipart(form)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(crate::llm::read_error("groq", resp).await);
        }
        let v: serde_json::Value = resp.json().await?;
        Ok(v["text"].as_str().unwrap_or_default().to_string())
    }
}
