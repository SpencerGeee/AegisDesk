//! Native Anthropic Messages SSE with ephemeral prompt caching on `cache_control` system blocks.
use super::*;
use eventsource_stream::Eventsource;
use serde_json::{json, Value};

pub struct Anthropic {
    base: String,
    key: Zeroizing<String>,
    http: reqwest::Client,
}

impl Anthropic {
    pub fn new(base: &str, key: Zeroizing<String>) -> Self {
        Self { base: base.trim_end_matches('/').into(), key, http: http_client() }
    }
}

#[async_trait]
impl LLMProvider for Anthropic {
    fn provider_id(&self) -> &'static str {
        "anthropic"
    }
    fn supports_vision(&self, _model: &str) -> bool {
        true
    }
    fn supports_prompt_caching(&self, _model: &str) -> bool {
        true
    }

    async fn stream_completion(&self, req: CompletionRequest) -> anyhow::Result<TokenStream> {
        let system: Vec<Value> = req
            .messages
            .iter()
            .filter(|m| m.role == "system")
            .map(|m| {
                let mut b = json!({"type": "text", "text": m.content});
                if m.cache_control {
                    b["cache_control"] = json!({"type": "ephemeral"});
                }
                b
            })
            .collect();
        let messages: Vec<Value> = req
            .messages
            .iter()
            .filter(|m| m.role != "system")
            .map(|m| {
                let mut parts: Vec<Value> = m
                    .attachments
                    .iter()
                    .map(|a| json!({"type": "image", "source": {"type": "base64", "media_type": a.mime_type, "data": a.base64_data}}))
                    .collect();
                parts.push(json!({"type": "text", "text": m.content}));
                json!({"role": m.role, "content": parts})
            })
            .collect();
        let mut body = json!({
            "model": req.model, "max_tokens": req.max_tokens, "temperature": req.temperature,
            "stream": true, "messages": messages,
        });
        if !system.is_empty() {
            body["system"] = json!(system);
        }
        if req.web_query.is_some() && req.json_schema.is_none() {
            body["tools"] = json!([{"type": "web_search_20250305", "name": "web_search", "max_uses": 2}]);
        }
        let url = format!("{}/messages", self.base);
        let send = |b: &Value| {
            self.http.post(&url).header("x-api-key", self.key.as_str()).header("anthropic-version", "2023-06-01").json(b).send()
        };
        let mut resp = send_bounded(send(&body)).await?;
        if resp.status() == 400 && body.get("tools").is_some() {
            if let Some(o) = body.as_object_mut() {
                o.remove("tools"); // web search not enabled for this org/model
            }
            resp = send_bounded(send(&body)).await?;
        }
        if !resp.status().is_success() {
            return Err(read_error("anthropic", resp).await);
        }
        let stream = resp.bytes_stream().eventsource().filter_map(|ev| async move {
            let ev = match ev {
                Ok(e) => e,
                Err(e) => return Some(Err(anyhow::anyhow!("SSE: {e}"))),
            };
            let v: Value = serde_json::from_str(&ev.data).ok()?;
            match v["type"].as_str()? {
                "message_start" => {
                    let u = &v["message"]["usage"];
                    let cached = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
                    let input = u["input_tokens"].as_u64().unwrap_or(0) + cached + u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                    Some(Ok(StreamChunk { input_tokens: Some(input as u32), cached_tokens: Some(cached as u32), ..Default::default() }))
                }
                "content_block_start" if v["content_block"]["type"] == "web_search_tool_result" => {
                    let sources = v["content_block"]["content"]
                        .as_array()?
                        .iter()
                        .filter_map(|r| Some(web::WebSource { title: r["title"].as_str()?.into(), url: r["url"].as_str()?.into() }))
                        .collect();
                    Some(Ok(StreamChunk { sources, ..Default::default() }))
                }
                "content_block_delta" => Some(Ok(StreamChunk { delta_text: v["delta"]["text"].as_str()?.to_string(), ..Default::default() })),
                "message_delta" => Some(Ok(StreamChunk { output_tokens: v["usage"]["output_tokens"].as_u64().map(|x| x as u32), ..Default::default() })),
                "message_stop" => Some(Ok(StreamChunk { is_final: true, ..Default::default() })),
                "error" => Some(Err(anyhow::anyhow!("anthropic stream error: {}", v["error"]))),
                _ => None,
            }
        });
        Ok(Box::pin(stream))
    }
}
