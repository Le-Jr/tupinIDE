//! Sessões de agentes. Cada provedor traduz seu protocolo para [`Event`]; o resto da
//! IDE só conhece [`Session`].

use crate::config::{Ai, Provider};
use crate::process::{Guard, each_line, which};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::Instant;

/// Id do ator principal; subagentes usam o id da ferramenta que os criou.
pub const MAIN: &str = "main";
const MAX_OUTPUT: usize = 6000;
const MAX_ENTRIES: usize = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Plan,
    Build,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Working,
    /// Precisa de uma resposta do usuário.
    Waiting,
    Idle,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Thinking,
    Reading,
    Writing,
    Running,
    Web,
    Delegating,
    Waiting,
    Done,
    Error,
    Idle,
}

impl Activity {
    pub fn label(self) -> &'static str {
        match self {
            Activity::Thinking => "pensando",
            Activity::Reading => "lendo",
            Activity::Writing => "editando",
            Activity::Running => "executando",
            Activity::Web => "pesquisando na web",
            Activity::Delegating => "coordenando",
            Activity::Waiting => "esperando você",
            Activity::Done => "terminou",
            Activity::Error => "com erro",
            Activity::Idle => "descansando",
        }
    }

    fn of_tool(name: &str) -> Activity {
        match name {
            "Read" | "Grep" | "Glob" | "LS" | "NotebookRead" | "ToolSearch" | "Skill" => Activity::Reading,
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => Activity::Writing,
            "WebFetch" | "WebSearch" => Activity::Web,
            "Agent" | "Task" => Activity::Delegating,
            "ExitPlanMode" | "AskUserQuestion" => Activity::Waiting,
            _ => Activity::Running,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub text: String,
    pub options: Vec<(String, String)>,
    pub multi: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Plan(String),
    Questions(Vec<Question>),
    Tool { name: String, summary: String, detail: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: String,
    pub tool_id: String,
    pub ask: Ask,
    input: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Started { remote_id: String, model: String },
    Delta(String),
    Text { actor: String, text: String },
    Thinking { actor: String },
    ToolStart { actor: String, id: String, name: String, input: Value },
    ToolEnd { id: String, ok: bool, output: String },
    SubagentStart { id: String, kind: String, task: String },
    SubagentEnd { id: String, ok: bool },
    Ask(Request),
    AskCancelled(String),
    Phase(Phase),
    TurnEnd { ok: bool, cost: f64, error: String },
    /// O processo do turno/sessão terminou. Carrega a geração para ignorar processos antigos.
    Exited { generation: u64, error: String },
}

#[derive(Clone, Debug)]
pub struct Actor {
    pub id: String,
    pub name: String,
    pub task: String,
    pub activity: Activity,
    pub detail: String,
    pub since: Instant,
    pub finished: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    User(String),
    Assistant { actor: String, text: String, streaming: bool },
    Tool { actor: String, id: String, name: String, summary: String, output: String, ok: Option<bool> },
    Plan(String),
    Note { text: String, error: bool },
}

pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

pub struct Session {
    pub provider: Provider,
    pub title: String,
    pub root: PathBuf,
    pub model: String,
    pub phase: Phase,
    pub status: Status,
    pub actors: Vec<Actor>,
    pub entries: Vec<Entry>,
    pub requests: Vec<Request>,
    /// Arquivos alterados pelo agente, na ordem da primeira alteração.
    pub touched: Vec<PathBuf>,
    pub cost: f64,
    pub turn_started: Instant,
    remote_id: Option<String>,
    generation: u64,
    driver: Option<Driver>,
    sink: Sink,
    ai: Ai,
}

struct Driver {
    stdin: Option<mpsc::Sender<Value>>,
    _guard: Guard,
}

impl Session {
    pub fn new(provider: Provider, root: PathBuf, phase: Phase, ai: Ai, sink: Sink) -> Self {
        Session {
            provider,
            title: "Nova sessão".into(),
            root,
            model: String::new(),
            phase,
            status: Status::Idle,
            actors: vec![Actor::new(MAIN, provider.label(), "")],
            entries: vec![],
            requests: vec![],
            touched: vec![],
            cost: 0.,
            turn_started: Instant::now(),
            remote_id: None,
            generation: 0,
            driver: None,
            sink,
            ai,
        }
    }

    pub fn actor(&self, id: &str) -> Option<&Actor> {
        self.actors.iter().find(|a| a.id == id)
    }

    fn actor_mut(&mut self, id: &str) -> Option<&mut Actor> {
        self.actors.iter_mut().find(|a| a.id == id)
    }

    fn act(&mut self, id: &str, activity: Activity, detail: impl Into<String>) {
        if let Some(a) = self.actor_mut(id) {
            if a.activity != activity {
                a.activity = activity;
                a.since = Instant::now();
            }
            a.detail = detail.into();
        }
    }

    pub fn note(&mut self, text: impl Into<String>, error: bool) {
        self.push(Entry::Note { text: text.into(), error });
    }

    fn push(&mut self, e: Entry) {
        if self.entries.len() >= MAX_ENTRIES {
            self.entries.drain(..MAX_ENTRIES / 10);
        }
        self.entries.push(e);
    }

    // ---- comandos do usuário ------------------------------------------------

    pub fn send(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if self.entries.is_empty() {
            self.title = text.lines().next().unwrap_or_default().chars().take(60).collect();
        }
        self.push(Entry::User(text.into()));
        // Com um pedido aberto, o texto é a resposta a ele.
        match self.requests.first().map(|r| (r.id.clone(), r.ask.clone())) {
            Some((id, Ask::Questions(qs))) => {
                let answers = qs.into_iter().map(|q| (q.text, text.to_string())).collect();
                self.entries.pop(); // `answer` registra pergunta e resposta juntas
                self.answer(&id, answers);
                return;
            }
            Some((id, _)) => {
                self.deny(&id, text);
                return;
            }
            None => {}
        }
        self.turn(text);
    }

    fn turn(&mut self, text: &str) {
        // uma mensagem no meio do turno não deve zerar o relógio nem os subagentes ativos
        if self.status != Status::Working {
            self.turn_started = Instant::now();
            self.actors.retain(|a| a.id == MAIN || a.finished.is_none());
        }
        self.status = Status::Working;
        self.act(MAIN, Activity::Thinking, "");
        let result = match self.provider {
            Provider::Claude => self.claude_turn(text),
            Provider::Codex => self.codex_turn(text),
        };
        if let Err(e) = result {
            self.fail(format!("{e:#}"));
        }
    }

    pub fn approve(&mut self, id: &str) {
        let Some(r) = self.take_request(id) else { return };
        let is_plan = matches!(r.ask, Ask::Plan(_));
        if is_plan {
            self.phase = Phase::Build;
            self.note("Plano aprovado", false);
        }
        self.resume_after(&r);
        if self.provider == Provider::Codex {
            self.turn("O plano foi aprovado. Implemente-o agora por completo.");
            return;
        }
        let mut body = json!({"behavior": "allow", "updatedInput": r.input});
        if is_plan {
            body["updatedPermissions"] =
                json!([{"type": "setMode", "mode": "acceptEdits", "destination": "session"}]);
        }
        self.reply(&r.id, body);
    }

    pub fn answer(&mut self, id: &str, answers: BTreeMap<String, String>) {
        let Some(mut r) = self.take_request(id) else { return };
        let text = answers.iter().map(|(q, a)| format!("{q}\n→ {a}")).collect::<Vec<_>>().join("\n");
        self.push(Entry::User(text));
        r.input["answers"] = json!(answers);
        self.resume_after(&r);
        self.reply(&r.id, json!({"behavior": "allow", "updatedInput": r.input}));
    }

    pub fn deny(&mut self, id: &str, reason: &str) {
        let Some(r) = self.take_request(id) else { return };
        self.resume_after(&r);
        if self.provider == Provider::Codex {
            self.turn(&format!("Ajuste o plano, sem implementar ainda. Pedido: {reason}"));
            return;
        }
        let message = match (&r.ask, reason.is_empty()) {
            (_, false) => reason.to_string(),
            (Ask::Plan(_), _) => "O usuário não aprovou o plano.".into(),
            _ => "O usuário negou esta ação.".into(),
        };
        self.reply(&r.id, json!({"behavior": "deny", "message": message}));
    }

    fn take_request(&mut self, id: &str) -> Option<Request> {
        let i = self.requests.iter().position(|r| r.id == id)?;
        Some(self.requests.remove(i))
    }

    fn resume_after(&mut self, r: &Request) {
        let actor = self.tool_actor(&r.tool_id);
        self.act(&actor, Activity::Thinking, "");
        if self.requests.is_empty() {
            self.status = Status::Working;
        }
    }

    /// Interrompe o turno atual; a conversa pode continuar depois.
    pub fn interrupt(&mut self) {
        if matches!(self.status, Status::Idle | Status::Failed) {
            return;
        }
        for r in std::mem::take(&mut self.requests) {
            if self.provider == Provider::Claude {
                self.reply(&r.id, json!({"behavior": "deny", "message": "Interrompido.", "interrupt": true}));
            }
        }
        match self.provider {
            Provider::Claude => self.control(json!({"subtype": "interrupt"})),
            Provider::Codex => {
                self.generation += 1;
                self.driver = None;
            }
        }
        self.note("Interrompido", false);
        self.end_turn(true);
    }

    /// Troca entre planejar e construir fora de um turno.
    pub fn set_phase(&mut self, phase: Phase) {
        if phase == self.phase || self.status != Status::Idle {
            return;
        }
        self.phase = phase;
        if self.provider == Provider::Claude && self.driver.is_some() {
            self.control(json!({"subtype": "set_permission_mode", "mode": claude_mode(phase)}));
        }
    }

    // ---- eventos --------------------------------------------------------------

    pub fn apply(&mut self, mut event: Event) {
        // o Codex recomeça os ids a cada processo
        if self.provider == Provider::Codex
            && let Event::ToolStart { id, .. } | Event::ToolEnd { id, .. } = &mut event
        {
            *id = format!("{}:{id}", self.generation);
        }
        match event {
            Event::Started { remote_id, model } => {
                self.remote_id = Some(remote_id);
                if !model.is_empty() {
                    self.model = model;
                }
            }
            Event::Delta(d) => {
                self.act(MAIN, Activity::Thinking, "escrevendo");
                match self.entries.last_mut() {
                    Some(Entry::Assistant { text, streaming: true, .. }) => text.push_str(&d),
                    _ => self.push(Entry::Assistant { actor: MAIN.into(), text: d, streaming: true }),
                }
            }
            Event::Text { actor, text } => {
                if text.trim().is_empty() {
                    return;
                }
                self.act(&actor, Activity::Thinking, "");
                let stream = self.entries.iter_mut().rev().take(8).find_map(|e| match e {
                    Entry::Assistant { actor: a, text, streaming } if *streaming && *a == actor => {
                        Some((text, streaming))
                    }
                    _ => None,
                });
                match stream {
                    Some((t, s)) => {
                        *t = text;
                        *s = false;
                    }
                    None => self.push(Entry::Assistant { actor, text, streaming: false }),
                }
            }
            Event::Thinking { actor } => self.act(&actor, Activity::Thinking, ""),
            Event::ToolStart { actor, id, name, input } => {
                let summary = summarize(&input, &self.root);
                let activity = Activity::of_tool(&name);
                if activity == Activity::Writing {
                    let paths = ["file_path", "notebook_path"].iter().filter_map(|k| input[*k].as_str());
                    let many = input["paths"].as_array().into_iter().flatten().filter_map(|p| p.as_str());
                    for p in paths.chain(many).map(|p| self.root.join(p)) {
                        // o arquivo do plano fica fora do projeto e não interessa aqui
                        if p.starts_with(&self.root) && !self.touched.contains(&p) {
                            self.touched.push(p);
                        }
                    }
                }
                self.act(&actor, activity, summary.clone());
                // o Codex repete o início ao atualizar o item
                if self.entries.iter().rev().take(40).any(|e| matches!(e, Entry::Tool { id: i, .. } if *i == id)) {
                    return;
                }
                self.push(Entry::Tool { actor, id, name, summary, output: String::new(), ok: None });
            }
            Event::ToolEnd { id, ok, output } => {
                let mut owner = None;
                for e in self.entries.iter_mut().rev() {
                    if let Entry::Tool { id: i, ok: state, output: out, actor, .. } = e
                        && *i == id
                    {
                        *state = Some(ok);
                        *out = truncate(output);
                        owner = Some(actor.clone());
                        break;
                    }
                }
                if let Some(owner) = owner
                    && self.actor(&owner).is_some_and(|a| a.finished.is_none())
                {
                    self.act(&owner, Activity::Thinking, "");
                }
            }
            Event::SubagentStart { id, kind, task } => {
                if self.actor(&id).is_none() {
                    let mut a = Actor::new(&id, &kind, &task);
                    a.activity = Activity::Thinking;
                    self.actors.push(a);
                }
            }
            Event::SubagentEnd { id, ok } => {
                self.act(&id, if ok { Activity::Done } else { Activity::Error }, "");
                if let Some(a) = self.actor_mut(&id) {
                    a.finished = Some(Instant::now());
                }
            }
            Event::Ask(r) => {
                let actor = self.tool_actor(&r.tool_id);
                let detail = match &r.ask {
                    Ask::Plan(plan) => {
                        self.push(Entry::Plan(plan.clone()));
                        "plano pronto para revisão".to_string()
                    }
                    Ask::Questions(_) => "tem uma pergunta".into(),
                    Ask::Tool { summary, .. } => summary.clone(),
                };
                self.act(&actor, Activity::Waiting, detail);
                self.status = Status::Waiting;
                self.requests.push(r);
            }
            Event::AskCancelled(id) => {
                if let Some(r) = self.take_request(&id) {
                    self.resume_after(&r);
                }
            }
            Event::Phase(p) => self.phase = p,
            Event::TurnEnd { ok, cost, error } => {
                self.cost = self.cost.max(cost);
                if !ok && !error.is_empty() && self.status != Status::Idle {
                    self.note(error, true);
                }
                if self.status == Status::Idle {
                    return; // já interrompido pelo usuário
                }
                self.end_turn(ok);
                if self.provider == Provider::Codex && self.phase == Phase::Plan && ok {
                    self.codex_plan();
                }
            }
            Event::Exited { generation, error } => {
                if generation != self.generation {
                    return;
                }
                self.driver = None;
                if matches!(self.status, Status::Working | Status::Waiting) && self.requests_need_process() {
                    self.fail(if error.is_empty() { "o processo do agente terminou".into() } else { error });
                }
            }
        }
    }

    /// No Codex a revisão do plano acontece entre processos, então a saída é esperada.
    fn requests_need_process(&self) -> bool {
        self.provider == Provider::Claude || self.requests.is_empty()
    }

    fn end_turn(&mut self, ok: bool) {
        self.status = if ok { Status::Idle } else { Status::Failed };
        self.requests.clear();
        for e in &mut self.entries {
            match e {
                Entry::Assistant { streaming, .. } => *streaming = false,
                Entry::Tool { ok: state @ None, .. } => *state = Some(ok),
                _ => {}
            }
        }
        for a in &mut self.actors {
            if a.finished.is_none() {
                a.activity = if ok { Activity::Done } else { Activity::Error };
                a.detail.clear();
                a.since = Instant::now();
                if a.id != MAIN {
                    a.finished = Some(Instant::now());
                }
            }
        }
    }

    fn fail(&mut self, error: String) {
        self.note(error, true);
        self.end_turn(false);
    }

    fn tool_actor(&self, tool_id: &str) -> String {
        self.entries
            .iter()
            .rev()
            .find_map(|e| match e {
                Entry::Tool { id, actor, .. } if id == tool_id => Some(actor.clone()),
                _ => None,
            })
            .unwrap_or_else(|| MAIN.into())
    }

    // ---- Claude -----------------------------------------------------------------

    fn claude_turn(&mut self, text: &str) -> Result<()> {
        if self.driver.is_none() {
            self.start_claude()?;
        }
        self.write(json!({"type": "user", "message": {"role": "user", "content": text}}));
        Ok(())
    }

    fn start_claude(&mut self) -> Result<()> {
        let mut cmd = command(&self.ai.claude_command, &self.root)?;
        cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
            .args(["--include-partial-messages", "--forward-subagent-text"])
            .args(["--permission-prompt-tool", "stdio"])
            .args(["--permission-mode", claude_mode(self.phase)])
            // a IDE pode ter sido aberta de dentro de uma sessão do Claude Code
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CODE_ENTRYPOINT");
        if !self.ai.claude_model.is_empty() {
            cmd.args(["--model", &self.ai.claude_model]);
        }
        if let Some(id) = &self.remote_id {
            cmd.args(["--resume", id]);
        }
        self.launch(cmd, true, None, claude_events)
    }

    fn write(&self, v: Value) {
        if let Some(tx) = self.driver.as_ref().and_then(|d| d.stdin.as_ref()) {
            let _ = tx.send(v);
        }
    }

    fn reply(&self, id: &str, body: Value) {
        self.write(json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": id, "response": body},
        }));
    }

    fn control(&mut self, request: Value) {
        let id = format!("tupin-{}", self.entries.len());
        self.write(json!({"type": "control_request", "request_id": id, "request": request}));
    }

    // ---- Codex ------------------------------------------------------------------

    fn codex_turn(&mut self, text: &str) -> Result<()> {
        let mut cmd = command(&self.ai.codex_command, &self.root)?;
        cmd.arg("exec");
        if let Some(id) = &self.remote_id {
            cmd.args(["resume", id]);
        }
        let sandbox = match self.phase {
            Phase::Plan => "read-only",
            Phase::Build => "workspace-write",
        };
        cmd.args(["--json", "--skip-git-repo-check", "-c"]).arg(format!("sandbox_mode=\"{sandbox}\""));
        if !self.ai.codex_model.is_empty() {
            cmd.args(["-m", &self.ai.codex_model]);
        }
        cmd.arg("-");
        let prompt = match self.phase {
            Phase::Plan => format!(
                "Modo de planejamento: investigue o projeto e responda com um plano de implementação completo \
                 em Markdown. Não altere nenhum arquivo.\n\n{text}"
            ),
            Phase::Build => text.to_string(),
        };
        // turno novo substitui o processo anterior
        self.driver = None;
        self.launch(cmd, false, Some(prompt), codex_events)
    }

    /// O plano do Codex é a última mensagem do turno de planejamento.
    fn codex_plan(&mut self) {
        let last = self.entries.iter().rposition(|e| matches!(e, Entry::Assistant { .. }));
        let Some(i) = last else { return };
        let Entry::Assistant { text, .. } = self.entries.remove(i) else { return };
        self.apply(Event::Ask(Request {
            id: "codex-plan".into(),
            tool_id: String::new(),
            ask: Ask::Plan(text),
            input: Value::Null,
        }));
    }

    // ---- processo ---------------------------------------------------------------

    fn launch(
        &mut self,
        mut cmd: Command,
        keep_stdin: bool,
        input: Option<String>,
        parse: fn(&Value, &mut Vec<Event>),
    ) -> Result<()> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut guard = Guard::spawn(&mut cmd).context("não foi possível iniciar o agente")?;
        let child = guard.child();
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();

        let (tx, rx) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            if let Some(text) = input {
                let _ = stdin.write_all(text.as_bytes());
            }
            for v in rx {
                if writeln!(stdin, "{v}").and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });

        let errors = std::thread::spawn(move || {
            let mut s = vec![];
            let _ = stderr.read_to_end(&mut s);
            let s = String::from_utf8_lossy(&s);
            let tail: Vec<&str> = s.lines().rev().filter(|l| !l.trim().is_empty()).take(4).collect();
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        });
        self.generation += 1;
        let (generation, sink) = (self.generation, self.sink.clone());
        std::thread::spawn(move || {
            let mut out = vec![];
            each_line(stdout, |line| {
                if let Ok(v) = serde_json::from_str::<Value>(line) {
                    parse(&v, &mut out);
                    out.drain(..).for_each(|e| sink(e));
                }
            });
            sink(Event::Exited { generation, error: errors.join().unwrap_or_default() });
        });
        self.driver = Some(Driver { stdin: keep_stdin.then_some(tx), _guard: guard });
        Ok(())
    }
}

impl Actor {
    fn new(id: &str, name: &str, task: &str) -> Self {
        Actor {
            id: id.into(),
            name: name.into(),
            task: task.into(),
            activity: Activity::Idle,
            detail: String::new(),
            since: Instant::now(),
            finished: None,
        }
    }
}

fn command(name: &str, root: &Path) -> Result<Command> {
    let exe = which(name).ok_or_else(|| anyhow!("`{name}` não encontrado; instale o CLI ou ajuste a configuração"))?;
    let mut c = Command::new(exe);
    c.current_dir(root);
    Ok(c)
}

fn claude_mode(p: Phase) -> &'static str {
    match p {
        Phase::Plan => "plan",
        Phase::Build => "acceptEdits",
    }
}

fn truncate(mut s: String) -> String {
    if s.len() > MAX_OUTPUT {
        let mut i = MAX_OUTPUT;
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        s.truncate(i);
        s.push_str("\n… (cortado)");
    }
    s
}

/// Uma linha que diz sobre o que é a ferramenta.
fn summarize(input: &Value, root: &Path) -> String {
    let keys = [
        "file_path", "notebook_path", "command", "pattern", "query", "url", "description", "path", "skill",
        "prompt",
    ];
    let Some(s) = keys.iter().find_map(|k| input[*k].as_str()) else { return String::new() };
    let s = Path::new(s).strip_prefix(root).ok().and_then(|p| p.to_str()).unwrap_or(s);
    let line = s.lines().next().unwrap_or_default();
    let mut short: String = line.chars().take(160).collect();
    if short.len() < s.trim_end().len() {
        short.push('…');
    }
    short
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => {
            parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn claude_events(v: &Value, out: &mut Vec<Event>) {
    let parent = v["parent_tool_use_id"].as_str();
    let actor = parent.unwrap_or(MAIN).to_string();
    match v["type"].as_str().unwrap_or_default() {
        "system" => match v["subtype"].as_str().unwrap_or_default() {
            "init" => {
                out.push(Event::Started { remote_id: str_of(&v["session_id"]), model: str_of(&v["model"]) })
            }
            "status" => match v["permissionMode"].as_str() {
                Some("plan") => out.push(Event::Phase(Phase::Plan)),
                Some(_) => out.push(Event::Phase(Phase::Build)),
                None => {}
            },
            // outros tipos de tarefa (shell em segundo plano) não são atores
            "task_started" if v["task_type"] == "local_agent" => out.push(Event::SubagentStart {
                id: str_of(&v["tool_use_id"]),
                kind: v["subagent_type"].as_str().unwrap_or("agente").into(),
                task: str_of(&v["description"]),
            }),
            "task_notification" => {
                out.push(Event::SubagentEnd { id: str_of(&v["tool_use_id"]), ok: v["status"] == "completed" })
            }
            _ => {}
        },
        "stream_event" if parent.is_none() => {
            if let Some(t) = v["event"]["delta"]["text"].as_str() {
                out.push(Event::Delta(t.into()));
            }
        }
        "assistant" => {
            for c in v["message"]["content"].as_array().into_iter().flatten() {
                match c["type"].as_str().unwrap_or_default() {
                    "text" => out.push(Event::Text { actor: actor.clone(), text: str_of(&c["text"]) }),
                    "thinking" | "redacted_thinking" => out.push(Event::Thinking { actor: actor.clone() }),
                    "tool_use" => out.push(Event::ToolStart {
                        actor: actor.clone(),
                        id: str_of(&c["id"]),
                        name: str_of(&c["name"]),
                        input: c["input"].clone(),
                    }),
                    _ => {}
                }
            }
        }
        "user" => {
            for c in v["message"]["content"].as_array().into_iter().flatten() {
                if c["type"] == "tool_result" {
                    out.push(Event::ToolEnd {
                        id: str_of(&c["tool_use_id"]),
                        ok: c["is_error"] != true,
                        output: text_of(&c["content"]),
                    });
                }
            }
        }
        "control_request" if v["request"]["subtype"] == "can_use_tool" => {
            out.push(Event::Ask(claude_ask(v)));
        }
        "control_cancel_request" => out.push(Event::AskCancelled(str_of(&v["request_id"]))),
        "result" => {
            let ok = v["is_error"] != true && v["subtype"].as_str().unwrap_or("success") == "success";
            let error = if ok {
                String::new()
            } else {
                let list = text_of(&v["errors"]);
                let first = v["errors"][0].as_str().unwrap_or(&list).to_string();
                v["result"].as_str().map(str::to_string).filter(|s| !s.is_empty()).unwrap_or(first)
            };
            out.push(Event::TurnEnd { ok, cost: v["total_cost_usd"].as_f64().unwrap_or(0.), error });
        }
        _ => {}
    }
}

fn claude_ask(v: &Value) -> Request {
    let r = &v["request"];
    let input = r["input"].clone();
    let name = str_of(&r["tool_name"]);
    let ask = match name.as_str() {
        "ExitPlanMode" => Ask::Plan(str_of(&input["plan"])),
        "AskUserQuestion" => Ask::Questions(
            input["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|q| Question {
                    text: str_of(&q["question"]),
                    multi: q["multiSelect"] == true,
                    options: q["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|o| (str_of(&o["label"]), str_of(&o["description"])))
                        .collect(),
                })
                .collect(),
        ),
        _ => {
            // O usuário precisa ver exatamente o que vai autorizar, sem cortes.
            let detail = match input["command"].as_str() {
                Some(c) => c.to_string(),
                None => serde_json::to_string_pretty(&input).unwrap_or_default(),
            };
            let summary = r["description"].as_str().map(str::to_string);
            Ask::Tool {
                summary: summary.unwrap_or_else(|| summarize(&input, Path::new(""))),
                name,
                detail,
            }
        }
    };
    Request { id: str_of(&v["request_id"]), tool_id: str_of(&r["tool_use_id"]), ask, input }
}

fn codex_events(v: &Value, out: &mut Vec<Event>) {
    let kind = v["type"].as_str().unwrap_or_default();
    match kind {
        "thread.started" => {
            out.push(Event::Started { remote_id: str_of(&v["thread_id"]), model: String::new() })
        }
        "turn.completed" => out.push(Event::TurnEnd { ok: true, cost: 0., error: String::new() }),
        "turn.failed" => {
            out.push(Event::TurnEnd { ok: false, cost: 0., error: str_of(&v["error"]["message"]) })
        }
        "item.started" | "item.updated" | "item.completed" => {
            let item = &v["item"];
            let (id, done) = (str_of(&item["id"]), kind == "item.completed");
            let (name, input, output) = match item["type"].as_str().unwrap_or_default() {
                "agent_message" => {
                    if done {
                        out.push(Event::Text { actor: MAIN.into(), text: str_of(&item["text"]) });
                    }
                    return;
                }
                "reasoning" => {
                    out.push(Event::Thinking { actor: MAIN.into() });
                    return;
                }
                "command_execution" => {
                    ("Bash", json!({"command": item["command"]}), str_of(&item["aggregated_output"]))
                }
                "file_change" => {
                    let paths: Vec<Value> = item["changes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| c["path"].clone())
                        .collect();
                    let first = paths.first().cloned().unwrap_or_default();
                    ("Edit", json!({"file_path": first, "paths": paths}), String::new())
                }
                "web_search" => ("WebSearch", json!({"query": item["query"]}), String::new()),
                "mcp_tool_call" => {
                    let what = format!("{}.{}", str_of(&item["server"]), str_of(&item["tool"]));
                    ("MCP", json!({"description": what}), String::new())
                }
                "collab_tool_call" => {
                    codex_collab(item, done, out);
                    return;
                }
                _ => return,
            };
            out.push(Event::ToolStart { actor: MAIN.into(), id: id.clone(), name: name.into(), input });
            if done {
                out.push(Event::ToolEnd { id, ok: item["status"] != "failed", output });
            }
        }
        _ => {}
    }
}

/// Subagentes do Codex: um item de colaboração descreve o estado de várias threads.
fn codex_collab(item: &Value, done: bool, out: &mut Vec<Event>) {
    for id in item["receiver_thread_ids"].as_array().into_iter().flatten().filter_map(|i| i.as_str()) {
        if item["tool"] == "spawn_agent" {
            let task: String = str_of(&item["prompt"]).chars().take(120).collect();
            out.push(Event::SubagentStart { id: id.into(), kind: "Subagente".into(), task });
        }
        let state = item["agents_states"][id]["status"].as_str().unwrap_or_default();
        if done && matches!(state, "completed" | "errored" | "shutdown" | "interrupted") {
            out.push(Event::SubagentEnd { id: id.into(), ok: !matches!(state, "errored" | "interrupted") });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(p: Provider) -> Session {
        let ai = Ai { claude_command: "/nao/existe".into(), codex_command: "/nao/existe".into(), ..Ai::default() };
        Session::new(p, "/p".into(), Phase::Plan, ai, Arc::new(|_| {}))
    }

    fn feed(s: &mut Session, lines: &[Value]) {
        let parse = if s.provider == Provider::Claude { claude_events } else { codex_events };
        for l in lines {
            let mut out = vec![];
            parse(l, &mut out);
            out.into_iter().for_each(|e| s.apply(e));
        }
    }

    fn activity(s: &Session, id: &str) -> Activity {
        s.actor(id).unwrap().activity
    }

    #[test]
    fn claude_subagent_lifecycle() {
        let mut s = session(Provider::Claude);
        s.status = Status::Working;
        feed(&mut s, &[
            json!({"type":"system","subtype":"init","session_id":"abc","model":"m"}),
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"t1","name":"Agent","input":{"description":"achar"}}]}}),
            json!({"type":"system","subtype":"task_started","task_type":"local_agent","tool_use_id":"t1","subagent_type":"Explore","description":"achar"}),
            json!({"type":"assistant","parent_tool_use_id":"t1","message":{"content":[{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"/p/src/a.js"}}]}}),
        ]);
        assert_eq!((activity(&s, MAIN), activity(&s, "t1")), (Activity::Delegating, Activity::Reading));
        assert_eq!(s.actor("t1").unwrap().detail, "src/a.js");
        feed(&mut s, &[
            json!({"type":"user","parent_tool_use_id":"t1","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"oi"}]}}),
            json!({"type":"system","subtype":"task_notification","tool_use_id":"t1","status":"completed"}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"fim"}]}]}}),
        ]);
        assert_eq!((activity(&s, MAIN), activity(&s, "t1")), (Activity::Thinking, Activity::Done));
        feed(&mut s, &[json!({"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.5})]);
        assert_eq!((s.status, s.cost), (Status::Idle, 0.5));
    }

    #[test]
    fn claude_plan_permission_and_streaming() {
        let mut s = session(Provider::Claude);
        s.status = Status::Working;
        feed(&mut s, &[
            json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Ol"}}}),
            json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"á"}}}),
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"Olá!"}]}}),
            json!({"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","tool_use_id":"x","input":{"plan":"# P"}}}),
        ]);
        assert_eq!(s.entries[0], Entry::Assistant { actor: MAIN.into(), text: "Olá!".into(), streaming: false });
        assert_eq!(s.entries[1], Entry::Plan("# P".into()));
        assert_eq!((s.status, activity(&s, MAIN)), (Status::Waiting, Activity::Waiting));
        s.approve("r1");
        assert_eq!((s.status, s.phase), (Status::Working, Phase::Build));
        feed(&mut s, &[json!({"type":"control_request","request_id":"r2","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"y","input":{"command":"a\nb"}}})]);
        assert!(matches!(&s.requests[0].ask, Ask::Tool { detail, .. } if detail == "a\nb"));
        s.deny("r2", "");
        assert!(s.requests.is_empty() && s.status == Status::Working);
        s.interrupt();
        // o resultado de erro que chega depois da interrupção não vira falha
        feed(&mut s, &[json!({"type":"result","subtype":"error_during_execution","is_error":true})]);
        assert_eq!(s.status, Status::Idle);
    }

    #[test]
    fn codex_plan_becomes_a_review() {
        let mut s = session(Provider::Codex);
        s.status = Status::Working;
        feed(&mut s, &[
            json!({"type":"thread.started","thread_id":"z"}),
            json!({"type":"item.started","item":{"id":"i1","type":"command_execution","command":"ls","status":"in_progress"}}),
        ]);
        assert_eq!(activity(&s, MAIN), Activity::Running);
        feed(&mut s, &[
            json!({"type":"item.completed","item":{"id":"i1","type":"command_execution","command":"ls","aggregated_output":"a","status":"completed"}}),
            json!({"type":"item.completed","item":{"id":"i2","type":"agent_message","text":"# Plano"}}),
            json!({"type":"turn.completed"}),
        ]);
        assert_eq!(s.requests[0].ask, Ask::Plan("# Plano".into()));
        let g = s.generation;
        s.apply(Event::Exited { generation: g, error: String::new() });
        assert_eq!(s.status, Status::Waiting);
        assert_eq!(s.entries.iter().filter(|e| matches!(e, Entry::Tool { .. })).count(), 1);
    }

    #[test]
    fn missing_cli_is_reported() {
        let mut s = session(Provider::Claude);
        s.send("oi");
        assert_eq!(s.status, Status::Failed);
        assert!(matches!(s.entries.last(), Some(Entry::Note { error: true, text }) if text.contains("não encontrado")));
    }

    #[test]
    fn touched_files_stay_inside_the_project() {
        let mut s = session(Provider::Codex);
        feed(&mut s, &[json!({"type":"item.completed","item":{"id":"i","type":"file_change","status":"completed","changes":[{"path":"a.js"},{"path":"/fora/b.js"}]}})]);
        assert_eq!(s.touched, [PathBuf::from("/p/a.js")]);
    }

    /// Conversa de verdade com os CLIs instalados. `cargo test -- --ignored live`.
    #[test]
    #[ignore = "usa a conta do usuário"]
    fn live_plan_approve_build() {
        for p in [Provider::Claude, Provider::Codex] {
            let dir = tempfile::tempdir().unwrap();
            let (tx, rx) = mpsc::channel();
            let tx = std::sync::Mutex::new(tx);
            let sink: Sink = Arc::new(move |e| drop(tx.lock().unwrap().send(e)));
            let ai = Ai { claude_model: "haiku".into(), ..Ai::default() };
            let mut s = Session::new(p, dir.path().into(), Phase::Plan, ai, sink);
            s.send("Crie o arquivo b.txt contendo apenas a palavra oi. Plano de uma linha, sem perguntas.");
            let mut planned = false;
            while matches!(s.status, Status::Working | Status::Waiting) {
                s.apply(rx.recv_timeout(std::time::Duration::from_secs(120)).unwrap());
                if let Some(r) = s.requests.first().cloned() {
                    planned |= matches!(r.ask, Ask::Plan(_));
                    s.approve(&r.id);
                }
            }
            eprintln!("{p:?}: {:#?}", s.entries);
            assert!(planned && s.status == Status::Idle);
            assert!(std::fs::read_to_string(dir.path().join("b.txt")).unwrap().contains("oi"));
        }
    }
}
