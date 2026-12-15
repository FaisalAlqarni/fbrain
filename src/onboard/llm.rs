//! `[llm]` config and the two provider clients (OpenAI-compatible and Anthropic).

use super::redact;
use crate::config;
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Deserialize)]
pub struct LlmConfig {
    pub provider: String,
    pub base_url: Option<String>,
    pub model: String,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub chunk_tokens: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    OpenAi,
    Anthropic,
}

pub struct Llm {
    pub base_url: String,
    pub model: String,
    pub local: bool,
    key: Option<String>,
    kind: Provider,
}

#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

#[derive(Debug, Clone)]
pub enum Msg {
    User(String),
    Assistant {
        text: Option<String>,
        calls: Vec<ToolCall>,
    },
    ToolResult {
        id: String,
        content: String,
    },
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub text: Option<String>,
    pub calls: Vec<ToolCall>,
}

fn parse_config() -> Result<Option<LlmConfig>> {
    let Some(table) = config::llm_table()? else {
        return Ok(None);
    };
    let cfg: LlmConfig = table.try_into().map_err(|e: toml::de::Error| {
        anyhow!(
            "invalid [llm] in the user config: {}",
            config::safe_message(e.message())
        )
    })?;
    Ok(Some(cfg))
}

/// `scheme://host[:port]` of `base_url`: no path, userinfo, query or fragment, which may hold a
/// key. `None` when it does not parse or has no host.
fn origin(base_url: &str) -> Option<String> {
    let u = url::Url::parse(base_url).ok()?;
    let host = u.host_str()?;
    Some(match u.port() {
        Some(p) => format!("{}://{host}:{p}", u.scheme()),
        None => format!("{}://{host}", u.scheme()),
    })
}

/// `base_url <origin>`, or just `base_url` when there is no origin to show.
fn shown(base_url: &str) -> String {
    origin(base_url).map_or("base_url".into(), |o| format!("base_url {o}"))
}

/// `base_url` as a parsed http or https URL without userinfo, query or fragment.
fn parse_base(base_url: &str) -> Result<url::Url> {
    let bad = || anyhow!("{} is not a valid http or https URL", shown(base_url));
    let u = url::Url::parse(base_url).map_err(|_| bad())?;
    let ok = matches!(u.scheme(), "http" | "https")
        && u.host().is_some()
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none();
    if ok {
        Ok(u)
    } else {
        Err(bad())
    }
}

/// The host is exactly `localhost`, `127.0.0.1` or `::1`.
fn is_loopback(u: &url::Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => d == "localhost",
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    }
}

/// Loopback, unless the test knob says to treat it as remote.
fn is_local(base_url: &str) -> bool {
    std::env::var("FBRAIN_TEST_TREAT_AS_REMOTE").as_deref() != Ok("1")
        && parse_base(base_url).is_ok_and(|u| is_loopback(&u))
}

fn default_url(kind: Provider) -> &'static str {
    match kind {
        Provider::OpenAi => "https://api.openai.com/v1",
        Provider::Anthropic => "https://api.anthropic.com",
    }
}

/// `[llm].chunk_tokens`, else 3000 for a local endpoint (small local models default to a 2k to 8k
/// context and Ollama drops the overflow silently), else nothing.
pub fn configured_chunk_tokens() -> Option<usize> {
    let cfg = parse_config().ok()??;
    let base = cfg.base_url.unwrap_or_else(|| match cfg.provider.as_str() {
        "anthropic" => default_url(Provider::Anthropic).into(),
        _ => default_url(Provider::OpenAi).into(),
    });
    cfg.chunk_tokens
        .filter(|n| *n > 0)
        .or_else(|| is_local(&base).then_some(3000))
}

impl Llm {
    /// `None` when the user config has no `[llm]` table.
    pub fn from_config() -> Result<Option<Llm>> {
        let Some(cfg) = parse_config()? else {
            return Ok(None);
        };
        let kind = match cfg.provider.as_str() {
            "openai" => Provider::OpenAi,
            "anthropic" => Provider::Anthropic,
            other => bail!("[llm] provider must be openai or anthropic, not {other}"),
        };
        let base_url = cfg
            .base_url
            .as_deref()
            .unwrap_or(default_url(kind))
            .trim_end_matches('/')
            .to_string();
        let parsed = parse_base(&base_url)?;
        // Plain http is only for a loopback host, whatever the test knob says.
        if parsed.scheme() == "http" && !is_loopback(&parsed) {
            bail!(
                "{} uses http; use https for a remote endpoint",
                shown(&base_url)
            );
        }
        let local = is_local(&base_url);
        let path = config::config_file()?;
        // The key is in the file whether or not `api_key_env` wins.
        if cfg.api_key.is_some() {
            warn_if_readable(&path);
        }
        let key = match (&cfg.api_key_env, &cfg.api_key) {
            (Some(var), _) => match std::env::var(var) {
                Ok(v) if !v.is_empty() => Some(v),
                _ => bail!("[llm] api_key_env names {var}, which is not set"),
            },
            (None, Some(k)) => Some(k.clone()),
            (None, None) => None,
        };
        if key.is_none() && !local {
            bail!(
                "no API key for {}: set api_key_env or api_key in [llm] in {}",
                origin(&base_url).unwrap_or_default(),
                path.display()
            );
        }
        Ok(Some(Llm {
            base_url,
            model: cfg.model,
            local,
            key,
            kind,
        }))
    }

    /// The model label in cache keys.
    pub fn label(&self) -> String {
        let p = match self.kind {
            Provider::OpenAi => "openai",
            Provider::Anthropic => "anthropic",
        };
        format!("{p}:{}", self.model)
    }

    /// One completion, no streaming. Sends `tools` only when there are some.
    pub fn complete(&self, system: &str, msgs: &[Msg], tools: &[ToolSpec]) -> Result<Reply> {
        self.complete_within(system, msgs, tools, Duration::from_secs(300))
    }

    /// `complete` that gives up after `timeout` for the whole request.
    pub fn complete_within(
        &self,
        system: &str,
        msgs: &[Msg],
        tools: &[ToolSpec],
        timeout: Duration,
    ) -> Result<Reply> {
        let (url, body) = match self.kind {
            Provider::OpenAi => (
                format!("{}/chat/completions", self.base_url),
                self.openai_body(system, msgs, tools),
            ),
            Provider::Anthropic => (
                format!("{}/v1/messages", self.base_url),
                self.anthropic_body(system, msgs, tools),
            ),
        };
        // No redirects: one could carry the key header to another host.
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(timeout)
            .build();
        let mut req = agent.post(&url).set("content-type", "application/json");
        match (self.kind, &self.key) {
            (Provider::OpenAi, Some(k)) => req = req.set("authorization", &format!("Bearer {k}")),
            (Provider::Anthropic, Some(k)) => req = req.set("x-api-key", k),
            _ => {}
        }
        if self.kind == Provider::Anthropic {
            req = req.set("anthropic-version", "2023-06-01");
        }
        let resp = match req.send_string(&body.to_string()) {
            Ok(r) if (300..400).contains(&r.status()) => {
                bail!(
                    "{} answered {}: redirects are not followed",
                    self.shown(),
                    r.status()
                )
            }
            Ok(r) => r,
            Err(ureq::Error::Status(code, _)) if (300..400).contains(&code) => {
                bail!(
                    "{} answered {code}: redirects are not followed",
                    self.shown()
                )
            }
            Err(ureq::Error::Status(code, r)) => {
                let text = r.into_string().unwrap_or_default();
                bail!("{} answered {code}: {}", self.shown(), self.scrub(&text));
            }
            Err(ureq::Error::Transport(t)) => bail!("cannot reach {}: {t}", self.shown()),
        };
        let v: Value = serde_json::from_reader(resp.into_reader())
            .with_context(|| format!("{} sent a reply that is not JSON", self.shown()))?;
        Ok(self.parse(&v))
    }

    /// The endpoint as errors show it: `scheme://host[:port]`.
    pub fn shown(&self) -> String {
        origin(&self.base_url).unwrap_or_default()
    }

    /// Error-body text safe to print: this run's own key first (`redact` could cut it short),
    /// then secret shapes, then 300 chars.
    fn scrub(&self, body: &str) -> String {
        let mut t = body.to_string();
        if let Some(k) = self.key.as_deref().filter(|k| !k.is_empty()) {
            t = t.replace(k, "[redacted]");
        }
        redact(&t).chars().take(300).collect()
    }

    fn openai_body(&self, system: &str, msgs: &[Msg], tools: &[ToolSpec]) -> Value {
        let mut m = vec![json!({"role": "system", "content": system})];
        for msg in msgs {
            m.push(match msg {
                Msg::User(t) => json!({"role": "user", "content": t}),
                Msg::Assistant { text, calls } => {
                    let mut v = json!({"role": "assistant", "content": text});
                    if !calls.is_empty() {
                        v["tool_calls"] = calls
                            .iter()
                            .map(|c| {
                                json!({"id": c.id, "type": "function",
                                "function": {"name": c.name, "arguments": c.args.to_string()}})
                            })
                            .collect();
                    }
                    v
                }
                Msg::ToolResult { id, content } => {
                    json!({"role": "tool", "tool_call_id": id, "content": content})
                }
            });
        }
        let mut body = json!({"model": self.model, "messages": m});
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|t| {
                    json!({"type": "function", "function":
                    {"name": t.name, "description": t.description, "parameters": t.schema}})
                })
                .collect();
        }
        body
    }

    fn anthropic_body(&self, system: &str, msgs: &[Msg], tools: &[ToolSpec]) -> Value {
        let mut m: Vec<Value> = Vec::new();
        // Results answering one assistant reply go in one user message.
        let mut open_results = false;
        for msg in msgs {
            match msg {
                Msg::User(t) => m.push(json!({"role": "user", "content": t})),
                Msg::Assistant { text, calls } => {
                    let mut c = Vec::new();
                    if let Some(t) = text {
                        c.push(json!({"type": "text", "text": t}));
                    }
                    for k in calls {
                        c.push(json!({"type": "tool_use", "id": k.id, "name": k.name, "input": k.args}));
                    }
                    m.push(json!({"role": "assistant", "content": c}));
                }
                Msg::ToolResult { id, content } => {
                    let block =
                        json!({"type": "tool_result", "tool_use_id": id, "content": content});
                    match m.last_mut().filter(|_| open_results) {
                        Some(last) => last["content"].as_array_mut().unwrap().push(block),
                        None => m.push(json!({"role": "user", "content": [block]})),
                    }
                }
            }
            open_results = matches!(msg, Msg::ToolResult { .. });
        }
        let mut body =
            json!({"model": self.model, "max_tokens": 4096, "system": system, "messages": m});
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.schema}))
                .collect();
        }
        body
    }

    fn parse(&self, v: &Value) -> Reply {
        match self.kind {
            Provider::OpenAi => {
                let m = &v["choices"][0]["message"];
                let calls = m["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| {
                        let raw = c["function"]["arguments"].as_str().unwrap_or("{}");
                        ToolCall {
                            id: c["id"].as_str().unwrap_or_default().to_string(),
                            name: c["function"]["name"].as_str().unwrap_or_default().into(),
                            // Unparseable arguments stay a string, so the tool refuses them by name.
                            args: serde_json::from_str(raw).unwrap_or(Value::String(raw.into())),
                        }
                    })
                    .collect();
                Reply {
                    text: m["content"].as_str().map(str::to_string),
                    calls,
                }
            }
            Provider::Anthropic => {
                let blocks = v["content"].as_array().into_iter().flatten();
                let text: String = blocks
                    .clone()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect();
                let calls = blocks
                    .filter(|b| b["type"] == "tool_use")
                    .map(|b| ToolCall {
                        id: b["id"].as_str().unwrap_or_default().to_string(),
                        name: b["name"].as_str().unwrap_or_default().to_string(),
                        args: b["input"].clone(),
                    })
                    .collect();
                Reply {
                    text: (!text.is_empty()).then_some(text),
                    calls,
                }
            }
        }
    }
}

#[cfg(unix)]
fn warn_if_readable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(m) = std::fs::metadata(path) {
        if m.permissions().mode() & 0o077 != 0 {
            let p = path.display();
            eprintln!(
                "warning: {p} holds an API key and other users can read it; run chmod 600 {p}"
            );
        }
    }
}

#[cfg(not(unix))]
fn warn_if_readable(_path: &std::path::Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_hosts_are_local() {
        for u in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:8080",
            "http://[::1]:8080/x",
            "http://[::1]/v1",
        ] {
            assert!(is_local(u), "{u}");
        }
        for u in [
            "https://api.openai.com/v1",
            "http://localhost.evil.com",
            "http://127.0.0.1.evil.com/",
            "http://evil.com/localhost",
            "http://localhost@evil.com",
            "http://evil.com?@localhost",
            "http://evil.com#@localhost",
            "http://evil.com\\@localhost",
        ] {
            assert!(!is_local(u), "{u}");
        }
    }
}
