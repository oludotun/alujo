//! Fixed protocol routes. Neither a tool response nor the model can select
//! a host, credential, command line or an additional HTTP request.
use super::*;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Provider {
    #[default]
    Local,
    OpenAi,
    Anthropic,
    Google,
}
#[derive(Clone)]
pub struct Service {
    pub provider: Provider,
    pub model: String,
    pub port: u16,
    pub host: String,
}
impl Default for Service {
    fn default() -> Self {
        Self {
            provider: Provider::Local,
            model: String::new(),
            port: 11434,
            host: "api.openai.com".into(),
        }
    }
}
impl Service {
    pub fn origin(&self) -> Result<String> {
        Ok(match self.provider {
            Provider::Local if self.port > 0 => format!("http://127.0.0.1:{}", self.port),
            Provider::Local => return Err(fail("Enter a local port.")),
            Provider::OpenAi => {
                if self.host.len() > 253
                    || !self.host.contains('.')
                    || self.host.split('.').any(|v| {
                        v.is_empty()
                            || v.len() > 63
                            || v.starts_with('-')
                            || v.ends_with('-')
                            || !v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                    })
                {
                    return Err(fail("Use a DNS hostname without a path or credentials."));
                }
                format!("https://{}", self.host.to_ascii_lowercase())
            }
            Provider::Anthropic => "https://api.anthropic.com".into(),
            Provider::Google => "https://generativelanguage.googleapis.com".into(),
        })
    }
    pub fn url(&self) -> Result<String> {
        let model = &self.model;
        if model.is_empty()
            || model.len() > 160
            || model.contains("..")
            || !model.bytes().all(|c| {
                c.is_ascii_alphanumeric()
                    || b"-_.".contains(&c)
                    || (self.provider != Provider::Google && b"/:".contains(&c))
            })
        {
            return Err(fail("Enter a valid model ID."));
        }
        let path = match self.provider {
            Provider::Local | Provider::OpenAi => "/v1/chat/completions".into(),
            Provider::Anthropic => "/v1/messages".into(),
            Provider::Google => format!("/v1beta/models/{model}:generateContent"),
        };
        Ok(self.origin()? + &path)
    }
    pub(super) fn body(&self, input: &Value, max: u64) -> Value {
        let text = input.to_string();
        match self.provider {
            Provider::Anthropic => json!({"model":self.model,"system":SYSTEM,
                "messages":[{"role":"user","content":text}],"max_tokens":max}),
            Provider::Google => json!({"systemInstruction":{"parts":[{"text":SYSTEM}]},
                "contents":[{"role":"user","parts":[{"text":text}]}],
                "generationConfig":{"maxOutputTokens":max,"responseMimeType":"application/json"}}),
            _ => {
                let mut body = json!({"model":self.model,"messages":[{"role":"system","content":SYSTEM},
                    {"role":"user","content":text}],"stream":false});
                let key = if self.provider == Provider::OpenAi
                    && self.host.eq_ignore_ascii_case("api.openai.com")
                {
                    "max_completion_tokens"
                } else {
                    "max_tokens"
                };
                body[key] = json!(max);
                body
            }
        }
    }
    pub(super) fn headers(&self, key: &str) -> Result<Vec<String>> {
        if self.provider == Provider::Local {
            return Ok(vec![]);
        }
        validate_key(key)?;
        Ok(match self.provider {
            Provider::Anthropic => vec![
                "anthropic-version: 2023-06-01".into(),
                format!("x-api-key: {key}"),
            ],
            Provider::Google => vec![format!("x-goog-api-key: {key}")],
            _ => vec![format!("Authorization: Bearer {key}")],
        })
    }
    pub(super) fn parse(&self, data: &Value) -> Result<(String, Option<u64>)> {
        let u = &data["usage"];
        let (content, total) = match self.provider {
            Provider::Anthropic => {
                let usage = u["input_tokens"]
                    .as_u64()
                    .zip(u["output_tokens"].as_u64())
                    .map(|(a, b)| {
                        a.saturating_add(b)
                            .saturating_add(u["cache_creation_input_tokens"].as_u64().unwrap_or(0))
                            .saturating_add(u["cache_read_input_tokens"].as_u64().unwrap_or(0))
                    });
                (&data["content"][0]["text"], usage)
            }
            Provider::Google => (
                &data["candidates"][0]["content"]["parts"][0]["text"],
                data["usageMetadata"]["totalTokenCount"].as_u64(),
            ),
            _ => (
                &data["choices"][0]["message"]["content"],
                u["total_tokens"].as_u64(),
            ),
        };
        let text = content
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 65536)
            .ok_or_else(|| fail("Missing or oversized model reply."))?;
        Ok((text.into(), total.filter(|v| *v != 0)))
    }
}
pub(super) fn validate_key(key: &str) -> Result<()> {
    if key.is_empty()
        || key.len() > 2400
        || !key
            .bytes()
            .all(|c| c.is_ascii_graphic() && !matches!(c, b'"' | b'\\'))
    {
        return Err(fail("Check the provider credential."));
    }
    Ok(())
}

/// System curl receives the secret and body through a private pipe. No shell,
/// redirects, proxy environment, config files, retries or response logging.
pub(super) fn post(service: &Service, body: &str, control: &Control) -> Result<Value> {
    let url = service.url()?;
    let local = service.provider == Provider::Local;
    let key = if local {
        String::new()
    } else {
        credential(service, KeyAction::Read)?
    };
    let mut input = String::from("header = \"Content-Type: application/json\"\n");
    for h in service.headers(&key)? {
        input.push_str(&format!("header = {}\n", json!(h)));
    }
    input.push_str(&format!("data-binary = {}\n", json!(body)));
    let timeout = control.remaining()?.as_secs_f64().min(180.);
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let dir = std::env::var_os("SystemRoot")
            .ok_or_else(|| fail("Missing Windows system directory."))?;
        let mut c = Command::new(Path::new(&dir).join("System32").join("curl.exe"));
        c.creation_flags(0x08000000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = Command::new("/usr/bin/curl");
    let mut proc = cmd
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--globoff",
            "--noproxy",
            "*",
            "--proto",
            if local { "=http" } else { "=https" },
            "--max-filesize",
            "524288",
            "--max-time",
            &format!("{timeout:.3}"),
            "--config",
            "-",
            "--url",
            &url,
        ])
        .env_remove("ALUJO_AGENT_TOKEN")
        .env_remove("SSLKEYLOGFILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| fail("System curl unavailable."))?;
    let mut stdout = proc.stdout.take().unwrap();
    let read = thread::spawn(move || {
        let mut bytes = vec![];
        stdout
            .by_ref()
            .take(524289)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
    });
    let write = proc.stdin.take().unwrap().write_all(input.as_bytes());
    let result = (|| {
        write.map_err(|_| fail("Could not deliver the request."))?;
        loop {
            control.remaining()?;
            if let Some(exit) = proc.try_wait()? {
                return if exit.success() {
                    Ok(())
                } else {
                    Err(fail(
                        "Provider request failed. Check the endpoint, model, credential and timeout.",
                    ))
                };
            }
            thread::sleep(Duration::from_millis(20));
        }
    })();
    if result.is_err() {
        let _ = proc.kill();
        let _ = proc.wait();
    }
    let bytes = read
        .join()
        .map_err(|_| fail("Provider reader stopped."))??;
    result?;
    if bytes.len() > 524288 {
        return Err(fail("Provider reply too large."));
    }
    serde_json::from_slice(&bytes).map_err(|_| fail("Invalid provider response."))
}
