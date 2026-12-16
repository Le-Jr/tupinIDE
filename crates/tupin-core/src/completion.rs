//! Ghost text por IA em qualquer servidor compatível com `/chat/completions`.

use crate::config::Completion;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::time::Duration;

const BEFORE: usize = 4000;
const AFTER: usize = 1500;

const SYSTEM: &str = "You are a code completion engine. Output only the raw text to insert at <CURSOR>. \
No markdown, no explanation. Keep it short, at most a few lines. Output nothing if no completion is useful.";

pub struct Request {
    pub file: String,
    pub language: String,
    pub before: String,
    pub after: String,
}

impl Request {
    /// Recorta a vizinhança do cursor.
    pub fn new(file: String, language: &str, text: &str, offset: usize) -> Self {
        let mut a = offset.saturating_sub(BEFORE);
        while !text.is_char_boundary(a) {
            a += 1;
        }
        let mut b = (offset + AFTER).min(text.len());
        while !text.is_char_boundary(b) {
            b -= 1;
        }
        Request {
            file,
            language: language.into(),
            before: text[a..offset].into(),
            after: text[offset..b].into(),
        }
    }
}

pub fn is_local(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or(url);
    let host = host.split(['/', ':']).next().unwrap_or_default();
    matches!(host, "localhost" | "127.0.0.1")
}

/// Arquivos que costumam guardar segredos nunca saem da máquina.
pub fn is_sensitive(file: &str) -> bool {
    let f = file.to_lowercase();
    let name = f.rsplit(['/', '\\']).next().unwrap_or_default();
    name.starts_with(".env")
        || name == "wp-config.php"
        || name.contains("secret")
        || name.contains("credential")
        || [".pem", ".key", ".p12", ".pfx"].iter().any(|e| name.ends_with(e))
}

/// Bloqueante: chamar fora da thread de interface.
pub fn complete(cfg: &Completion, r: &Request) -> Result<String> {
    if cfg.model.is_empty() {
        bail!("defina ai.completion.model");
    }
    let local = is_local(&cfg.base_url);
    if !local && !cfg.base_url.starts_with("https://") {
        bail!("ai.completion.base_url precisa usar https");
    }
    let key = std::env::var(&cfg.api_key_env).unwrap_or_default();
    if key.is_empty() && !local {
        bail!("variável {} não definida", cfg.api_key_env);
    }
    let user = format!("File: {} ({})\n\n{}<CURSOR>{}", r.file, r.language, r.before, r.after);
    let body = json!({
        "model": cfg.model,
        "messages": [{"role": "system", "content": SYSTEM}, {"role": "user", "content": user}],
    });
    let mut req = ureq::post(format!("{}/chat/completions", cfg.base_url.trim_end_matches('/')))
        .config()
        .timeout_global(Some(Duration::from_secs(12)))
        .build();
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"));
    }
    let v: Value = req.send_json(&body)?.body_mut().read_json()?;
    let text = v["choices"][0]["message"]["content"].as_str().context("resposta sem texto")?;
    Ok(clean(text, &r.after))
}

/// Remove cercas de markdown e o trecho que já existe depois do cursor.
fn clean(text: &str, after: &str) -> String {
    let mut t = text;
    if let Some(rest) = t.trim_start().strip_prefix("```") {
        t = rest.split_once('\n').map_or("", |(_, b)| b);
        t = t.trim_end().strip_suffix("```").unwrap_or(t);
        t = t.strip_suffix('\n').unwrap_or(t);
    }
    let line = after.split('\n').next().unwrap_or_default().trim_end();
    if !line.is_empty() {
        t = t.strip_suffix(line).unwrap_or(t);
    }
    t.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_and_protects() {
        assert_eq!(clean("```js\nfoo()\n```", ""), "foo()");
        assert_eq!(clean("a, b)", ")"), "a, b");
        assert!(is_sensitive("app/.env.local") && is_sensitive("wp-config.php") && !is_sensitive("env.ts"));
        assert!(is_local("http://localhost:11434/v1") && !is_local("http://localhost.evil.com/v1"));
        let r = Request::new("a".into(), "js", &"é".repeat(5000), 6000);
        assert!(r.before.len() <= BEFORE && r.after.len() <= AFTER);
        let cfg = Completion { base_url: "http://x.com".into(), model: "m".into(), ..Default::default() };
        assert!(complete(&cfg, &r).unwrap_err().to_string().contains("https"));
    }
}
