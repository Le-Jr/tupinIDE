//! Cliente LSP mínimo sobre stdio.

use crate::process::Guard;
use anyhow::{Result, anyhow};
use futures_channel::oneshot;
use lsp_types::{Diagnostic, Uri};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

pub enum Event {
    /// O servidor respondeu ao `initialize`; documentos já podem ser abertos.
    Ready,
    Diagnostics(PathBuf, Vec<Diagnostic>),
    Exited,
}

type Reply = Box<dyn FnOnce(Result<Value>) + Send>;
type Pending = Arc<Mutex<HashMap<i64, Reply>>>;

pub struct Client {
    tx: mpsc::Sender<Value>,
    pending: Pending,
    next_id: AtomicI64,
    _guard: Mutex<Guard>,
}

pub fn uri(path: &Path) -> Uri {
    let mut s = String::from("file://");
    let p = path.to_string_lossy().replace('\\', "/");
    if !p.starts_with('/') {
        s.push('/');
    }
    for b in p.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => s.push(b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    Uri::from_str(&s).expect("caminho escapado é um URI válido")
}

pub fn path(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < raw.len() {
        let hex = (raw[i] == b'%')
            .then(|| raw.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(raw[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let s = String::from_utf8(out).ok()?;
    Some(if cfg!(windows) { s.trim_start_matches('/').into() } else { s.into() })
}

fn read_message(r: &mut impl BufRead) -> Option<Value> {
    let mut len = None;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            if len.is_some() {
                break;
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse::<usize>().ok();
        }
    }
    let mut buf = vec![0; len?];
    r.read_exact(&mut buf).ok()?;
    Some(serde_json::from_slice(&buf).unwrap_or(Value::Null))
}

impl Client {
    pub fn start(
        cmd: &[String],
        root: &Path,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> Result<Arc<Client>> {
        let mut guard = Guard::spawn(
            Command::new(&cmd[0])
                .args(&cmd[1..])
                .current_dir(root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        )?;
        let mut stdin = guard.child().stdin.take().unwrap();
        let stdout = guard.child().stdout.take().unwrap();
        let (tx, rx) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            for msg in rx {
                let body = msg.to_string();
                let sent = write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len());
                if sent.and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });

        let on_event = Arc::new(on_event);
        let pending: Pending = Default::default();
        let (p, reply, ev) = (pending.clone(), tx.clone(), on_event.clone());
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Some(msg) = read_message(&mut r) {
                handle(msg, &p, &reply, &*ev);
            }
            p.lock().unwrap().clear();
            ev(Event::Exited);
        });

        let client = Client { tx, pending, next_id: AtomicI64::new(1), _guard: Mutex::new(guard) };
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let init = json!({
            "processId": std::process::id(),
            "rootUri": uri(root),
            "workspaceFolders": [{"uri": uri(root), "name": name}],
            "capabilities": {
                "textDocument": {
                    "synchronization": {"didSave": true},
                    "completion": {"completionItem": {"snippetSupport": false}},
                    "hover": {"contentFormat": ["markdown", "plaintext"]},
                    "definition": {"linkSupport": true},
                    "publishDiagnostics": {},
                    "formatting": {},
                },
                "workspace": {"workspaceFolders": true, "configuration": true},
            },
        });
        let tx = client.tx.clone();
        client.send("initialize", init, Box::new(move |r| {
            if r.is_ok() {
                let _ = tx.send(json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
                on_event(Event::Ready);
            }
        }));
        Ok(Arc::new(client))
    }

    fn send(&self, method: &str, params: Value, reply: Reply) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.pending.lock().unwrap().insert(id, reply);
        let _ = self.tx.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    }

    pub fn request(&self, method: &str, params: Value) -> oneshot::Receiver<Result<Value>> {
        let (tx, rx) = oneshot::channel();
        self.send(method, params, Box::new(move |r| drop(tx.send(r))));
        rx
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.tx.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }
}

fn handle(msg: Value, pending: &Pending, reply: &mpsc::Sender<Value>, on_event: &dyn Fn(Event)) {
    match (msg["method"].as_str(), msg.get("id")) {
        (Some("textDocument/publishDiagnostics"), _) => {
            let p = &msg["params"];
            if let Some(file) = p["uri"].as_str().and_then(path) {
                let list = serde_json::from_value(p["diagnostics"].clone()).unwrap_or_default();
                on_event(Event::Diagnostics(file, list));
            }
        }
        // Pedidos do servidor: responde o mínimo para ele não ficar esperando.
        (Some(method), Some(id)) => {
            let result = match method {
                "workspace/configuration" => {
                    let n = msg["params"]["items"].as_array().map_or(0, Vec::len);
                    json!(vec![Value::Null; n])
                }
                "workspace/applyEdit" => json!({"applied": false}),
                _ => Value::Null,
            };
            let _ = reply.send(json!({"jsonrpc": "2.0", "id": id, "result": result}));
        }
        (None, Some(id)) => {
            let callback = id.as_i64().and_then(|id| pending.lock().unwrap().remove(&id));
            if let Some(callback) = callback {
                callback(match msg.get("error") {
                    Some(e) => Err(anyhow!("{}", e["message"].as_str().unwrap_or("erro do LSP"))),
                    None => Ok(msg["result"].clone()),
                });
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_round_trip_and_framing() {
        for p in ["/tmp/a b/ação#1.ts", "/x/%20.js"] {
            assert_eq!(path(uri(Path::new(p)).as_str()).unwrap(), Path::new(p));
        }
        let mut r = std::io::Cursor::new("Content-Length: 7\r\nX: y\r\n\r\n{\"a\":1}Content-Length: 2\r\n\r\n{}");
        assert_eq!(read_message(&mut r).unwrap()["a"], 1);
        assert_eq!(read_message(&mut r).unwrap(), json!({}));
        assert!(read_message(&mut r).is_none());
    }
}
