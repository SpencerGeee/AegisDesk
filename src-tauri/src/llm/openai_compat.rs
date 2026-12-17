//! OpenAI-compatible chat completions (OpenAI, OpenRouter, Ollama, vLLM). Prefix caching is automatic server-side.
use super::*;
use eventsource_stream::Eventsource;
use serde_json::{json, Value};

pub struct OpenAiCompat {
    base: String,
    key: Option<Zeroizing<String>>,
    http: reqwest::Client,
    first_byte: Duration,
}

impl OpenAiCompat {
    pub fn new(base: &str, key: Option<Zeroizing<String>>) -> Self {
        let base = base.trim_end_matches('/');
        // Local dead-endpoints (FreeLLMAPI/Ollama down) refuse instantly; when
        // they accept but stall it's queueing — fail over fast at 8s. OmniRoute
        // (:20128) is a GATEWAY to slow upstreams (agy/Kiro queue 10-20s before
        // headers): the 8s bound aborted healthy-but-slow streams and cascaded
        // (~25-32s TTFT measured). Gateway gets the full remote bound.
        let first_byte = if base.contains(":20128") {
            FIRST_BYTE_TIMEOUT
        } else if base.contains("127.0.0.1") || base.contains("localhost") {
            Duration::from_secs(8)
        } else {
            FIRST_BYTE_TIMEOUT
        };
        Self { base: base.into(), key, http: http_client(), first_byte }
    }
}

pub fn messages_json(msgs: &[ChatMessage]) -> Vec<Value> {
    msgs.iter()
        .map(|m| {
            if m.attachments.is_empty() {
                json!({"role": m.role, "content": m.content})
            } else {
                let mut parts = vec![json!({"type": "text", "text": m.content})];
                parts.extend(m.attachments.iter().map(|a| {
                    json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", a.mime_type, a.base64_data)}})
                }));
                json!({"role": m.role, "content": parts})
            }
        })
        .collect()
}

#[async_trait]
impl LLMProvider for OpenAiCompat {
    fn provider_id(&self) -> &'static str {
        "openai_compat"
    }
    fn supports_vision(&self, model: &str) -> bool {
        let m = model.to_lowercase();
        // FreeLLMAPI-style router aliases: the gateway itself restricts image requests to vision
        // models (422 if none are ready), so claiming vision here just lets it try and fail over.
        if m == "auto" || m.starts_with("auto:") {
            return true;
        }
        ["gpt-4o", "gpt-4.1", "gpt-5", "vision", "llava", "gemini", "claude", "qwen2.5-vl", "o3", "o4", "-vl", "deepseek-v4", "mimo", "hy4"].iter().any(|k| m.contains(k))
    }
    fn supports_prompt_caching(&self, _model: &str) -> bool {
        true
    }

    async fn stream_completion(&self, req: CompletionRequest) -> anyhow::Result<TokenStream> {
        let mut body = json!({
            "model": req.model,
            "messages": messages_json(&req.messages),
            "temperature": req.temperature,
            "max_tokens": req.max_tokens,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        if req.json_schema.is_some() {
            body["response_format"] = json!({"type": "json_object"});
        }
        // Zen's free models all reason by default; thinking first would cost seconds of TTFT in a live call.
        // Local routers (FreeLLMAPI at 127.0.0.1) front the same reasoning models — measured
        // 14-38s TTFT with reasoning on. Suppress there too; routers that reject the field
        // 400 and the retry below resends without it.
        let no_think = self.base.contains("opencode.ai") || self.base.contains("127.0.0.1") || self.base.contains("localhost");
        if no_think {
            body["reasoning_effort"] = json!("none");
        }
        let send = |body: &Value| {
            let mut rb = self.http.post(format!("{}/chat/completions", self.base)).json(body);
            if let Some(k) = &self.key {
                rb = rb.bearer_auth(k.as_str());
            }
            rb.send()
        };
        let mut resp = send_bounded_timeout(send(&body), self.first_byte).await?;
        if no_think && resp.status() == reqwest::StatusCode::BAD_REQUEST {
            if let Some(o) = body.as_object_mut() {
                o.remove("reasoning_effort"); // model doesn't accept "none"
            }
            resp = send_bounded_timeout(send(&body), self.first_byte).await?;
        }
        if !resp.status().is_success() {
            return Err(read_error("openai_compat", resp).await);
        }
        let stream = resp.bytes_stream().eventsource().filter_map(|ev| async move {
            let ev = match ev {
                Ok(e) => e,
                Err(e) => return Some(Err(anyhow::anyhow!("SSE: {e}"))),
            };
            if ev.data.trim() == "[DONE]" {
                return Some(Ok(StreamChunk { is_final: true, ..Default::default() }));
            }
            let v: Value = serde_json::from_str(&ev.data).ok()?;
            let delta = v["choices"][0]["delta"]["content"].as_str().unwrap_or_default().to_string();
            let usage = &v["usage"];
            if delta.is_empty() && usage.is_null() {
                return None;
            }
            Some(Ok(StreamChunk {
                delta_text: delta,
                input_tokens: usage["prompt_tokens"].as_u64().map(|x| x as u32),
                cached_tokens: usage["prompt_tokens_details"]["cached_tokens"].as_u64().map(|x| x as u32),
                output_tokens: usage["completion_tokens"].as_u64().map(|x| x as u32),
                is_final: false,
                ..Default::default()
            }))
        });
        Ok(Box::pin(stream))
    }
}
