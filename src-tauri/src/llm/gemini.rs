//! Native Gemini streamGenerateContent SSE. Gemini 2.5 applies implicit context caching to the stable
//! system-instruction prefix (frozen project brief); cached tokens surface as `cachedContentTokenCount`.
use super::*;
use eventsource_stream::Eventsource;
use serde_json::{json, Value};

pub struct Gemini {
    base: String,
    key: Zeroizing<String>,
    http: reqwest::Client,
}

impl Gemini {
    pub fn new(base: &str, key: Zeroizing<String>) -> Self {
        Self { base: base.trim_end_matches('/').into(), key, http: http_client() }
    }
}

#[async_trait]
impl LLMProvider for Gemini {
    fn provider_id(&self) -> &'static str {
        "gemini"
    }
    fn supports_vision(&self, _model: &str) -> bool {
        true
    }
    fn supports_prompt_caching(&self, _model: &str) -> bool {
        true
    }

    async fn stream_completion(&self, req: CompletionRequest) -> anyhow::Result<TokenStream> {
        let system: Vec<&str> = req.messages.iter().filter(|m| m.role == "system").map(|m| m.content.as_str()).collect();
        let contents: Vec<Value> = req
            .messages
            .iter()
            .filter(|m| m.role != "system")
            .map(|m| {
                let mut parts = vec![json!({"text": m.content})];
                parts.extend(m.attachments.iter().map(|a| json!({"inlineData": {"mimeType": a.mime_type, "data": a.base64_data}})));
                json!({"role": if m.role == "assistant" { "model" } else { "user" }, "parts": parts})
            })
            .collect();
        let mut gen = json!({"temperature": req.temperature, "maxOutputTokens": req.max_tokens});
        if req.json_schema.is_some() {
            gen["responseMimeType"] = json!("application/json");
        }
        if req.model.contains("flash") {
            gen["thinkingConfig"] = json!({"thinkingBudget": 0}); // TTFT: no hidden reasoning on the live path
        }
        let mut body = json!({"contents": contents, "generationConfig": gen});
        if !system.is_empty() {
            body["systemInstruction"] = json!({"parts": [{"text": system.join("\n\n")}]});
        }
        if req.web_query.is_some() && req.json_schema.is_none() {
            body["tools"] = json!([{"google_search": {}}]); // grounding: model searches only when it needs to
        }
        let url = format!("{}/models/{}:streamGenerateContent?alt=sse", self.base, req.model);
        let send = |b: &Value| self.http.post(&url).header("x-goog-api-key", self.key.as_str()).json(b).send();
        let mut resp = send_bounded(send(&body)).await?;
        if resp.status() == 400 && body.get("tools").is_some() {
            if let Some(o) = body.as_object_mut() {
                o.remove("tools"); // model without search support: answer ungrounded
            }
            resp = send_bounded(send(&body)).await?;
        }
        if !resp.status().is_success() {
            return Err(read_error("gemini", resp).await);
        }
        let stream = resp.bytes_stream().eventsource().filter_map(|ev| async move {
            let ev = match ev {
                Ok(e) => e,
                Err(e) => return Some(Err(anyhow::anyhow!("SSE: {e}"))),
            };
            let v: Value = serde_json::from_str(&ev.data).ok()?;
            let text: String = v["candidates"][0]["content"]["parts"]
                .as_array()
                .map(|ps| ps.iter().filter(|p| p["thought"].as_bool() != Some(true)).filter_map(|p| p["text"].as_str()).collect())
                .unwrap_or_default();
            let u = &v["usageMetadata"];
            let finished = v["candidates"][0]["finishReason"].is_string();
            let sources = v["candidates"][0]["groundingMetadata"]["groundingChunks"]
                .as_array()
                .map(|cs| {
                    cs.iter()
                        .filter_map(|c| Some(web::WebSource { title: c["web"]["title"].as_str()?.into(), url: c["web"]["uri"].as_str()?.into() }))
                        .collect()
                })
                .unwrap_or_default();
            Some(Ok(StreamChunk {
                delta_text: text,
                input_tokens: u["promptTokenCount"].as_u64().map(|x| x as u32),
                cached_tokens: u["cachedContentTokenCount"].as_u64().map(|x| x as u32),
                output_tokens: u["candidatesTokenCount"].as_u64().map(|x| x as u32),
                is_final: finished,
                sources,
            }))
        });
        Ok(Box::pin(stream))
    }
}
