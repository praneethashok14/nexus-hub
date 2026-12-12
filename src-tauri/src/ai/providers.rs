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

#[derive(Clone, Debug, Default)]
pub struct ChatMessage {
    /// "user" | "assistant" | "tool"
    pub role: String,
    pub content: String,
    /// An assistant turn that asked for tools.
    pub tool_calls: Vec<ToolCall>,
    /// A "tool" turn: the answers to the calls in the assistant turn before it.
    pub tool_results: Vec<ToolResult>,
}

impl ChatMessage {
    pub fn text(role: &str, content: &str) -> Self {
        Self { role: role.into(), content: content.into(), ..Default::default() }
    }
}

/// A function call the model asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
    /// Provider-specific original (Gemini's part carries a thoughtSignature that must go back unchanged).
    pub raw: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub call_id: String,
    pub name: String,
    pub content: String,
}

/// A tool the model may call (JSON Schema parameters).
#[derive(Clone, Debug)]
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

/// A piece of a tool call from one stream event. `index` ties fragments together
/// (OpenAI, Anthropic); None means a complete call (Ollama, Gemini).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallPart {
    pub index: Option<u64>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub args_fragment: Option<String>,
    pub args: Option<Value>,
    pub raw: Option<Value>,
}

/// Everything one stream event can carry.
#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub text: String,
    pub done: bool,
    pub error: Option<String>,
    pub calls: Vec<CallPart>,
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
        tools: &[ToolDef],
    ) -> Result<HttpRequest, String> {
        if model.trim().is_empty() {
            return Err(format!("Pick a model for {} first.", self.name()));
        }
        let base = self.base(cfg)?;
        let headers = self.auth_headers(key)?;
        let system = system.trim();
        let fn_tools: Vec<Value> = tools
            .iter()
            .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
            .collect();
        let (url, body) = match self {
            Provider::OllamaLocal | Provider::OllamaExternal => {
                let mut msgs = vec![];
                if !system.is_empty() {
                    msgs.push(json!({"role": "system", "content": system}));
                }
                for m in messages {
                    if m.role == "tool" {
                        for r in &m.tool_results {
                            msgs.push(json!({"role": "tool", "content": r.content, "tool_name": r.name}));
                        }
                    } else if !m.tool_calls.is_empty() {
                        let calls: Vec<Value> = m.tool_calls.iter().map(|c| json!({"function": {"name": c.name, "arguments": c.args}})).collect();
                        msgs.push(json!({"role": "assistant", "content": m.content, "tool_calls": calls}));
                    } else {
                        msgs.push(json!({"role": m.role, "content": m.content}));
                    }
                }
                let mut body = json!({"model": model, "messages": msgs, "stream": true});
                if !fn_tools.is_empty() {
                    body["tools"] = json!(fn_tools);
                }
                if let Some(t) = cfg.temperature {
                    body["options"] = json!({"temperature": t});
                }
                (format!("{base}/api/chat"), body)
            }
            Provider::Anthropic => {
                let mut msgs: Vec<Value> = vec![];
                for m in messages {
                    if m.role == "tool" {
                        let blocks: Vec<Value> = m
                            .tool_results
                            .iter()
                            .map(|r| json!({"type": "tool_result", "tool_use_id": r.call_id, "content": r.content}))
                            .collect();
                        msgs.push(json!({"role": "user", "content": blocks}));
                    } else if !m.tool_calls.is_empty() {
                        let mut blocks = vec![];
                        if !m.content.trim().is_empty() {
                            blocks.push(json!({"type": "text", "text": m.content}));
                        }
                        for c in &m.tool_calls {
                            let input = if c.args.is_object() { c.args.clone() } else { json!({}) };
                            blocks.push(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": input}));
                        }
                        msgs.push(json!({"role": "assistant", "content": blocks}));
                    } else {
                        msgs.push(json!({"role": m.role, "content": m.content}));
                    }
                }
                let mut body = json!({"model": model, "max_tokens": max_tokens, "messages": msgs, "stream": true});
                if !system.is_empty() {
                    body["system"] = json!(system);
                }
                if !tools.is_empty() {
                    body["tools"] = json!(tools
                        .iter()
                        .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.parameters}))
                        .collect::<Vec<_>>());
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
                for m in messages {
                    if m.role == "tool" {
                        for r in &m.tool_results {
                            msgs.push(json!({"role": "tool", "tool_call_id": r.call_id, "content": r.content}));
                        }
                    } else if !m.tool_calls.is_empty() {
                        let calls: Vec<Value> = m
                            .tool_calls
                            .iter()
                            .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.args.to_string()}}))
                            .collect();
                        let content = if m.content.is_empty() { Value::Null } else { json!(m.content) };
                        msgs.push(json!({"role": "assistant", "content": content, "tool_calls": calls}));
                    } else {
                        msgs.push(json!({"role": m.role, "content": m.content}));
                    }
                }
                let mut body = json!({"model": model, "messages": msgs, "stream": true});
                if !fn_tools.is_empty() {
                    body["tools"] = json!(fn_tools);
                }
                if let Some(t) = cfg.temperature {
                    body["temperature"] = json!(t);
                }
                (format!("{base}/chat/completions"), body)
            }
            Provider::Gemini => {
                let mut contents: Vec<Value> = vec![];
                for m in messages {
                    if m.role == "tool" {
                        let parts: Vec<Value> = m
                            .tool_results
                            .iter()
                            .map(|r| json!({"functionResponse": {"name": r.name, "response": {"result": r.content}}}))
                            .collect();
                        contents.push(json!({"role": "user", "parts": parts}));
                    } else if !m.tool_calls.is_empty() {
                        let mut parts = vec![];
                        if !m.content.trim().is_empty() {
                            parts.push(json!({"text": m.content}));
                        }
                        for c in &m.tool_calls {
                            parts.push(c.raw.clone().unwrap_or_else(|| json!({"functionCall": {"name": c.name, "args": c.args}})));
                        }
                        contents.push(json!({"role": "model", "parts": parts}));
                    } else {
                        let role = if m.role == "assistant" { "model" } else { "user" };
                        contents.push(json!({"role": role, "parts": [{"text": m.content}]}));
                    }
                }
                let mut body = json!({"contents": contents});
                if !system.is_empty() {
                    body["systemInstruction"] = json!({"parts": [{"text": system}]});
                }
                if !tools.is_empty() {
                    body["tools"] = json!([{"functionDeclarations": tools
                        .iter()
                        .map(|t| json!({"name": t.name, "description": t.description, "parameters": t.parameters}))
                        .collect::<Vec<_>>()}]);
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
        let p = self.parse(v);
        (p.text, p.done, p.error)
    }

    /// Everything in one decoded stream event: text, end of stream, errors and tool calls.
    pub fn parse(self, v: &Value) -> Parsed {
        if let Some(err) = error_message(v) {
            return Parsed { done: true, error: Some(err), ..Default::default() };
        }
        let mut out = Parsed::default();
        match self {
            Provider::OllamaLocal | Provider::OllamaExternal => {
                out.text = v["message"]["content"].as_str().unwrap_or("").to_string();
                out.done = v["done"].as_bool().unwrap_or(false);
                if let Some(calls) = v["message"]["tool_calls"].as_array() {
                    for c in calls {
                        let f = &c["function"];
                        let args = match &f["arguments"] {
                            Value::String(s) => serde_json::from_str(s).unwrap_or(json!({})),
                            Value::Null => json!({}),
                            other => other.clone(),
                        };
                        out.calls.push(CallPart { name: f["name"].as_str().map(String::from), args: Some(args), id: c["id"].as_str().map(String::from), ..Default::default() });
                    }
                }
            }
            Provider::Anthropic => match v["type"].as_str().unwrap_or("") {
                "content_block_start" if v["content_block"]["type"] == "tool_use" => {
                    let b = &v["content_block"];
                    out.calls.push(CallPart {
                        index: v["index"].as_u64(),
                        id: b["id"].as_str().map(String::from),
                        name: b["name"].as_str().map(String::from),
                        ..Default::default()
                    });
                }
                "content_block_delta" => {
                    let d = &v["delta"];
                    if d["type"] == "input_json_delta" {
                        out.calls.push(CallPart { index: v["index"].as_u64(), args_fragment: d["partial_json"].as_str().map(String::from), ..Default::default() });
                    } else {
                        out.text = d["text"].as_str().unwrap_or("").to_string();
                    }
                }
                "message_stop" => out.done = true,
                _ => {}
            },
            Provider::OpenAI | Provider::DeepSeek => {
                let c = &v["choices"][0];
                out.text = c["delta"]["content"].as_str().unwrap_or("").to_string();
                if let Some(calls) = c["delta"]["tool_calls"].as_array() {
                    for (i, tc) in calls.iter().enumerate() {
                        out.calls.push(CallPart {
                            index: Some(tc["index"].as_u64().unwrap_or(i as u64)),
                            id: tc["id"].as_str().filter(|s| !s.is_empty()).map(String::from),
                            name: tc["function"]["name"].as_str().filter(|s| !s.is_empty()).map(String::from),
                            args_fragment: tc["function"]["arguments"].as_str().map(String::from),
                            ..Default::default()
                        });
                    }
                }
            }
            Provider::Gemini => {
                if let Some(parts) = v["candidates"][0]["content"]["parts"].as_array() {
                    for p in parts {
                        if let Some(fc) = p.get("functionCall") {
                            out.calls.push(CallPart {
                                id: fc["id"].as_str().map(String::from),
                                name: fc["name"].as_str().map(String::from),
                                args: Some(if fc["args"].is_object() { fc["args"].clone() } else { json!({}) }),
                                raw: Some(p.clone()),
                                ..Default::default()
                            });
                        } else if p["thought"] != true {
                            out.text.push_str(p["text"].as_str().unwrap_or(""));
                        }
                    }
                }
            }
        }
        out
    }
}

/// Tool-call pieces from a stream, assembled into whole calls.
#[derive(Default, Debug)]
pub struct CallAssembler {
    calls: Vec<(Option<u64>, String, String, String, Option<Value>, Option<Value>)>,
}

impl CallAssembler {
    pub fn add(&mut self, p: CallPart) {
        let pos = p.index.and_then(|i| self.calls.iter().position(|c| c.0 == Some(i)));
        let slot = match pos {
            Some(i) => &mut self.calls[i],
            None => {
                self.calls.push((p.index, String::new(), String::new(), String::new(), None, None));
                self.calls.last_mut().unwrap()
            }
        };
        if let Some(id) = p.id {
            slot.1 = id;
        }
        if let Some(n) = p.name {
            slot.2 = n;
        }
        if let Some(f) = p.args_fragment {
            slot.3.push_str(&f);
        }
        if p.args.is_some() {
            slot.4 = p.args;
        }
        if p.raw.is_some() {
            slot.5 = p.raw;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    pub fn finish(self) -> Vec<ToolCall> {
        self.calls
            .into_iter()
            .enumerate()
            .filter(|(_, c)| !c.2.is_empty())
            .map(|(i, (_, id, name, frag, args, raw))| ToolCall {
                id: if id.is_empty() { format!("call_{}_{i}", uuid::Uuid::new_v4().simple()) } else { id },
                name,
                args: args.unwrap_or_else(|| if frag.trim().is_empty() { json!({}) } else { serde_json::from_str(&frag).unwrap_or(json!({})) }),
                raw,
            })
            .collect()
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
            ChatMessage::text("user", "hi"),
            ChatMessage::text("assistant", "hello"),
            ChatMessage::text("user", "how?"),
        ]
    }

    #[test]
    fn needs_key_for_cloud_providers() {
        let cfg = Provider::OpenAI.default_config();
        let err = Provider::OpenAI.chat_request(&cfg, None, "gpt-x", "", &msgs(), 100, &[]).unwrap_err();
        assert!(err.contains("API key"));
        let cfg = Provider::OllamaLocal.default_config();
        assert!(Provider::OllamaLocal.chat_request(&cfg, None, "llama3", "", &msgs(), 100, &[]).is_ok());
    }

    #[test]
    fn external_ollama_needs_endpoint() {
        let cfg = Provider::OllamaExternal.default_config();
        let err = Provider::OllamaExternal.chat_request(&cfg, None, "m", "", &msgs(), 1, &[]).unwrap_err();
        assert!(err.contains("endpoint"));
    }

    #[test]
    fn anthropic_request_shape() {
        let cfg = Provider::Anthropic.default_config();
        let r = Provider::Anthropic.chat_request(&cfg, Some("k"), "claude-x", "be brief", &msgs(), 777, &[]).unwrap();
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
        let r = Provider::Gemini.chat_request(&cfg, Some("k"), "gemini-x", "sys", &msgs(), 1, &[]).unwrap();
        assert!(r.url.ends_with("/models/gemini-x:streamGenerateContent?alt=sse"));
        let b = r.body.unwrap();
        assert_eq!(b["contents"][1]["role"], "model");
        assert_eq!(b["systemInstruction"]["parts"][0]["text"], "sys");
    }

    #[test]
    fn openai_system_first() {
        let cfg = Provider::DeepSeek.default_config();
        let r = Provider::DeepSeek.chat_request(&cfg, Some("k"), "deepseek-chat", "sys", &msgs(), 1, &[]).unwrap();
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
