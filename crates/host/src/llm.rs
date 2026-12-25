//! Talking to a language model: Claude through Anthropic's SDK, everything
//! else through the OpenAI-compatible chat completions API (DeepSeek, Ollama,
//! LM Studio, ...). Replies are streamed.

use std::collections::BTreeMap;

use anthropic::types::messages::{MessageCreateParams, MessageParam, StopReason};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::i18n::{t, tf};

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Claude,
    Openai,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub kind: Kind,
    pub model: String,
    /// Required for `openai`; optional for `claude` (e.g. a gateway).
    pub base_url: Option<String>,
    /// HTTP or SOCKS proxy URL for this provider.
    pub proxy: Option<String>,
}

/// The `[llm]` section of config.toml.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Llm {
    /// Name of the provider used when a cell does not pick one.
    pub default: String,
    pub providers: BTreeMap<String, Provider>,
}

impl Llm {
    pub fn validate(&self) -> Result<(), String> {
        if !self.providers.contains_key(&self.default) {
            return Err(format!(
                "llm.default \"{}\" is not one of llm.providers",
                self.default
            ));
        }
        for (name, provider) in &self.providers {
            if provider.kind == Kind::Openai && provider.base_url.is_none() {
                return Err(format!("llm.providers.{name} needs a base_url"));
            }
        }
        Ok(())
    }
}

fn section<'a>(parent: &'a mut Table, name: &str) -> Result<&'a mut Table, String> {
    parent
        .entry(name)
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_mut()
        .ok_or_else(|| tf("settings.notSection", &[("name", &name)]))
}

/// Add or change a provider in the config file. The first one becomes the
/// default.
pub fn put_provider(
    document: &mut DocumentMut,
    name: &str,
    provider: &Provider,
) -> Result<(), String> {
    let llm = section(document, "llm")?;
    if !llm.contains_key("default") {
        llm.insert("default", value(name));
    }
    let entry = section(section(llm, "providers")?, name)?;
    let kind = match provider.kind {
        Kind::Claude => "claude",
        Kind::Openai => "openai",
    };
    entry.insert("kind", value(kind));
    entry.insert("model", value(&provider.model));
    for (key, text) in [("base_url", &provider.base_url), ("proxy", &provider.proxy)] {
        match text {
            Some(text) => entry.insert(key, value(text)),
            None => entry.remove(key),
        };
    }
    Ok(())
}

pub fn set_default(document: &mut DocumentMut, name: &str) -> Result<(), String> {
    section(document, "llm")?.insert("default", value(name));
    Ok(())
}

/// Remove a provider. If it was the default, the first remaining one takes
/// over; without any left the whole section goes.
pub fn remove_provider(document: &mut DocumentMut, name: &str) -> Result<(), String> {
    let llm = section(document, "llm")?;
    let providers = section(llm, "providers")?;
    providers.remove(name);
    let next = providers.iter().next().map(|(name, _)| name.to_string());
    match next {
        None => {
            document.remove("llm");
        }
        Some(next) if llm.get("default").and_then(Item::as_str) == Some(name) => {
            llm.insert("default", value(next));
        }
        Some(_) => {}
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Request {
    pub system: Option<String>,
    pub prompt: String,
}

#[derive(Serialize, Clone, Copy, Default, PartialEq, Debug)]
pub struct Usage {
    pub input_tokens: i64,
    pub output_tokens: i64,
}

type OnText<'a> = &'a mut (dyn FnMut(&str) + Send);

/// Send a request and call `on_text` with each piece of the reply as it
/// arrives. `key` is the provider's stored API key, if it has one.
pub async fn stream(
    provider: &Provider,
    key: Option<String>,
    request: Request,
    on_text: OnText<'_>,
) -> Result<Usage, String> {
    match provider.kind {
        Kind::Claude => {
            claude(
                claude_client(provider, key)?,
                &provider.model,
                request,
                on_text,
            )
            .await
        }
        Kind::Openai => openai(provider, key, request, on_text).await,
    }
}

fn claude_client(provider: &Provider, key: Option<String>) -> Result<anthropic::Client, String> {
    // Without a stored key the SDK looks for credentials in the environment
    // (ANTHROPIC_API_KEY, an `ant auth login` profile, ...).
    let mut builder = match key {
        Some(key) => anthropic::Client::builder().api_key(key),
        None => anthropic::ClientBuilder::from_env(),
    };
    if let Some(base_url) = &provider.base_url {
        builder = builder.base_url(base_url);
    }
    if let Some(proxy) = &provider.proxy {
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|error| error.to_string())
}

async fn claude(
    client: anthropic::Client,
    model: &str,
    request: Request,
    on_text: OnText<'_>,
) -> Result<Usage, String> {
    let mut params = MessageCreateParams::new(model, [MessageParam::user(request.prompt)], 64000);
    if let Some(system) = request.system {
        params = params.system(system);
    }
    let failed = |error: &dyn std::fmt::Display| error.to_string();
    let mut stream = client
        .messages()
        .create_stream(params)
        .accumulate()
        .await
        .map_err(|e| failed(&e))?;
    while let Some(event) = stream.try_next().await.map_err(|e| failed(&e))? {
        if let Some(text) = event.text_delta() {
            on_text(text);
        }
    }
    let message = stream.final_message().await.map_err(|e| failed(&e))?;
    match message.stop_reason {
        Some(StopReason::Refusal) => Err(t("ai.refused")),
        Some(StopReason::MaxTokens) => Err(t("ai.truncated")),
        _ => Ok(Usage {
            input_tokens: message.usage.input_tokens,
            output_tokens: message.usage.output_tokens,
        }),
    }
}

async fn openai(
    provider: &Provider,
    key: Option<String>,
    request: Request,
    on_text: OnText<'_>,
) -> Result<Usage, String> {
    let failed = |error: reqwest::Error| error.to_string();
    let mut builder = reqwest::Client::builder();
    if let Some(proxy) = &provider.proxy {
        builder = builder.proxy(reqwest::Proxy::all(proxy).map_err(failed)?);
    }
    let client = builder.build().map_err(failed)?;

    let mut messages = Vec::new();
    if let Some(system) = &request.system {
        messages.push(serde_json::json!({ "role": "system", "content": system }));
    }
    messages.push(serde_json::json!({ "role": "user", "content": request.prompt }));
    let base_url = provider
        .base_url
        .as_deref()
        .unwrap_or_default()
        .trim_end_matches('/');
    let mut call = client
        .post(format!("{base_url}/chat/completions"))
        .json(&serde_json::json!({
            "model": provider.model,
            "messages": messages,
            "stream": true,
            "stream_options": { "include_usage": true },
        }));
    if let Some(key) = key {
        call = call.bearer_auth(key);
    }
    let response = call.send().await.map_err(failed)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(format!("{status}: {body}"));
    }

    // Server-sent events: lines of `data: <json>`, ended by `data: [DONE]`.
    // Bytes are buffered so a character split across chunks stays whole.
    let mut usage = Usage::default();
    let mut buffer: Vec<u8> = Vec::new();
    let mut body = response.bytes_stream();
    while let Some(chunk) = body.next().await {
        buffer.extend_from_slice(&chunk.map_err(failed)?);
        while let Some(end) = buffer.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data == "[DONE]" {
                return Ok(usage);
            }
            let Ok(event) = serde_json::from_str::<serde_json::Value>(data) else {
                continue;
            };
            if let Some(text) = event["choices"][0]["delta"]["content"].as_str() {
                on_text(text);
            }
            if let Some(tokens) = event["usage"]["prompt_tokens"].as_i64() {
                usage.input_tokens = tokens;
                usage.output_tokens = event["usage"]["completion_tokens"].as_i64().unwrap_or(0);
            }
        }
    }
    Ok(usage)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// A one-request HTTP server that answers with the given SSE body and
    /// hands back the request it received.
    fn serve(status: &str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let status = status.to_string();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            // Read until the JSON body (which ends with `}`) has arrived.
            loop {
                let read = socket.read(&mut chunk).unwrap();
                request.extend_from_slice(&chunk[..read]);
                let text = String::from_utf8_lossy(&request);
                if read == 0 || (text.contains("\r\n\r\n") && text.trim_end().ends_with('}')) {
                    break;
                }
            }
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            // Split mid-way to prove chunk boundaries do not matter.
            let (first, second) = body.as_bytes().split_at(body.len() / 2);
            socket.write_all(head.as_bytes()).unwrap();
            socket.write_all(first).unwrap();
            socket.flush().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(30));
            socket.write_all(second).unwrap();
            String::from_utf8_lossy(&request).into_owned()
        });
        (url, server)
    }

    fn provider(base_url: String) -> Provider {
        Provider {
            kind: Kind::Openai,
            model: "test-model".into(),
            base_url: Some(base_url),
            proxy: None,
        }
    }

    #[test]
    fn openai_stream_yields_text_and_usage() {
        let (url, server) = serve(
            "200 OK",
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"，世界\"}}]}\n\n\
             data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":5}}\n\n\
             data: [DONE]\n\n",
        );
        let mut reply = String::new();
        let request = Request {
            system: Some("be brief".into()),
            prompt: "say hi".into(),
        };
        let usage = tauri::async_runtime::block_on(stream(
            &provider(url),
            Some("secret-key".into()),
            request,
            &mut |text| reply.push_str(text),
        ))
        .unwrap();
        assert_eq!(reply, "你好，世界");
        assert_eq!(
            usage,
            Usage {
                input_tokens: 12,
                output_tokens: 5
            }
        );

        let sent = server.join().unwrap();
        assert!(sent.starts_with("POST /v1/chat/completions "));
        assert!(
            sent.to_lowercase()
                .contains("authorization: bearer secret-key")
        );
        assert!(sent.contains("\"model\":\"test-model\"") && sent.contains("\"stream\":true"));
        assert!(sent.contains("be brief") && sent.contains("say hi"));
    }

    #[test]
    fn openai_error_status_is_reported_with_its_body() {
        let (url, _server) = serve("401 Unauthorized", "{\"error\":\"bad key\"}");
        let request = Request {
            system: None,
            prompt: "hi".into(),
        };
        let error =
            tauri::async_runtime::block_on(stream(&provider(url), None, request, &mut |_| {}))
                .unwrap_err();
        assert!(
            error.contains("401") && error.contains("bad key"),
            "{error}"
        );
    }

    #[test]
    fn config_must_name_an_existing_default_and_a_base_url() {
        let parse = |text: &str| toml::from_str::<Llm>(text).unwrap().validate();
        assert!(
            parse("default = \"a\"\n[providers.a]\nkind = \"claude\"\nmodel = \"m\"\n").is_ok()
        );
        assert!(
            parse("default = \"b\"\n[providers.a]\nkind = \"claude\"\nmodel = \"m\"\n").is_err()
        );
        assert!(
            parse("default = \"a\"\n[providers.a]\nkind = \"openai\"\nmodel = \"m\"\n").is_err()
        );
    }

    #[test]
    fn editing_providers_keeps_comments_and_a_valid_default() {
        let provider = |kind, model: &str, base_url: Option<&str>| Provider {
            kind,
            model: model.into(),
            base_url: base_url.map(Into::into),
            proxy: None,
        };
        let read = |document: &DocumentMut| {
            #[derive(Deserialize)]
            struct File {
                llm: Option<Llm>,
            }
            let llm = toml::from_str::<File>(&document.to_string()).unwrap().llm;
            llm.inspect(|llm| llm.validate().unwrap())
        };
        let mut document: DocumentMut = "# my notes\ncolumns = 4 # wide\n".parse().unwrap();

        put_provider(&mut document, "claude", &provider(Kind::Claude, "a", None)).unwrap();
        put_provider(
            &mut document,
            "my 模型",
            &provider(Kind::Openai, "b", Some("http://x/v1")),
        )
        .unwrap();
        let llm = read(&document).unwrap();
        assert_eq!((llm.default.as_str(), llm.providers.len()), ("claude", 2));

        put_provider(&mut document, "my 模型", &provider(Kind::Claude, "c", None)).unwrap();
        set_default(&mut document, "my 模型").unwrap();
        let llm = read(&document).unwrap();
        assert_eq!(llm.providers["my 模型"].model, "c");
        assert_eq!(llm.providers["my 模型"].base_url, None);

        remove_provider(&mut document, "my 模型").unwrap();
        assert_eq!(read(&document).unwrap().default, "claude");
        remove_provider(&mut document, "claude").unwrap();
        assert!(read(&document).is_none());
        assert_eq!(document.to_string(), "# my notes\ncolumns = 4 # wide\n");
    }
}
