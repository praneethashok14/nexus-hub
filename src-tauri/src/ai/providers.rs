//! The six AI providers. Each one knows how to build its chat request, list its
//! models and turn its streamed reply into text pieces. Everything here is pure
//! (no I/O) so it can be unit tested.

use crate::settings::ProviderConfig;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    OllamaLocal,
    OllamaExternal,
    Anthropic,
    OpenAI,
    Gemini,
    DeepSeek,
}

pub const ALL: &[Provider] = &[
    Provider::OllamaLocal,
    Provider::OllamaExternal,
    Provider::Anthropic,
    Provider::OpenAI,
    Provider::Gemini,
    Provider::DeepSeek,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Ndjson,
    Sse,
}

#[derive(Serialize, Clone, Debug)]
pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub needs_key: bool,
    pub key_optional: bool,
    pub default_endpoint: &'static str,
    pub key_url: &'static str,
}

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub role: String, // "user" | "assistant"
    pub content: String,
}

/// A ready-to-send HTTP request, independent of the HTTP library.
#[derive(Debug)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Value>,
}

impl Provider {
    pub fn from_id(id: &str) -> Option<Provider> {
        ALL.iter().copied().find(|p| p.id() == id)
    }

    pub fn id(self) -> &'static str {
        match self {
            Provider::OllamaLocal => "ollama_local",
            Provider::OllamaExternal => "ollama_external",
            Provider::Anthropic => "anthropic",
            Provider::OpenAI => "openai",
            Provider::Gemini => "gemini",
            Provider::DeepSeek => "deepseek",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Provider::OllamaLocal => "Ollama (local)",
            Provider::OllamaExternal => "Ollama (external)",
            Provider::Anthropic => "Anthropic Claude",
            Provider::OpenAI => "OpenAI",
            Provider::Gemini => "Google Gemini",
            Provider::DeepSeek => "DeepSeek",
        }
    }

    pub fn default_endpoint(self) -> &'static str {
        match self {
            Provider::OllamaLocal => "http://localhost:11434",
            Provider::OllamaExternal => "",
            Provider::Anthropic => "https://api.anthropic.com",
            Provider::OpenAI => "https://api.openai.com/v1",
            Provider::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Provider::DeepSeek => "https://api.deepseek.com",
        }
    }

    pub fn needs_key(self) -> bool {
        !matches!(self, Provider::OllamaLocal | Provider::OllamaExternal)
    }

    pub fn key_url(self) -> &'static str {
        match self {
            Provider::Anthropic => "https://console.anthropic.com/settings/keys",
            Provider::OpenAI => "https://platform.openai.com/api-keys",
            Provider::Gemini => "https://aistudio.google.com/apikey",
            Provider::DeepSeek => "https://platform.deepseek.com/api_keys",
            _ => "",
        }
    }

    pub fn info(self) -> ProviderInfo {
        ProviderInfo {
            id: self.id(),
            name: self.name(),
            needs_key: self.needs_key(),
            key_optional: self == Provider::OllamaExternal,
            default_endpoint: self.default_endpoint(),
            key_url: self.key_url(),
        }
    }

    pub fn default_config(self) -> ProviderConfig {
        ProviderConfig {
            enabled: self == Provider::OllamaLocal,
            endpoint: self.default_endpoint().to_string(),
            model: String::new(),
            timeout_secs: if matches!(self, Provider::OllamaLocal | Provider::OllamaExternal) { 300 } else { 120 },
            temperature: None,
        }
    }

    pub fn stream_kind(self) -> StreamKind {
        match self {
            Provider::OllamaLocal | Provider::OllamaExternal => StreamKind::Ndjson,
            _ => StreamKind::Sse,
        }
    }

    fn base(self, cfg: &ProviderConfig) -> Result<String, String> {
        let base = if cfg.endpoint.trim().is_empty() { self.default_endpoint() } else { cfg.endpoint.trim() };
        if base.is_empty() {
            return Err(format!("Set an endpoint URL for {} in Settings → AI providers.", self.name()));
        }
        if !(base.starts_with("http://") || base.starts_with("https://")) {
            return Err(format!("The endpoint for {} must start with http:// or https://", self.name()));
        }
        Ok(base.trim_end_matches('/').to_string())
    }

    fn auth_headers(self, key: Option<&str>) -> Result<Vec<(String, String)>, String> {
        let key = key.map(str::trim).filter(|k| !k.is_empty());
        if self.needs_key() && key.is_none() {
            return Err(format!("Add your {} API key in Settings → AI providers.", self.name()));
        }
        let mut h = vec![("content-type".to_string(), "application/json".to_string())];
        if let Some(k) = key {
            match self {
                Provider::Anthropic => {
                    h.push(("x-api-key".into(), k.into()));
                    h.push(("anthropic-version".into(), "2023-06-01".into()));
                }
                Provider::Gemini => h.push(("x-goog-api-key".into(), k.into())),
                _ => h.push(("authorization".into(), format!("Bearer {k}"))),
            }
        } else if self == Provider::Anthropic {
            h.push(("anthropic-version".into(), "2023-06-01".into()));
        }
        Ok(h)
    }

    pub fn models_request(self, cfg: &ProviderConfig, key: Option<&str>) -> Result<HttpRequest, String> {
        let base = self.base(cfg)?;
        let url = match self {
            Provider::OllamaLocal | Provider::OllamaExternal => format!("{base}/api/tags"),
            Provider::Anthropic => format!("{base}/v1/models?limit=100"),
            Provider::OpenAI => format!("{base}/models"),
            Provider::Gemini => format!("{base}/models?pageSize=200"),
            Provider::DeepSeek => format!("{base}/models"),
        };
        Ok(HttpRequest { method: "GET", url, headers: self.auth_headers(key)?, body: None })
    }

    pub fn parse_models(self, v: &Value) -> Vec<String> {
        let mut out: Vec<String> = match self {
            Provider::OllamaLocal | Provider::OllamaExternal => v["models"]
                .as_array()
                .map(|a| a.iter().filter_map(|m| m["name"].as_str().map(String::from)).collect())
                .unwrap_or_default(),
            Provider::Gemini => v["models"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter(|m| {
                            m["supportedGenerationMethods"]
                                .as_array()
                                .map(|g| g.iter().any(|x| x == "generateContent"))
                                .unwrap_or(true)
                        })
                        .filter_map(|m| m["name"].as_str().map(|n| n.trim_start_matches("models/").to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            _ => v["data"]
                .as_array()
                .map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect())
                .unwrap_or_default(),
        };
        if self == Provider::OpenAI {
            // The OpenAI list also has embedding, audio, image and moderation models.
            out.retain(|m| {
                let chat = m.starts_with("gpt-") || m.starts_with("chatgpt") || m.starts_with('o');
                let other = ["embedding", "audio", "realtime", "transcribe", "tts", "image", "moderation", "search", "dall-e", "whisper"]
                    .iter()
                    .any(|x| m.contains(x));
                chat && !other
            });
        }
        out.sort();
        out.dedup();
        out
    }

    pub fn chat_request(
        self,
        cfg: &ProviderConfig,
        key: Option<&str>,
        model: &str,
        system: &str,
        messages: &[ChatMessage],
        max_tokens: u32,
    ) -> Result<HttpRequest, String> {
        if model.trim().is_empty() {
            return Err(format!("Pick a model for {} first.", self.name()));
        }
        let base = self.base(cfg)?;
        let headers = self.auth_headers(key)?;
        let system = system.trim();
        let (url, body) = match self {
            Provider::OllamaLocal | Provider::OllamaExternal => {
                let mut msgs = vec![];
                if !system.is_empty() {
                    msgs.push(json!({"role": "system", "content": system}));
                }
                msgs.extend(messages.iter().map(|m| json!({"role": m.role, "content": m.content})));
                let mut body = json!({"model": model, "messages": msgs, "stream": true});
                if let Some(t) = cfg.temperature {
                    body["options"] = json!({"temperature": t});
                }
                (format!("{base}/api/chat"), body)
            }
            Provider::Anthropic => {
                let msgs: Vec<Value> = messages.iter().map(|m| json!({"role": m.role, "content": m.content})).collect();
                let mut body = json!({"model": model, "max_tokens": max_tokens, "messages": msgs, "stream": true});
                if !system.is_empty() {
                    body["system"] = json!(system);
                }
                if let Some(t) = cfg.temperature {
                    body["temperature"] = json!(t);
                }
                (format!("{base}/v1/messages"), body)
            }
            Provider::OpenAI | Provider::DeepSeek => {
                let mut msgs = vec![];
                if !system.is_empty() {
                    msgs.push(json!({"role": "system", "content": system}));
                }
                msgs.extend(messages.iter().map(|m| json!({"role": m.role, "content": m.content})));
                let mut body = json!({"model": model, "messages": msgs, "stream": true});
                if let Some(t) = cfg.temperature {
                    body["temperature"] = json!(t);
                }
                (format!("{base}/chat/completions"), body)
            }
            Provider::Gemini => {
                let contents: Vec<Value> = messages
                    .iter()
                    .map(|m| {
                        let role = if m.role == "assistant" { "model" } else { "user" };
                        json!({"role": role, "parts": [{"text": m.content}]})
                    })
                    .collect();
                let mut body = json!({"contents": contents});
                if !system.is_empty() {
                    body["systemInstruction"] = json!({"parts": [{"text": system}]});
                }
                if let Some(t) = cfg.temperature {
                    body["generationConfig"] = json!({"temperature": t});
                }
                (format!("{base}/models/{model}:streamGenerateContent?alt=sse"), body)
            }
        };
        Ok(HttpRequest { method: "POST", url, headers, body: Some(body) })
    }

    /// Pull text out of one decoded stream event. Returns (text, done, error).
    pub fn parse_event(self, v: &Value) -> (String, bool, Option<String>) {
        if let Some(err) = error_message(v) {
            return (String::new(), true, Some(err));
        }
        match self {
            Provider::OllamaLocal | Provider::OllamaExternal => (
                v["message"]["content"].as_str().unwrap_or("").to_string(),
                v["done"].as_bool().unwrap_or(false),
                None,
            ),
            Provider::Anthropic => match v["type"].as_str().unwrap_or("") {
                "content_block_delta" => (v["delta"]["text"].as_str().unwrap_or("").to_string(), false, None),
                "message_stop" => (String::new(), true, None),
                _ => (String::new(), false, None),
            },
            Provider::OpenAI | Provider::DeepSeek => {
                let c = &v["choices"][0];
                let text = c["delta"]["content"].as_str().unwrap_or("").to_string();
                (text, false, None)
            }
            Provider::Gemini => {
                let text = v["candidates"][0]["content"]["parts"]
                    .as_array()
                    .map(|p| p.iter().filter_map(|x| x["text"].as_str()).collect::<String>())
                    .unwrap_or_default();
                (text, false, None)
            }
        }
    }
}

/// Every provider reports errors a bit differently.
pub fn error_message(v: &Value) -> Option<String> {
    match &v["error"] {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => Some(
            o.get("message")
                .and_then(|m| m.as_str())
                .map(String::from)
                .unwrap_or_else(|| Value::Object(o.clone()).to_string()),
        ),
        _ => {
            if v["type"] == "error" {
                Some(v["error"]["message"].as_str().unwrap_or("Unknown error").to_string())
            } else {
                None
            }
        }
    }
}

/// Splits a byte stream into complete JSON events, for both NDJSON and SSE.
pub struct StreamDecoder {
    kind: StreamKind,
    buf: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum Decoded {
    Json(Value),
    Done,
}

impl StreamDecoder {
    pub fn new(kind: StreamKind) -> Self {
        Self { kind, buf: Vec::new() }
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Decoded> {
        self.buf.extend_from_slice(chunk);
        let mut out = vec![];
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            if let Some(d) = self.line(&line) {
                out.push(d);
            }
        }
        out
    }

    pub fn finish(&mut self) -> Vec<Decoded> {
        let rest = std::mem::take(&mut self.buf);
        self.line(&rest).into_iter().collect()
    }

    fn line(&self, raw: &[u8]) -> Option<Decoded> {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let payload = match self.kind {
            StreamKind::Ndjson => line,
            StreamKind::Sse => line.strip_prefix("data:")?.trim(),
        };
        if payload == "[DONE]" {
            return Some(Decoded::Done);
        }
        serde_json::from_str(payload).ok().map(Decoded::Json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msgs() -> Vec<ChatMessage> {
        vec![
            ChatMessage { role: "user".into(), content: "hi".into() },
            ChatMessage { role: "assistant".into(), content: "hello".into() },
            ChatMessage { role: "user".into(), content: "how?".into() },
        ]
    }

    #[test]
    fn needs_key_for_cloud_providers() {
        let cfg = Provider::OpenAI.default_config();
        let err = Provider::OpenAI.chat_request(&cfg, None, "gpt-x", "", &msgs(), 100).unwrap_err();
        assert!(err.contains("API key"));
        let cfg = Provider::OllamaLocal.default_config();
        assert!(Provider::OllamaLocal.chat_request(&cfg, None, "llama3", "", &msgs(), 100).is_ok());
    }

    #[test]
    fn external_ollama_needs_endpoint() {
        let cfg = Provider::OllamaExternal.default_config();
        let err = Provider::OllamaExternal.chat_request(&cfg, None, "m", "", &msgs(), 1).unwrap_err();
        assert!(err.contains("endpoint"));
    }

    #[test]
    fn anthropic_request_shape() {
        let cfg = Provider::Anthropic.default_config();
        let r = Provider::Anthropic.chat_request(&cfg, Some("k"), "claude-x", "be brief", &msgs(), 777).unwrap();
        assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
        let b = r.body.unwrap();
        assert_eq!(b["system"], "be brief");
        assert_eq!(b["max_tokens"], 777);
        assert_eq!(b["messages"].as_array().unwrap().len(), 3);
        assert!(r.headers.iter().any(|(k, v)| k == "x-api-key" && v == "k"));
        assert!(r.headers.iter().any(|(k, _)| k == "anthropic-version"));
    }

    #[test]
    fn gemini_request_shape() {
        let cfg = Provider::Gemini.default_config();
        let r = Provider::Gemini.chat_request(&cfg, Some("k"), "gemini-x", "sys", &msgs(), 1).unwrap();
        assert!(r.url.ends_with("/models/gemini-x:streamGenerateContent?alt=sse"));
        let b = r.body.unwrap();
        assert_eq!(b["contents"][1]["role"], "model");
        assert_eq!(b["systemInstruction"]["parts"][0]["text"], "sys");
    }

    #[test]
    fn openai_system_first() {
        let cfg = Provider::DeepSeek.default_config();
        let r = Provider::DeepSeek.chat_request(&cfg, Some("k"), "deepseek-chat", "sys", &msgs(), 1).unwrap();
        assert_eq!(r.url, "https://api.deepseek.com/chat/completions");
        let b = r.body.unwrap();
        assert_eq!(b["messages"][0]["role"], "system");
        assert!(r.headers.iter().any(|(k, v)| k == "authorization" && v == "Bearer k"));
    }

    #[test]
    fn decodes_sse_split_across_chunks() {
        let mut d = StreamDecoder::new(StreamKind::Sse);
        let mut got = d.feed(b"event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"He");
        assert!(got.is_empty());
        got.extend(d.feed(b"llo\"}}\n\ndata: [DONE]\n"));
        assert_eq!(got.len(), 2);
        if let Decoded::Json(v) = &got[0] {
            assert_eq!(Provider::Anthropic.parse_event(v).0, "Hello");
        } else {
            panic!()
        }
        assert_eq!(got[1], Decoded::Done);
    }

    #[test]
    fn decodes_ollama_ndjson() {
        let mut d = StreamDecoder::new(StreamKind::Ndjson);
        let got = d.feed(b"{\"message\":{\"role\":\"assistant\",\"content\":\"a\"},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true}\n");
        let parsed: Vec<_> = got
            .iter()
            .map(|g| match g {
                Decoded::Json(v) => Provider::OllamaLocal.parse_event(v),
                _ => panic!(),
            })
            .collect();
        assert_eq!(parsed[0].0, "a");
        assert!(parsed[1].1);
    }

    #[test]
    fn parses_errors_and_models() {
        let v: Value = serde_json::from_str(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#).unwrap();
        assert_eq!(Provider::Anthropic.parse_event(&v).2.as_deref(), Some("Overloaded"));
        let v: Value = serde_json::from_str(r#"{"error":"model not found"}"#).unwrap();
        assert_eq!(Provider::OllamaLocal.parse_event(&v).2.as_deref(), Some("model not found"));
        let v: Value = serde_json::from_str(r#"{"data":[{"id":"gpt-5"},{"id":"text-embedding-3"},{"id":"o4-mini"}]}"#).unwrap();
        assert_eq!(Provider::OpenAI.parse_models(&v), vec!["gpt-5", "o4-mini"]);
        let v: Value = serde_json::from_str(r#"{"models":[{"name":"models/gemini-a","supportedGenerationMethods":["generateContent"]},{"name":"models/emb","supportedGenerationMethods":["embedContent"]}]}"#).unwrap();
        assert_eq!(Provider::Gemini.parse_models(&v), vec!["gemini-a"]);
        let v: Value = serde_json::from_str(r#"{"choices":[{"delta":{"content":"x"}}]}"#).unwrap();
        assert_eq!(Provider::OpenAI.parse_event(&v).0, "x");
        let v: Value = serde_json::from_str(r#"{"candidates":[{"content":{"parts":[{"text":"a"},{"text":"b"}]}}]}"#).unwrap();
        assert_eq!(Provider::Gemini.parse_event(&v).0, "ab");
    }
}
