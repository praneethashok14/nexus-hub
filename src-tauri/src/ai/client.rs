//! Sends chat requests and streams replies back to the UI.

use super::providers::{CallAssembler, ChatMessage, Decoded, HttpRequest, Provider, StreamDecoder, ToolCall, ToolDef};
use crate::settings::ProviderConfig;
use futures_util::StreamExt;
use serde::Serialize;
use std::time::Duration;
use tokio::sync::watch;

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    Start { conversation_id: String },
    Delta { text: String },
    Done { message_id: i64, stopped: bool },
    Error { message: String, message_id: i64 },
    /// The model called a tool (shown inline while it runs).
    ToolStart { id: String, name: String, label: String, args: serde_json::Value },
    ToolEnd { id: String, ok: bool, summary: String },
    /// A tool needs your OK first (Run command). Answer with `chat_tool_confirm`.
    ToolConfirm { id: String, title: String, detail: String },
    /// Something worth a small note in the chat (e.g. the model can't use tools).
    Notice { text: String },
}

fn client(timeout: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(timeout.max(10)))
        .user_agent(concat!("NEXUS/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())
}

fn build(c: &reqwest::Client, r: HttpRequest) -> reqwest::RequestBuilder {
    let mut b = if r.method == "GET" { c.get(&r.url) } else { c.post(&r.url) };
    for (k, v) in r.headers {
        b = b.header(k, v);
    }
    if let Some(body) = r.body {
        b = b.body(body.to_string());
    }
    b
}

fn friendly(e: reqwest::Error, p: Provider) -> String {
    if e.is_connect() {
        if matches!(p, Provider::OllamaLocal) {
            return "Couldn't connect to Ollama. Is it running? Try `systemctl start ollama` or `ollama serve`.".into();
        }
        return format!("Couldn't connect to {}: {e}", p.name());
    }
    if e.is_timeout() {
        return format!("{} took too long to answer.", p.name());
    }
    e.to_string()
}

async fn http_error(resp: reqwest::Response, p: Provider) -> String {
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    let detail = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| super::providers::error_message(&v))
        .unwrap_or_else(|| body.chars().take(300).collect());
    let hint = match status.as_u16() {
        401 | 403 => " Check the API key.",
        404 => " Check the endpoint and model name.",
        429 => " Rate limit or quota reached.",
        _ => "",
    };
    let sep = if hint.is_empty() || detail.trim_end().ends_with('.') { "" } else { "." };
    format!("{} returned {status}: {}{sep}{hint}", p.name(), detail.trim_end())
}

pub async fn list_models(p: Provider, cfg: &ProviderConfig, key: Option<String>) -> Result<Vec<String>, String> {
    let c = client(30)?;
    let req = p.models_request(cfg, key.as_deref())?;
    let resp = build(&c, req).send().await.map_err(|e| friendly(e, p))?;
    if !resp.status().is_success() {
        return Err(http_error(resp, p).await);
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(p.parse_models(&v))
}

pub enum StreamEnd {
    Finished,
    Stopped,
}

/// Streams a reply. `on_text` gets each piece; returns how it ended (and any tool
/// calls the model made) or an error.
#[allow(clippy::too_many_arguments)]
pub async fn stream_chat(
    p: Provider,
    cfg: &ProviderConfig,
    key: Option<String>,
    model: &str,
    system: &str,
    messages: &[ChatMessage],
    max_tokens: u32,
    tools: &[ToolDef],
    mut stop: watch::Receiver<bool>,
    mut on_text: impl FnMut(&str),
) -> Result<(StreamEnd, Vec<ToolCall>), String> {
    let c = client(cfg.timeout_secs)?;
    let req = p.chat_request(cfg, key.as_deref(), model, system, messages, max_tokens, tools)?;
    let send = build(&c, req).send();
    let resp = tokio::select! {
        r = send => r.map_err(|e| friendly(e, p))?,
        _ = stop.changed() => return Ok((StreamEnd::Stopped, vec![])),
    };
    if !resp.status().is_success() {
        return Err(http_error(resp, p).await);
    }
    let mut decoder = StreamDecoder::new(p.stream_kind());
    let mut body = resp.bytes_stream();
    let mut calls = CallAssembler::default();
    loop {
        let chunk = tokio::select! {
            c = body.next() => c,
            _ = stop.changed() => return Ok((StreamEnd::Stopped, vec![])),
        };
        let (events, ended) = match chunk {
            Some(Ok(bytes)) => (decoder.feed(&bytes), false),
            Some(Err(e)) => return Err(friendly(e, p)),
            None => (decoder.finish(), true),
        };
        for ev in events {
            match ev {
                Decoded::Done => return Ok((StreamEnd::Finished, calls.finish())),
                Decoded::Json(v) => {
                    let parsed = p.parse(&v);
                    if let Some(e) = parsed.error {
                        return Err(e);
                    }
                    if !parsed.text.is_empty() {
                        on_text(&parsed.text);
                    }
                    for c in parsed.calls {
                        calls.add(c);
                    }
                    if parsed.done {
                        return Ok((StreamEnd::Finished, calls.finish()));
                    }
                }
            }
        }
        if ended {
            return Ok((StreamEnd::Finished, calls.finish()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A one-shot HTTP server that answers with `body` in small chunks.
    async fn serve(status: &str, content_type: &str, body: String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let status = status.to_string();
        let ct = content_type.to_string();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let _ = s.read(&mut buf).await;
            let head = format!("HTTP/1.1 {status}\r\ncontent-type: {ct}\r\nconnection: close\r\n\r\n");
            s.write_all(head.as_bytes()).await.unwrap();
            for chunk in body.as_bytes().chunks(7) {
                s.write_all(chunk).await.unwrap();
                s.flush().await.unwrap();
            }
        });
        format!("http://{addr}")
    }

    async fn run(p: Provider, endpoint: String) -> Result<String, String> {
        let mut cfg = p.default_config();
        cfg.endpoint = endpoint;
        let (_tx, rx) = watch::channel(false);
        let mut out = String::new();
        let msgs = [ChatMessage::text("user", "hi")];
        stream_chat(p, &cfg, Some("k".into()), "m", "", &msgs, 100, &[], rx, |t| out.push_str(t)).await?;
        Ok(out)
    }

    async fn run_tools(p: Provider, endpoint: String) -> Vec<ToolCall> {
        let mut cfg = p.default_config();
        cfg.endpoint = endpoint;
        let (_tx, rx) = watch::channel(false);
        let msgs = [ChatMessage::text("user", "weather?")];
        let tools = crate::ai::tools::defs(&["web_search".to_string()]);
        stream_chat(p, &cfg, Some("k".into()), "m", "", &msgs, 100, &tools, rx, |_| {}).await.unwrap().1
    }

    #[tokio::test]
    async fn tool_calls_openai_fragments() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"web_search\",\"arguments\":\"\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"query\\\": \\\"Gh\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"ent\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let url = serve("200 OK", "text/event-stream", body.into()).await;
        let calls = run_tools(Provider::OpenAI, url).await;
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].name, "web_search");
        assert_eq!(calls[0].args["query"], "Ghent");
    }

    #[tokio::test]
    async fn tool_calls_anthropic_blocks() {
        let body = concat!(
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Let me check.\"}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"web_search\",\"input\":{}}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"query\\\":\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\" \\\"Ghent\\\"}\"}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );
        let url = serve("200 OK", "text/event-stream", body.into()).await;
        let calls = run_tools(Provider::Anthropic, url).await;
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].id.as_str(), calls[0].name.as_str()), ("toolu_1", "web_search"));
        assert_eq!(calls[0].args["query"], "Ghent");
    }

    #[tokio::test]
    async fn tool_calls_ollama_and_gemini() {
        let body = "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[{\"function\":{\"name\":\"web_search\",\"arguments\":{\"query\":\"Ghent\"}}}]},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true}\n";
        let url = serve("200 OK", "application/x-ndjson", body.into()).await;
        let calls = run_tools(Provider::OllamaLocal, url).await;
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].args["query"], "Ghent");
        assert!(!calls[0].id.is_empty());

        let body = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"web_search\",\"args\":{\"query\":\"Ghent\"}},\"thoughtSignature\":\"abc\"}]}}]}\n\n";
        let url = serve("200 OK", "text/event-stream", body.into()).await;
        let calls = run_tools(Provider::Gemini, url).await;
        assert_eq!(calls[0].name, "web_search");
        // The original part (with its thought signature) goes back to Gemini unchanged.
        assert_eq!(calls[0].raw.as_ref().unwrap()["thoughtSignature"], "abc");
    }

    #[tokio::test]
    async fn streams_anthropic_sse() {
        let body = "event: message_start\ndata: {\"type\":\"message_start\"}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"lo\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let url = serve("200 OK", "text/event-stream", body.into()).await;
        assert_eq!(run(Provider::Anthropic, url).await.unwrap(), "Hello");
    }

    #[tokio::test]
    async fn streams_openai_sse() {
        let body = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"A\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"B\"}}]}\n\ndata: [DONE]\n\n";
        let url = serve("200 OK", "text/event-stream", body.into()).await;
        assert_eq!(run(Provider::OpenAI, url).await.unwrap(), "AB");
    }

    #[tokio::test]
    async fn streams_gemini_sse_without_done_marker() {
        let body = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"x\"}]}}]}\r\n\r\ndata: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"y\"}]}}]}\r\n\r\n";
        let url = serve("200 OK", "text/event-stream", body.into()).await;
        assert_eq!(run(Provider::Gemini, url).await.unwrap(), "xy");
    }

    #[tokio::test]
    async fn reports_http_errors() {
        let url = serve("401 Unauthorized", "application/json", "{\"error\":{\"message\":\"Incorrect API key provided\"}}".into()).await;
        let e = run(Provider::DeepSeek, url).await.unwrap_err();
        assert!(e.contains("401") && e.contains("Incorrect API key") && e.contains("Check the API key"), "{e}");
    }

    #[tokio::test]
    async fn reports_connection_refused_for_ollama() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let e = run(Provider::OllamaLocal, format!("http://127.0.0.1:{port}")).await.unwrap_err();
        assert!(e.contains("Is it running"), "{e}");
    }
}
