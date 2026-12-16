//! A janela: projetos, painéis, abas, atalhos e barra de status.

use crate::commands::{self, Command, Leader};
use crate::diff::{self, DiffView};
use crate::editor::{Doc, DocEvent};
use crate::office::view::OfficeWindow;
use crate::picker::{Pick, Picker, PickerEvent};
use crate::player::{Player, PlayingChanged};
use crate::studio::{Studio, StudioEvent, folder, plural};
use crate::terminal::{Terminal, TerminalEvent};
use crate::theme::{self, config, hex, mono, palette};
use crate::ui::{
    appear, appear_late, badge, file_icon, frame, gap, glyph, heading, icon, icon_button, island, keycap, mix, row, slant,
};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::notification::Notification;
use gpui_base::{h_resizable, resizable_panel, v_resizable};
use gpui_component::switch::Switch;
use gpui_component::{Disableable as _, Sizable as _, WindowExt as _};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tupin_core::config::{Config, Provider};
use tupin_core::git::{self, FileStatus};
use tupin_core::project::{self, Entry, Hit, Kind, TaskDef};
use tupin_core::music::Cmd;
use tupin_core::{completion, lang, lsp, vim};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Explorer,
    Search,
    Git,
    Tasks,
}

/// O que ocupa o centro da janela.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Docs,
    Settings,
    Music,
}

struct TreeRow {
    entry: Entry,
    depth: usize,
    open: bool,
}

struct Server {
    client: Arc<lsp::Client>,
    ready: bool,
}

struct Project {
    root: PathBuf,
    name: String,
    kinds: Vec<Kind>,
    tasks: Vec<TaskDef>,
    tabs: Vec<Entity<Doc>>,
    active: usize,
    terminals: Vec<Entity<Terminal>>,
    terminal: usize,
    open_dirs: BTreeSet<PathBuf>,
    tree: Vec<TreeRow>,
    git: Option<git::Status>,
    git_root: PathBuf,
    /// Linhas somadas e removidas por arquivo.
    lines: HashMap<PathBuf, (usize, usize)>,
    servers: HashMap<&'static str, Server>,
    /// Servidores que falharam não são reiniciados a cada aba aberta.
    dead: BTreeSet<&'static str>,
    hits: Vec<Hit>,
    _subs: Vec<Subscription>,
}

impl Project {
    fn doc(&self) -> Option<&Entity<Doc>> {
        self.tabs.get(self.active)
    }
}

type ServerEvent = (PathBuf, &'static str, lsp::Event);

pub struct Workspace {
    projects: Vec<Project>,
    current: usize,
    side: Option<Side>,
    show_terminal: bool,
    show_studio: bool,
    page: Page,
    /// A aba de música está aberta, mesmo que não na frente.
    music_tab: bool,
    player: Entity<Player>,
    office: Option<AnyWindowHandle>,
    studio: Entity<Studio>,
    picker: Option<(Entity<Picker>, Subscription)>,
    /// Teclas digitadas depois do leader.
    leader: Option<String>,
    search: Entity<InputState>,
    search_note: String,
    search_run: usize,
    commit: Entity<InputState>,
    refreshing: bool,
    refresh_again: bool,
    /// Primeiro pedido de fechar com algo pendente.
    close_warned: Option<(Instant, Option<EntityId>)>,
    theme_before: Option<String>,
    focus: FocusHandle,
    lsp_tx: UnboundedSender<ServerEvent>,
    _subs: Vec<Subscription>,
}

impl Workspace {
    pub fn new(paths: Vec<PathBuf>, problem: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let studio = cx.new(|cx| Studio::new(window, cx));
        let player = cx.new(Player::new);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar no projeto"));
        let commit = cx.new(|cx| InputState::new(window, cx).placeholder("Mensagem do commit"));
        let (lsp_tx, mut lsp_rx) = unbounded::<ServerEvent>();

        let mut subs = vec![
            cx.subscribe_in(&studio, window, Self::on_studio),
            cx.subscribe_in(&search, window, |w, _, e: &InputEvent, _, cx| match e {
                InputEvent::Change | InputEvent::PressEnter { .. } => w.run_search(cx),
                _ => {}
            }),
            cx.subscribe_in(&commit, window, |w, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    w.do_commit(window, cx);
                }
            }),
            cx.observe(&studio, |_, _, cx| cx.notify()),
            cx.observe(&player, |_, _, cx| cx.notify()),
            cx.subscribe(&player, |w, _, e: &PlayingChanged, cx| {
                let office = w.studio.read(cx).office.clone();
                office.update(cx, |o, _| o.music = e.0);
            }),
        ];
        let weak = cx.weak_entity();
        let handle = window.window_handle();
        subs.push(cx.intercept_keystrokes(move |e, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let used = weak.update(cx, |w, cx| w.key(&e.keystroke, window, cx)).unwrap_or(false);
            if used {
                cx.stop_propagation();
            }
        }));
        subs.push(cx.observe_window_activation(window, |w, window, cx| {
            if window.is_window_active() {
                w.refresh(window, cx);
            }
        }));
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let close = weak.update(cx, |w, cx| (w.can_close(window, cx), w.office)).unwrap_or((true, None));
            if let (true, Some(office)) = close {
                let _ = office.update(cx, |_, window, _| window.remove_window());
            }
            close.0
        });
        let weak = cx.weak_entity();
        subs.push(cx.on_window_closed(move |cx, _| {
            let _ = weak.update(cx, |w, cx| w.office_closed(cx));
        }));
        cx.spawn_in(window, async move |this, cx| {
            while let Some(e) = lsp_rx.next().await {
                if this.update_in(cx, |w, window, cx| w.on_server(e, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let mut w = Workspace {
            projects: vec![],
            current: 0,
            side: Some(Side::Explorer),
            show_terminal: false,
            show_studio: true,
            page: Page::Docs,
            music_tab: false,
            player,
            office: None,
            studio,
            picker: None,
            leader: None,
            search,
            search_note: String::new(),
            search_run: 0,
            commit,
            refreshing: false,
            refresh_again: false,
            close_warned: None,
            theme_before: None,
            focus: cx.focus_handle(),
            lsp_tx,
            _subs: subs,
        };
        if paths.is_empty() {
            w.restore(window, cx);
        } else {
            for p in paths {
                w.open_path(p, window, cx);
            }
            w.remember(cx);
        }
        if let Some(p) = problem {
            window.defer(cx, move |window, cx| window.push_notification(Notification::error(p).autohide(false), cx));
        }
        window.focus(&w.focus, cx);
        if let Some(d) = w.doc().cloned() {
            d.update(cx, |d, cx| d.focus(window, cx));
        }
        w
    }

    // ---- sessão anterior ---------------------------------------------------------

    fn state_file() -> PathBuf {
        match std::env::var_os("TUPIN_STATE") {
            Some(p) => p.into(),
            None => dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .unwrap_or_else(|| ".".into())
                .join("tupinide/session.json"),
        }
    }

    fn remember(&self, cx: &App) {
        let projects: Vec<Value> = self
            .projects
            .iter()
            .map(|p| {
                let tabs: Vec<_> = p.tabs.iter().filter_map(|t| t.read(cx).path.clone()).collect();
                let active = p.doc().and_then(|d| d.read(cx).path.clone());
                json!({"root": p.root, "tabs": tabs, "active": active})
            })
            .collect();
        let v = json!({"current": self.current, "projects": projects});
        cx.background_executor()
            .spawn(async move {
                let f = Self::state_file();
                if let Some(d) = f.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(f, v.to_string());
            })
            .detach();
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v: Value = std::fs::read_to_string(Self::state_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        for p in v["projects"].as_array().into_iter().flatten() {
            let Some(root) = p["root"].as_str().map(PathBuf::from).filter(|r| r.is_dir()) else { continue };
            self.add_project(root, window, cx);
            for t in p["tabs"].as_array().into_iter().flatten().chain([&p["active"]]) {
                if let Some(t) = t.as_str().map(PathBuf::from).filter(|t| t.is_file()) {
                    self.open_file(t, window, cx);
                }
            }
        }
        let current = v["current"].as_u64().unwrap_or(0) as usize;
        if current < self.projects.len() {
            self.switch(current, window, cx);
        }
    }

    fn can_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let dirty = self.projects.iter().flat_map(|p| &p.tabs).filter(|t| t.read(cx).dirty).count();
        let busy = self.studio.read(cx).busy();
        if dirty == 0 && !busy || self.warned(None) {
            self.remember(cx);
            return true;
        }
        let what = match (dirty, busy) {
            (0, _) => "Há agentes trabalhando".to_string(),
            (n, _) => format!("{} com alterações não salvas", plural(n, "arquivo")),
        };
        self.say(format!("{what}. Feche de novo para sair mesmo assim."), true, window, cx);
        false
    }

    /// `true` se o mesmo pedido já tinha sido feito há pouco; senão registra.
    fn warned(&mut self, what: Option<EntityId>) -> bool {
        let again = self.close_warned.is_some_and(|(t, w)| w == what && t.elapsed() < Duration::from_secs(5));
        self.close_warned = (!again).then(|| (Instant::now(), what));
        again
    }

    fn say(&self, text: impl Into<SharedString>, error: bool, window: &mut Window, cx: &mut App) {
        let n = if error { Notification::warning(text) } else { Notification::info(text) };
        window.defer(cx, move |window, cx| window.push_notification(n, cx));
    }

    // ---- projetos ------------------------------------------------------------------

    fn project(&self) -> Option<&Project> {
        self.projects.get(self.current)
    }

    fn doc(&self) -> Option<&Entity<Doc>> {
        self.project()?.doc()
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if path.is_dir() {
            self.add_project(path, window, cx);
            return;
        }
        if !self.projects.iter().any(|p| path.starts_with(&p.root)) {
            let dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
            let root = git::toplevel(&dir).unwrap_or(dir);
            self.add_project(root, window, cx);
        }
        self.open_file(path, window, cx);
    }

    fn add_project(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.projects.iter().position(|p| p.root == root) {
            self.switch(i, window, cx);
            return;
        }
        let kinds = project::detect(&root);
        let mut p = Project {
            name: folder(&root),
            tasks: project::tasks(&root, &kinds),
            kinds,
            tabs: vec![],
            active: 0,
            terminals: vec![],
            terminal: 0,
            open_dirs: BTreeSet::new(),
            tree: vec![],
            git: None,
            git_root: root.clone(),
            lines: HashMap::new(),
            servers: HashMap::new(),
            dead: BTreeSet::new(),
            hits: vec![],
            root,
            _subs: vec![],
        };
        rebuild_tree(&mut p);
        self.projects.push(p);
        self.switch(self.projects.len() - 1, window, cx);
    }

    fn switch(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.current = i;
        self.set_page(Page::Docs, cx);
        self.search_note.clear();
        let Some(p) = self.projects.get(i) else { return };
        let root = p.root.clone();
        window.set_window_title(&format!("{} – TupinIDE", p.name));
        self.studio.update(cx, |s, cx| s.set_root(root, cx));
        self.focus_center(window, cx);
        self.refresh(window, cx);
        cx.notify();
    }

    fn close_project(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get(i) else { return };
        let dirty = p.tabs.iter().any(|t| t.read(cx).dirty);
        let (working, waiting) = self.studio.read(cx).counts(&p.root);
        let id = self.studio.entity_id();
        if (dirty || working + waiting > 0) && !self.warned(Some(id)) {
            let text = "O projeto tem alterações não salvas ou agentes ativos. Feche de novo para confirmar.";
            self.say(text, true, window, cx);
            return;
        }
        let root = self.projects.remove(i).root;
        self.studio.update(cx, |s, cx| s.close_root(&root, cx));
        if self.projects.is_empty() {
            self.current = 0;
            self.studio.update(cx, |s, cx| s.set_root(PathBuf::new(), cx));
        } else {
            let next = if self.current > i { self.current - 1 } else { self.current };
            self.switch(next.min(self.projects.len() - 1), window, cx);
        }
        self.remember(cx);
        cx.notify();
    }

    fn pick_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Abrir projeto".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = rx.await;
            let _ = this.update_in(cx, |w, window, cx| match result {
                Ok(Ok(Some(paths))) => {
                    for p in paths {
                        w.add_project(p, window, cx);
                    }
                    w.remember(cx);
                }
                Ok(Err(e)) => w.say(format!("Seletor de pastas indisponível: {e}"), true, window, cx),
                _ => {}
            });
        })
        .detach();
    }

    /// Relê árvore, git e arquivos abertos. Pedidos próximos são agrupados.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refreshing {
            self.refresh_again = true;
            return;
        }
        let Some(root) = self.project().map(|p| p.root.clone()) else { return };
        self.refreshing = true;
        let task_root = root.clone();
        let work = cx.background_spawn(async move {
            let status = git::status(&task_root);
            let lines = if status.is_some() { git::numstat(&task_root) } else { HashMap::new() };
            (status, lines, git::toplevel(&task_root).unwrap_or(task_root))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (status, lines, top) = work.await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Some(p) = w.projects.iter_mut().find(|p| p.root == root) {
                    p.git = status;
                    p.git_root = top;
                    p.lines = lines;
                    rebuild_tree(p);
                    for t in p.tabs.clone() {
                        t.update(cx, |t, cx| t.reload(window, cx));
                        if let Some(d) = t.read(cx).diff.clone() {
                            let path = d.read(cx).file.path.clone();
                            let file = p.git.iter().flat_map(|g| &g.files).find(|f| f.path == path).cloned();
                            d.update(cx, |d, cx| d.sync(file, cx));
                        }
                    }
                }
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_millis(700)).await;
            let _ = this.update_in(cx, |w, window, cx| {
                w.refreshing = false;
                if std::mem::take(&mut w.refresh_again) {
                    w.refresh(window, cx);
                }
            });
        })
        .detach();
    }

    // ---- abas ------------------------------------------------------------------------

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // abre no projeto a que o arquivo pertence; senão, no atual
        let owner = (0..self.projects.len())
            .filter(|i| path.starts_with(&self.projects[*i].root))
            .max_by_key(|i| (self.projects[*i].root.components().count(), *i == self.current))
            .unwrap_or(self.current);
        if owner != self.current {
            self.switch(owner, window, cx);
        }
        self.set_page(Page::Docs, cx);
        let Some(p) = self.projects.get_mut(self.current) else { return };
        if let Some(i) = p.tabs.iter().position(|t| t.read(cx).path.as_ref() == Some(&path)) {
            p.active = i;
            self.after_tab(window, cx);
            return;
        }
        let mut error = None;
        let view = path.clone();
        let doc = cx.new(|cx| {
            Doc::open(view, window, cx).unwrap_or_else(|e| {
                error = Some(e);
                Doc::view(None, window, cx)
            })
        });
        if let Some(e) = error {
            self.say(format!("{}: {e:#}", folder(&path)), true, window, cx);
            return;
        }
        self.add_tab(doc, window, cx);
        self.attach_server(window, cx);
        self.remember(cx);
    }

    fn add_tab(&mut self, doc: Entity<Doc>, window: &mut Window, cx: &mut Context<Self>) {
        let sub = cx.subscribe_in(&doc, window, Self::on_doc);
        let obs = cx.observe(&doc, |_, _, cx| cx.notify());
        let Some(p) = self.projects.get_mut(self.current) else { return };
        p._subs.extend([sub, obs]);
        let at = (p.active + 1).min(p.tabs.len());
        p.tabs.insert(at, doc);
        p.active = at;
        self.after_tab(window, cx);
    }

    fn after_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_page(Page::Docs, cx);
        let file = self.doc().and_then(|d| d.read(cx).path.clone());
        self.studio.update(cx, |s, cx| {
            s.current_file = file;
            cx.notify();
        });
        self.focus_center(window, cx);
        cx.notify();
    }

    /// Troca a página do centro; o player só trabalha enquanto aparece.
    fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            self.player.update(cx, |p, cx| p.show(page == Page::Music, cx));
        }
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.music_tab |= page == Page::Music;
        self.set_page(page, cx);
        self.focus_center(window, cx);
        cx.notify();
    }

    /// Abre o escritório numa janela própria, ou traz a que já existe.
    fn open_office(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.office
            && w.update(cx, |_, window, _| window.activate_window()).is_ok()
        {
            return;
        }
        let studio = self.studio.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1260.), px(764.)), cx)),
            window_min_size: Some(size(px(560.), px(370.))),
            titlebar: Some(TitlebarOptions { title: Some("Escritório – TupinIDE".into()), ..Default::default() }),
            app_id: Some("tupinide".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| OfficeWindow::new(studio, window, cx));
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        });
        let me = cx.weak_entity();
        cx.spawn_in(window, async move |_, cx| {
            let handle = match opened.await {
                Ok(h) => h,
                Err(e) => {
                    let _ = me.update_in(cx, |w, window, cx| w.say(format!("Escritório: {e}"), true, window, cx));
                    return;
                }
            };
            let _ = me.update(cx, |w, cx| {
                w.office = Some(handle.into());
                w.studio.update(cx, |s, cx| {
                    s.office_open = true;
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Chamado quando qualquer janela fecha.
    fn office_closed(&mut self, cx: &mut Context<Self>) {
        let alive = self.office.is_some_and(|o| cx.windows().iter().any(|w| w.window_id() == o.window_id()));
        if self.office.is_some() && !alive {
            self.office = None;
            self.studio.update(cx, |s, cx| {
                s.office_open = false;
                cx.notify();
            });
        }
    }

    fn focus_center(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.doc().cloned().filter(|_| self.page == Page::Docs) {
            Some(d) => d.update(cx, |d, cx| d.focus(window, cx)),
            None => window.focus(&self.focus, cx),
        }
    }

    fn close_tab(&mut self, i: usize, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.project().and_then(|p| p.tabs.get(i)).cloned() else { return };
        if doc.read(cx).dirty && !force && !self.warned(Some(doc.entity_id())) {
            self.say("Alterações não salvas. Feche de novo para descartar.", true, window, cx);
            return;
        }
        let p = &mut self.projects[self.current];
        p.tabs.remove(i);
        if p.active > i || p.active >= p.tabs.len() {
            p.active = p.active.saturating_sub(1);
        }
        self.after_tab(window, cx);
        self.remember(cx);
    }

    fn cycle(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.projects.get_mut(self.current)
            && !p.tabs.is_empty()
        {
            p.active = (p.active as isize + by).rem_euclid(p.tabs.len() as isize) as usize;
            self.after_tab(window, cx);
        }
    }

    fn on_doc(&mut self, doc: &Entity<Doc>, e: &DocEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            DocEvent::Close { force } => {
                let i = self.project().and_then(|p| p.tabs.iter().position(|t| t == doc));
                if let Some(i) = i {
                    self.close_tab(i, *force, window, cx);
                }
            }
            DocEvent::Open(name) => {
                if let Some(p) = self.project() {
                    let path = p.root.join(name);
                    self.open_file(path, window, cx);
                }
            }
            DocEvent::Goto(path, line, col) => {
                self.open_file(path.clone(), window, cx);
                if let Some(d) = self.doc().cloned().filter(|d| d.read(cx).path.as_ref() == Some(path)) {
                    d.update(cx, |d, cx| d.goto(*line, *col, window, cx));
                }
            }
            DocEvent::Stage(path, on) => {
                let (path, on) = (path.clone(), *on);
                self.git_do(window, cx, move |top| if on { git::stage(top, &path) } else { git::unstage(top, &path) });
            }
            DocEvent::NextTab => self.cycle(1, window, cx),
            DocEvent::PrevTab => self.cycle(-1, window, cx),
            DocEvent::Message { text, error } => self.say(text.clone(), *error, window, cx),
            DocEvent::Saved => {
                if doc.read(cx).path.as_ref() == Some(&Config::path()) {
                    self.reload_config(window, cx);
                }
                self.refresh(window, cx);
            }
        }
    }

    // ---- LSP ---------------------------------------------------------------------------

    fn attach_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !config(cx).lsp.enabled {
            return;
        }
        let Some(doc) = self.doc().cloned() else { return };
        let id = doc.read(cx).lang.id;
        let p = &mut self.projects[self.current];
        if doc.read(cx).path.is_none() || p.dead.contains(id) {
            return;
        }
        if let Some(s) = p.servers.get(id) {
            if s.ready {
                let client = s.client.clone();
                doc.update(cx, |d, cx| d.attach(client, cx));
            }
            return;
        }
        let Some(cmd) = lang::server_command(id, config(cx)) else { return };
        let (tx, root) = (self.lsp_tx.clone(), p.root.clone());
        match lsp::Client::start(&cmd, &p.root, move |e| drop(tx.unbounded_send((root.clone(), id, e)))) {
            Ok(client) => {
                p.servers.insert(id, Server { client, ready: false });
            }
            Err(e) => {
                p.dead.insert(id);
                self.say(format!("{}: {e}", cmd[0]), true, window, cx);
            }
        }
    }

    fn on_server(&mut self, (root, id, e): ServerEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.iter_mut().find(|p| p.root == root) else { return };
        match e {
            lsp::Event::Ready => {
                let Some(s) = p.servers.get_mut(id) else { return };
                s.ready = true;
                let client = s.client.clone();
                for t in p.tabs.iter().filter(|t| t.read(cx).lang.id == id).cloned().collect::<Vec<_>>() {
                    t.update(cx, |t, cx| t.attach(client.clone(), cx));
                }
            }
            lsp::Event::Diagnostics(file, list) => {
                if let Some(t) = p.tabs.iter().find(|t| t.read(cx).path.as_ref() == Some(&file)).cloned() {
                    t.update(cx, |t, cx| t.set_diagnostics(list, cx));
                }
            }
            lsp::Event::Exited => {
                // pode ter sido desligado de propósito
                if p.servers.remove(id).is_none() {
                    return;
                }
                p.dead.insert(id);
                for t in p.tabs.iter().filter(|t| t.read(cx).lang.id == id).cloned().collect::<Vec<_>>() {
                    t.update(cx, |t, cx| t.detach(cx));
                }
                self.say(format!("O servidor de linguagem ({id}) encerrou."), true, window, cx);
            }
        }
        cx.notify();
    }

    fn restart_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for p in &mut self.projects {
            p.servers.clear();
            p.dead.clear();
            for t in p.tabs.clone() {
                t.update(cx, |t, cx| t.detach(cx));
            }
        }
        self.attach_server(window, cx);
    }

    // ---- agentes -------------------------------------------------------------------------

    fn on_studio(&mut self, _: &Entity<Studio>, e: &StudioEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            StudioEvent::FilesChanged(root) => {
                if self.project().is_some_and(|p| p.root == *root) {
                    self.refresh(window, cx);
                }
            }
            StudioEvent::NeedsYou { root, title, what } => {
                // o projeto visível já mostra o pedido
                let here = self.project().is_some_and(|p| p.root == *root);
                if !here || !self.show_studio || !window.is_window_active() {
                    self.say(format!("{} · {title}: {what}", folder(root)), false, window, cx);
                }
            }
            StudioEvent::Finished { title, ok } => {
                if !window.is_window_active() {
                    let end = if *ok { "terminou" } else { "parou com erro" };
                    self.say(format!("{title}: {end}"), !ok, window, cx);
                }
            }
            StudioEvent::FocusProject(root) => {
                if let Some(i) = self.projects.iter().position(|p| p.root == *root) {
                    self.switch(i, window, cx);
                }
            }
            StudioEvent::OpenFile(f) => self.open_file(f.clone(), window, cx),
            StudioEvent::OpenOffice => self.open_office(window, cx),
            StudioEvent::ShowConversation => {
                self.set_studio(true, cx);
                window.activate_window();
            }
        }
    }

    // ---- terminal ------------------------------------------------------------------------

    fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.terminal_focused(window, cx);
        if self.show_terminal && focused {
            self.show_terminal = false;
            self.focus_center(window, cx);
        } else {
            self.open_terminal(false, window, cx);
        }
        cx.notify();
    }

    fn open_terminal(&mut self, new: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Terminal>> {
        self.show_terminal = true;
        let p = self.project()?;
        if new || p.terminals.is_empty() {
            let root = self.project()?.root.clone();
            let t = match Terminal::spawn(&root, cx) {
                Ok(t) => t,
                Err(e) => {
                    self.say(format!("Terminal: {e}"), true, window, cx);
                    return None;
                }
            };
            let sub = cx.subscribe_in(&t, window, |w, t, _: &TerminalEvent, window, cx| {
                for p in &mut w.projects {
                    p.terminals.retain(|x| x != t);
                    p.terminal = p.terminal.min(p.terminals.len().saturating_sub(1));
                }
                if w.project().is_some_and(|p| p.terminals.is_empty()) {
                    w.show_terminal = false;
                    w.focus_center(window, cx);
                }
                cx.notify();
            });
            let p = &mut self.projects[self.current];
            p._subs.push(sub);
            p.terminals.push(t);
            p.terminal = p.terminals.len() - 1;
        }
        let p = self.project()?;
        let t = p.terminals.get(p.terminal)?.clone();
        window.focus(&t.read(cx).focus.clone(), cx);
        cx.notify();
        Some(t)
    }

    fn terminal_focused(&self, window: &Window, cx: &App) -> bool {
        self.project().is_some_and(|p| p.terminals.iter().any(|t| t.read(cx).focus.is_focused(window)))
    }

    fn run_task(&mut self, t: TaskDef, window: &mut Window, cx: &mut Context<Self>) {
        // sempre num terminal novo: o atual pode estar ocupado com outro programa
        let Some(term) = self.open_terminal(true, window, cx) else { return };
        term.update(cx, |x, _| x.type_text(&t.command, !t.remote));
        if t.remote {
            self.say("O comando está no terminal. Confira e aperte Enter para executar.", false, window, cx);
        }
    }

    // ---- busca e git ------------------------------------------------------------------------

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search.read(cx).value().to_string();
        let Some(p) = self.projects.get_mut(self.current) else { return };
        self.search_run += 1;
        let run = self.search_run;
        if q.chars().count() < 2 {
            p.hits.clear();
            self.search_note.clear();
            cx.notify();
            return;
        }
        let root = p.root.clone();
        let r2 = root.clone();
        let timer = cx.background_executor().timer(Duration::from_millis(180));
        cx.spawn(async move |this, cx| {
            timer.await;
            // só a última digitação interessa
            if !this.read_with(cx, |w, _| w.search_run == run).unwrap_or(false) {
                return;
            }
            let found = cx.background_spawn(async move { project::search(&r2, &q, false, 500) }).await;
            let _ = this.update(cx, |w, cx| {
                if w.search_run != run {
                    return;
                }
                let hits = found.unwrap_or_default();
                w.search_note = match hits.len() {
                    0 => "Nada encontrado.".into(),
                    500 => "Mostrando os primeiros 500 resultados.".into(),
                    n => plural(n, "resultado"),
                };
                if let Some(p) = w.projects.iter_mut().find(|p| p.root == root) {
                    p.hits = hits;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn git_do(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static,
    ) {
        let Some(top) = self.project().map(|p| p.git_root.clone()) else { return };
        let work = cx.background_spawn(async move { f(&top) });
        cx.spawn_in(window, async move |this, cx| {
            let r = work.await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Err(e) = r {
                    w.say(format!("git: {e}"), true, window, cx);
                }
                w.refresh(window, cx);
            });
        })
        .detach();
    }

    fn do_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.commit.read(cx).value().trim().to_string();
        let staged = self.project().and_then(|p| p.git.as_ref()).is_some_and(|g| g.files.iter().any(|f| f.staged()));
        if message.is_empty() || !staged {
            let why = if staged { "Escreva a mensagem do commit." } else { "Prepare ao menos um arquivo." };
            self.say(why, true, window, cx);
            return;
        }
        let Some(top) = self.project().map(|p| p.git_root.clone()) else { return };
        let work = cx.background_spawn(async move { git::commit(&top, &message) });
        cx.spawn_in(window, async move |this, cx| {
            let r = work.await;
            let _ = this.update_in(cx, |w, window, cx| {
                match r {
                    Ok(()) => w.commit.update(cx, |c, cx| c.set_value("", window, cx)),
                    // mantém a mensagem para tentar de novo
                    Err(e) => w.say(format!("git: {e}"), true, window, cx),
                }
                w.refresh(window, cx);
            });
        })
        .detach();
    }

    fn open_diff(&mut self, f: FileStatus, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.projects.get_mut(self.current) else { return };
        let same = |t: &Entity<Doc>| t.read(cx).diff.as_ref().is_some_and(|d| d.read(cx).file.path == f.path);
        if let Some(i) = p.tabs.iter().position(same) {
            p.active = i;
            self.after_tab(window, cx);
            return;
        }
        let top = p.git_root.clone();
        let view = cx.new(|cx| DiffView::new(top, f, cx));
        let doc = cx.new(|cx| Doc::view(Some(view), window, cx));
        self.add_tab(doc, window, cx);
    }

    // ---- configuração --------------------------------------------------------------------------

    fn configure(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Config)) {
        if let Err(e) = theme::change(cx, f) {
            self.say(format!("Não foi possível gravar a configuração: {e}"), true, window, cx);
        }
        self.apply_config(window, cx);
    }

    fn apply_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docs: Vec<_> = self.projects.iter().flat_map(|p| p.tabs.clone()).collect();
        for d in docs {
            d.update(cx, |d, cx| d.apply_config(window, cx));
        }
        self.leader = None;
        cx.refresh_windows();
    }

    fn reload_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match Config::load() {
            Ok(c) => {
                let lsp = config(cx).lsp != c.lsp;
                cx.set_global(theme::Settings(c));
                theme::apply(cx);
                self.apply_config(window, cx);
                if lsp {
                    self.restart_servers(window, cx);
                }
            }
            Err(e) => self.say(format!("Configuração inválida: {e:#}"), true, window, cx),
        }
    }

    fn toggle(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Config) -> bool) {
        let mut on = false;
        self.configure(window, cx, |c| on = f(c));
        self.say(format!("{what}: {}", if on { "ligado" } else { "desligado" }), false, window, cx);
    }

    // ---- comandos e teclas ------------------------------------------------------------------------

    fn open_picker(&mut self, picker: Entity<Picker>, window: &mut Window, cx: &mut Context<Self>) {
        let sub = cx.subscribe_in(&picker, window, |w, _, e: &PickerEvent, window, cx| match e {
            PickerEvent::Dismissed => w.close_picker(true, window, cx),
            PickerEvent::Preview(Pick::Theme(id)) => w.preview_theme(id, cx),
            PickerEvent::Preview(_) => {}
            PickerEvent::Picked(pick) => {
                let pick = pick.clone();
                w.close_picker(false, window, cx);
                match pick {
                    Pick::File(f) => w.open_file(f, window, cx),
                    Pick::New(f) => {
                        if let Some(path) = w.project().map(|p| p.root.join(f)) {
                            w.open_file(path, window, cx);
                        }
                    }
                    Pick::Command(c) => w.run(c, window, cx),
                    Pick::Tab(i) => {
                        if let Some(p) = w.projects.get_mut(w.current) {
                            p.active = i;
                        }
                        w.after_tab(window, cx);
                    }
                    Pick::Theme(id) => w.configure(window, cx, |c| c.ui.theme = id.into()),
                }
            }
        });
        self.picker = Some((picker, sub));
        cx.notify();
    }

    fn preview_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = config(cx).ui.theme.clone();
        self.theme_before.get_or_insert(before);
        cx.global_mut::<theme::Settings>().0.ui.theme = id.into();
        theme::apply(cx);
    }

    fn close_picker(&mut self, cancelled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.picker = None;
        if let Some(before) = self.theme_before.take()
            && cancelled
        {
            cx.global_mut::<theme::Settings>().0.ui.theme = before;
            theme::apply(cx);
        }
        self.focus_center(window, cx);
        cx.notify();
    }

    fn show_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let same = self.side == Some(side);
        self.side = if same && side != Side::Search { None } else { Some(side) };
        match self.side {
            Some(Side::Search) => self.search.update(cx, |s, cx| s.focus(window, cx)),
            None => self.focus_center(window, cx),
            _ => {}
        }
        cx.notify();
    }

    pub fn run(&mut self, c: Command, window: &mut Window, cx: &mut Context<Self>) {
        match c {
            Command::FindFile => {
                if let Some(root) = self.project().map(|p| p.root.clone()) {
                    let p = cx.new(|cx| Picker::files(root, window, cx));
                    self.open_picker(p, window, cx);
                }
            }
            Command::Palette => {
                let p = cx.new(|cx| Picker::commands(window, cx));
                self.open_picker(p, window, cx);
            }
            Command::Buffers => {
                let Some(p) = self.project() else { return };
                let list = p
                    .tabs
                    .iter()
                    .map(|t| {
                        let t = t.read(cx);
                        let dir = t.path.as_ref().and_then(|f| f.parent()).map(|d| {
                            d.strip_prefix(&p.root).unwrap_or(d).display().to_string()
                        });
                        (t.title.clone(), dir.unwrap_or_default())
                    })
                    .collect();
                let p = cx.new(|cx| Picker::tabs(list, window, cx));
                self.open_picker(p, window, cx);
            }
            Command::Theme => {
                let p = cx.new(|cx| Picker::themes(window, cx));
                self.open_picker(p, window, cx);
            }
            Command::SearchProject => self.show_side(Side::Search, window, cx),
            Command::Explorer => self.show_side(Side::Explorer, window, cx),
            Command::Git => self.show_side(Side::Git, window, cx),
            Command::Tasks => self.show_side(Side::Tasks, window, cx),
            Command::Terminal => self.toggle_terminal(window, cx),
            Command::NewTerminal => drop(self.open_terminal(true, window, cx)),
            Command::Studio => {
                self.set_studio(!self.show_studio, cx);
                if self.show_studio {
                    self.studio.update(cx, |s, cx| s.focus_input(window, cx));
                } else {
                    self.focus_center(window, cx);
                }
            }
            Command::NewAgent => {
                self.set_studio(true, cx);
                self.studio.update(cx, |s, cx| s.new_session(window, cx));
            }
            Command::Office => self.open_office(window, cx),
            Command::Music => {
                let to = if self.page == Page::Music { Page::Docs } else { Page::Music };
                self.go(to, window, cx);
            }
            Command::PlayPause => self.player.read(cx).send(Cmd::PlayPause),
            Command::NextTrack => self.player.read(cx).send(Cmd::Next),
            Command::PrevTrack => self.player.read(cx).send(Cmd::Previous),
            Command::StopAgent => self.studio.update(cx, |s, cx| s.stop(cx)),
            Command::Save => {
                if let Some(d) = self.doc().cloned() {
                    d.update(cx, |d, cx| d.save(window, cx));
                }
            }
            Command::Format => {
                if let Some(d) = self.doc().cloned() {
                    d.update(cx, |d, cx| d.format(false, window, cx));
                }
            }
            Command::CloseTab if self.page != Page::Docs => {
                self.music_tab &= self.page != Page::Music;
                self.go(Page::Docs, window, cx);
            }
            Command::CloseTab => {
                if let Some(i) = self.project().map(|p| p.active) {
                    self.close_tab(i, false, window, cx);
                }
            }
            Command::NextTab => self.cycle(1, window, cx),
            Command::PrevTab => self.cycle(-1, window, cx),
            Command::AddProject => self.pick_project(window, cx),
            Command::NextProject | Command::PrevProject => {
                let n = self.projects.len();
                if n > 1 {
                    let by = if c == Command::NextProject { 1 } else { n - 1 };
                    self.switch((self.current + by) % n, window, cx);
                }
            }
            Command::CloseProject => self.close_project(self.current, window, cx),
            Command::ToggleVim => self.toggle("Vim", window, cx, |c| flip(&mut c.editor.vim)),
            Command::ToggleAutocomplete => {
                self.toggle("Autocomplete", window, cx, |c| flip(&mut c.editor.autocomplete))
            }
            Command::ToggleAi => self.toggle_ai(window, cx),
            Command::ToggleLigatures => self.toggle("Ligatures", window, cx, |c| flip(&mut c.editor.ligatures)),
            Command::ToggleWrap => self.toggle("Quebra de linha", window, cx, |c| flip(&mut c.editor.soft_wrap)),
            Command::FontUp | Command::FontDown => {
                let by = if c == Command::FontUp { 1. } else { -1. };
                self.configure(window, cx, |c| c.editor.font_size = (c.editor.font_size + by).clamp(8., 48.));
            }
            Command::Settings => {
                let to = if self.page == Page::Settings { Page::Docs } else { Page::Settings };
                self.go(to, window, cx);
            }
            Command::OpenConfig => self.open_config(window, cx),
        }
    }

    fn toggle_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle("Completion por IA", window, cx, |c| flip(&mut c.ai.completion.enabled));
        let c = &config(cx).ai.completion;
        let missing = c.model.is_empty()
            || (!completion::is_local(&c.base_url) && std::env::var_os(&c.api_key_env).is_none());
        if c.enabled && missing {
            let text = format!("Falta configurar [ai.completion]: model e a variável {}.", c.api_key_env);
            self.say(text, true, window, cx);
        }
    }

    fn open_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = Config::path();
        if !path.exists()
            && let Err(e) = config(cx).save()
        {
            self.say(format!("{e}"), true, window, cx);
            return;
        }
        if self.projects.is_empty()
            && let Some(dir) = path.parent()
        {
            self.add_project(dir.into(), window, cx);
        }
        self.open_file(path, window, cx);
    }

    fn set_studio(&mut self, on: bool, cx: &mut Context<Self>) {
        self.show_studio = on;
        self.studio.update(cx, |s, _| s.visible = on);
        cx.notify();
    }

    /// Primeira parada de toda tecla. Devolve `true` se consumiu.
    fn key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some((p, _)) = &self.picker {
            return p.clone().update(cx, |p, cx| p.key(k, cx));
        }
        if let Some(mut keys) = self.leader.take() {
            cx.notify();
            if k.key == "escape" {
                return true;
            }
            keys.push_str(k.key_char.as_deref().unwrap_or(&k.key));
            match commands::leader(&keys) {
                Leader::Run(c) => self.run(c, window, cx),
                Leader::More(_) => self.leader = Some(keys),
                Leader::None => {}
            }
            return true;
        }
        let in_terminal = self.terminal_focused(window, cx);
        if let Some(c) = commands::from_key(k, in_terminal) {
            self.run(c, window, cx);
            return true;
        }
        if self.page == Page::Music && self.focus.is_focused(window) && !k.modifiers.modified() {
            let player = self.player.read(cx);
            match k.key.as_str() {
                "space" => player.send(Cmd::PlayPause),
                "left" => player.nudge(-5),
                "right" => player.nudge(5),
                _ => return false,
            }
            return true;
        }
        let diff = self.doc().filter(|_| self.page == Page::Docs).and_then(|d| d.read(cx).diff.clone());
        if let Some(d) = diff.filter(|d| d.read(cx).is_focused(window))
            && d.update(cx, |d, cx| d.key(k, cx))
        {
            return true;
        }
        if in_terminal || self.page == Page::Settings || !config(cx).editor.vim {
            return false;
        }
        let Some(d) = self.doc().cloned().filter(|d| d.read(cx).is_focused(window, cx)) else {
            // sem arquivo aberto, o leader ainda funciona
            if self.focus.is_focused(window) && is_space(k) {
                self.leader = Some(String::new());
                cx.notify();
                return true;
            }
            return false;
        };
        if is_space(k) && d.read(cx).accepts_leader() {
            self.leader = Some(String::new());
            cx.notify();
            return true;
        }
        d.update(cx, |d, cx| d.vim_key(k, window, cx))
    }
}

fn is_space(k: &Keystroke) -> bool {
    k.key == "space" && !k.modifiers.modified()
}

fn flip(b: &mut bool) -> bool {
    *b = !*b;
    *b
}

fn rebuild_tree(p: &mut Project) {
    fn walk(dir: &Path, depth: usize, open: &BTreeSet<PathBuf>, out: &mut Vec<TreeRow>) {
        for entry in project::list(dir) {
            let is_open = entry.dir && open.contains(&entry.path);
            let path = entry.path.clone();
            out.push(TreeRow { entry, depth, open: is_open });
            if is_open {
                walk(&path, depth + 1, open, out);
            }
        }
    }
    let mut out = vec![];
    walk(&p.root, 0, &p.open_dirs, &mut out);
    p.tree = out;
}

#[cfg(test)]
impl Workspace {
    pub fn show_diff(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let f = self.project().and_then(|p| p.git.as_ref()).map(|g| g.files[i].clone()).unwrap();
        self.open_diff(f, window, cx);
    }
    pub fn changes(&self) -> usize {
        self.project().and_then(|p| p.git.as_ref()).map_or(0, |g| g.files.len())
    }
    pub fn active_doc(&self) -> Option<&Entity<Doc>> {
        self.doc()
    }
    pub fn active_text(&self, cx: &App) -> Option<String> {
        Some(self.doc()?.read(cx).state.read(cx).text().to_string())
    }
    pub fn picker_ready(&self, cx: &App) -> bool {
        self.picker.as_ref().is_some_and(|p| p.0.read(cx).ready())
    }
    pub fn player(&self) -> Entity<Player> {
        self.player.clone()
    }
    pub fn studio(&self) -> Entity<Studio> {
        self.studio.clone()
    }
}

// ---- desenho ---------------------------------------------------------------------------------------

impl Workspace {
    fn title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let back = hex(frame(p));
        let studio = self.studio.read(cx);
        let tabs: Vec<_> = self
            .projects
            .iter()
            .enumerate()
            .map(|(i, pr)| {
                let on = i == self.current;
                let (working, waiting) = studio.counts(&pr.root);
                let dirty = pr.tabs.iter().any(|t| t.read(cx).dirty);
                let tone = project_color(&pr.name, p);
                div()
                    .id(("project", i))
                    .group("project")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .pl(px(5.))
                    .pr_2()
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .when(on, |s| s.bg(hex(p.fg).opacity(0.09)))
                    .when(!on, |s| s.text_color(hex(p.muted)).hover(|s| s.text_color(hex(p.fg)).bg(hex(p.fg).opacity(0.05))))
                    .child(
                        div()
                            .size(px(19.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(linear_gradient(
                                145.,
                                linear_color_stop(hex(mix(tone, 0xffffff, 0.18)), 0.),
                                linear_color_stop(hex(mix(tone, 0x000000, 0.22)), 1.),
                            ))
                            .text_color(hex(if p.dark { mix(p.panel, 0x000000, 0.3) } else { 0xffffff }))
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .child(pr.name.chars().next().unwrap_or('?').to_uppercase().to_string()),
                    )
                    .child(pr.name.clone())
                    .when(dirty, |s| s.child(glyph(icon::DOT, hex(p.yellow), cx).text_size(px(8.))))
                    .when(working > 0, |s| {
                        s.child(glyph(icon::ROBOT, hex(p.yellow), cx).text_size(px(12.)).child(working.to_string()).flex().gap_1())
                    })
                    .when(waiting > 0, |s| {
                        s.child(
                            div()
                                .px_1p5()
                                .rounded(px(4.))
                                .bg(hex(p.accent))
                                .text_color(hex(p.bg))
                                .text_size(px(11.))
                                .child(format!("{waiting} à espera")),
                        )
                    })
                    .child(
                        div()
                            .id(("close-project", i))
                            .font_family(mono(cx))
                            .text_size(px(12.))
                            .text_color(hex(p.muted))
                            .opacity(0.)
                            .group_hover("project", |s| s.opacity(1.))
                            .hover(|s| s.text_color(hex(p.red)))
                            .child(icon::CLOSE)
                            .on_click(cx.listener(move |w, _, window, cx| {
                                cx.stop_propagation();
                                w.close_project(i, window, cx);
                            })),
                    )
                    .on_click(cx.listener(move |w, _, window, cx| {
                        w.switch(i, window, cx);
                        w.remember(cx);
                    }))
            })
            .collect();
        let tone = self.project().map_or(p.accent, |pr| project_color(&pr.name, p));
        let view = |id: &'static str, g: &'static str, tip: &'static str, on: bool, c: Command| {
            icon_button(id, g, tip, cx)
                .when(on, |s| s.text_color(hex(p.fg)))
                .on_click(cx.listener(move |w, _, window, cx| w.run(c, window, cx)))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(42.))
            .px_2()
            .gap_3()
            // o brilho à esquerda diz em que projeto você está
            .bg(linear_gradient(90., linear_color_stop(hex(tone).opacity(if p.dark { 0.2 } else { 0.26 }), 0.), linear_color_stop(hex(tone).opacity(0.), 0.5)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(div().id("projects").flex().min_w_0().gap_1().overflow_x_scroll().children(tabs))
                    .child(
                        icon_button("add-project", icon::ADD, "Adicionar projeto (Ctrl+O)", cx)
                            .on_click(cx.listener(|w, _, window, cx| w.pick_project(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("open-palette")
                    .flex()
                    .items_center()
                    .gap_2()
                    .w(px(330.))
                    .min_w(px(150.))
                    .h(px(28.))
                    .px_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(hex(p.border))
                    .bg(back)
                    .text_size(px(12.))
                    .text_color(hex(p.muted))
                    .cursor_pointer()
                    .hover(|s| s.text_color(hex(p.fg)).border_color(hex(mix(p.border, p.accent, 0.5))))
                    .child(glyph(icon::SEARCH, hex(p.muted), cx))
                    .child(div().flex_1().min_w_0().truncate().child("Abrir arquivo"))
                    .child(keycap(Command::FindFile.shortcut(), cx))
                    .on_click(cx.listener(|w, _, window, cx| w.run(Command::FindFile, window, cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .child(view("view-side", icon::SIDEBAR, "Explorer (Ctrl+B)", self.side.is_some(), Command::Explorer))
                    .child(view("view-bottom", icon::BOTTOM, "Terminal (Ctrl+`)", self.show_terminal, Command::Terminal))
                    .child(view("view-right", icon::RIGHTBAR, "Agentes (Ctrl+Shift+A)", self.show_studio, Command::Studio)),
            )
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let changes = self.project().and_then(|p| p.git.as_ref()).map_or(0, |g| g.files.len());
        let item = |id: &'static str, g: &'static str, tip: &'static str, on: bool, c: Command| {
            icon_button(id, g, tip, cx)
                .size(px(36.))
                .rounded(px(9.))
                .text_size(px(18.))
                .relative()
                .when(on, |s| {
                    s.text_color(hex(p.accent)).bg(hex(p.accent).opacity(0.14)).child(
                        div().absolute().left(px(-5.)).top(px(10.)).w(px(3.)).h(px(16.)).rounded_full().bg(hex(p.accent)),
                    )
                })
                .on_click(cx.listener(move |w, _, window, cx| w.run(c, window, cx)))
        };
        let side = |s| self.side == Some(s);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap_1()
            .w(px(48.))
            .pb_1()
            .child(item("files", icon::FILES, "Explorer (Ctrl+B)", side(Side::Explorer), Command::Explorer))
            .child(item("search", icon::SEARCH, "Buscar no projeto (Ctrl+Shift+F)", side(Side::Search), Command::SearchProject))
            .child(
                item("git", icon::GIT, "Controle de versão (Ctrl+Shift+G)", side(Side::Git), Command::Git).when(
                    changes > 0,
                    |s| {
                        s.child(
                            div()
                                .absolute()
                                .right(px(1.))
                                .bottom(px(1.))
                                .px_1()
                                .rounded(px(5.))
                                .bg(hex(p.accent))
                                .text_color(hex(p.bg))
                                .text_size(px(9.))
                                .child(if changes > 99 { "99+".into() } else { changes.to_string() }),
                        )
                    },
                ),
            )
            .child(item("tasks", icon::TASKS, "Tarefas (Ctrl+Shift+T)", side(Side::Tasks), Command::Tasks))
            .child(div().flex_1())
            .child(item("terminal-toggle", icon::TERMINAL, "Terminal (Ctrl+`)", self.show_terminal, Command::Terminal))
            .child(item("music", icon::MUSIC, "Música (Ctrl+Shift+M)", self.page == Page::Music, Command::Music))
            .child(item("office", icon::OFFICE, "Escritório dos agentes (Ctrl+Shift+O)", self.office.is_some(), Command::Office))
            .child(item("studio-toggle", icon::ROBOT, "Agentes (Ctrl+Shift+A)", self.show_studio, Command::Studio))
            .child(item("settings-toggle", icon::GEAR, "Configurações (Ctrl+,)", self.page == Page::Settings, Command::Settings))
    }

    fn panel(&self, title: &'static str, cx: &App) -> Div {
        self.panel_with(title, None, cx)
    }

    /// Painel lateral, com algo à direita do título.
    fn panel_with(&self, title: &'static str, extra: Option<AnyElement>, cx: &App) -> Div {
        div().flex().flex_col().size_full().child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(40.))
                .pl_3()
                .pr_2()
                .child(heading(title, cx).text_size(px(13.)).text_color(hex(palette(cx).fg)).flex_1().min_w_0().truncate())
                .children(extra),
        )
    }

    fn explorer(&self, pr: &Project, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let n = pr.tree.len();
        let kinds = div()
            .flex()
            .flex_none()
            .gap_1()
            .children(pr.kinds.iter().take(2).map(|k| badge(k.label(), hex(p.accent))))
            .into_any_element();
        self.panel_with("Arquivos", Some(kinds), cx)
            .child(
                uniform_list(
                    ("tree", self.current),
                    n,
                    cx.processor(|w, range: std::ops::Range<usize>, _, cx| {
                        let p = palette(cx);
                        let Some(pr) = w.project() else { return vec![] };
                        let current = pr.doc().and_then(|d| d.read(cx).path.clone());
                        range
                            .filter_map(|i| {
                                let t = pr.tree.get(i)?;
                                let path = t.entry.path.clone();
                                let mark = git_mark(pr, &t.entry, p);
                                let (g, c) = match (t.entry.dir, t.open) {
                                    (true, true) => (icon::FOLDER_OPEN, hex(p.blue)),
                                    (true, false) => (icon::FOLDER, hex(p.blue)),
                                    _ => file_icon(&path, cx),
                                };
                                let dir = t.entry.dir;
                                Some(
                                    row(i, current.as_ref() == Some(&path), cx)
                                        .relative()
                                        .h(px(25.))
                                        .pl(px(8. + 14. * t.depth as f32))
                                        .children((1..=t.depth).map(|d| {
                                            div()
                                                .absolute()
                                                .left(px(13. + 14. * (d - 1) as f32))
                                                .top_0()
                                                .w(px(1.))
                                                .h_full()
                                                .bg(hex(p.border).opacity(0.8))
                                        }))
                                        .child(
                                            glyph(
                                                if !dir { " " } else if t.open { icon::DOWN } else { icon::RIGHT },
                                                hex(p.comment),
                                                cx,
                                            )
                                            .w(px(10.))
                                            .text_size(px(11.)),
                                        )
                                        .child(glyph(g, c, cx).w(px(16.)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .when_some(mark, |s, (_, c)| s.text_color(hex(c)))
                                                .child(t.entry.name.clone()),
                                        )
                                        .when_some(mark.filter(|_| !dir), |s, (l, c)| {
                                            s.child(glyph_text(l.to_string(), hex(c), cx))
                                        })
                                        .on_click(cx.listener(move |w, _, window, cx| {
                                            if !dir {
                                                w.open_file(path.clone(), window, cx);
                                            } else if let Some(p) = w.projects.get_mut(w.current) {
                                                if !p.open_dirs.remove(&path) {
                                                    p.open_dirs.insert(path.clone());
                                                }
                                                rebuild_tree(p);
                                                cx.notify();
                                            }
                                        })),
                                )
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0()
                .px(px(6.)),
            )
            .into_any_element()
    }

    fn search_panel(&self, pr: &Project, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let n = pr.hits.len();
        self.panel("Buscar", cx)
            .child(div().flex_none().px_2().child(Input::new(&self.search).small()))
            .child(div().flex_none().px_3().py_2().text_size(px(12.)).text_color(hex(p.muted)).child(self.search_note.clone()))
            .child(
                uniform_list(
                    "hits",
                    n,
                    cx.processor(|w, range: std::ops::Range<usize>, _, cx| {
                        let p = palette(cx);
                        let Some(pr) = w.project() else { return vec![] };
                        range
                            .filter_map(|i| {
                                let h = pr.hits.get(i)?;
                                let path = pr.root.join(&h.path);
                                let (line, col) = (h.line as u32, 0);
                                let hl = HighlightStyle {
                                    color: Some(hex(p.accent)),
                                    font_weight: Some(FontWeight::BOLD),
                                    ..Default::default()
                                };
                                Some(
                                    div()
                                        .id(i)
                                        .flex()
                                        .flex_col()
                                        .justify_center()
                                        .h(px(44.))
                                        .w_full()
                                        .px_2()
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(hex(p.raised)))
                                        .child(
                                            div().truncate().font_family(mono(cx)).text_size(px(12.)).child(
                                                StyledText::new(h.text.clone()).with_highlights([(h.start..h.end, hl)]),
                                            ),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(hex(p.muted))
                                                .child(format!("{}:{}", h.path.display(), h.line + 1)),
                                        )
                                        .on_click(cx.listener(move |w, _, window, cx| {
                                            w.open_file(path.clone(), window, cx);
                                            if let Some(d) = w.doc().cloned() {
                                                d.update(cx, |d, cx| d.goto(line, col, window, cx));
                                            }
                                        })),
                                )
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }

    fn git_panel(&self, pr: &Project, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let Some(g) = &pr.git else {
            return self
                .panel("Controle de versão", cx)
                .child(div().px_3().text_size(px(13.)).text_color(hex(p.muted)).child("Esta pasta não é um repositório git."))
                .into_any_element();
        };
        let now = self.doc().filter(|_| self.page == Page::Docs).and_then(|d| d.read(cx).diff.as_ref().map(|d| d.read(cx).file.path.clone()));
        let line = |n: usize, f: &FileStatus, staged: bool, cx: &mut Context<Self>| {
            let (file, act) = (f.clone(), f.path.clone());
            let letter = if staged { f.index } else { f.letter() };
            let tone = hex(letter_color(letter, p));
            let (g, c) = file_icon(&f.path, cx);
            let (added, removed) = pr.lines.get(&f.path).copied().unwrap_or_default();
            row((if staged { "staged" } else { "change" }, n), now.as_ref() == Some(&f.path), cx)
                .h(px(28.))
                .group("git-file")
                .child(glyph(g, c, cx).w(px(16.)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(letter == 'D', |s| s.line_through().text_color(hex(p.muted)))
                        .child(folder(&f.path)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(hex(p.muted))
                        .child(f.path.parent().map(|d| d.display().to_string()).unwrap_or_default()),
                )
                .child(diff::counts(added, removed, cx))
                .child(
                    icon_button(
                        (if staged { "unstage" } else { "stage" }, n),
                        if staged { icon::MINUS } else { icon::ADD },
                        if staged { "Retirar do commit" } else { "Preparar para o commit" },
                        cx,
                    )
                    .size(px(20.))
                    .on_click(cx.listener(move |w, _, window, cx| {
                        cx.stop_propagation();
                        let path = act.clone();
                        w.git_do(window, cx, move |top| {
                            if staged { git::unstage(top, &path) } else { git::stage(top, &path) }
                        });
                    })),
                )
                .child(
                    div()
                        .flex_none()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .bg(tone.opacity(0.16))
                        .child(glyph_text(letter.to_string(), tone, cx)),
                )
                .on_click(cx.listener(move |w, _, window, cx| w.open_diff(file.clone(), window, cx)))
        };
        let staged: Vec<_> = g.files.iter().filter(|f| f.staged()).collect();
        let changed: Vec<_> = g.files.iter().filter(|f| f.unstaged()).collect();
        let can = !staged.is_empty();
        let (ns, nc) = (staged.len(), changed.len());
        let all: Vec<PathBuf> = changed.iter().map(|f| f.path.clone()).collect();
        let staged: Vec<_> = staged.into_iter().take(300).enumerate().map(|(n, f)| line(n, f, true, cx)).collect();
        let changed: Vec<_> = changed.into_iter().take(300).enumerate().map(|(n, f)| line(n, f, false, cx)).collect();
        let section = |title: &'static str, n: usize| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(30.))
                .px_2()
                .child(heading(title, cx))
                .child(badge(n.to_string(), hex(p.muted)))
                .child(div().flex_1())
        };
        let mut sync = String::new();
        for (n, s) in [(g.ahead, "↑"), (g.behind, "↓")] {
            if n > 0 {
                sync.push_str(&format!(" {s}{n}"));
            }
        }
        let branch = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(22.))
            .rounded(px(6.))
            .bg(hex(p.magenta).opacity(0.14))
            .text_color(hex(p.magenta))
            .text_size(px(12.))
            .child(glyph(icon::BRANCH, hex(p.magenta), cx))
            .child(div().truncate().child(format!("{}{sync}", g.branch)))
            .into_any_element();
        self.panel_with("Controle de versão", Some(branch), cx)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap_2()
                    .px_3()
                    .pb_2()
                    .child(Input::new(&self.commit))
                    .child(
                        Button::new("commit")
                            .primary()
                            .w_full()
                            .label(if can { format!("Fazer commit de {}", plural(ns, "arquivo")) } else { "Fazer commit".into() })
                            .disabled(!can)
                            .on_click(cx.listener(|w, _, window, cx| w.do_commit(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("git-files")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(6.))
                    .when(ns > 0, |s| s.child(section("Preparados", ns)).children(staged))
                    .when(nc > 0, |s| {
                        s.child(section("Alterações", nc).child(
                            div()
                                .id("stage-all")
                                .px_1p5()
                                .rounded(px(4.))
                                .text_size(px(11.))
                                .text_color(hex(p.muted))
                                .cursor_pointer()
                                .hover(|s| s.bg(hex(p.raised)).text_color(hex(p.fg)))
                                .child("Preparar tudo")
                                .on_click(cx.listener(move |w, _, window, cx| {
                                    let all = all.clone();
                                    w.git_do(window, cx, move |top| git::stage_all(top, &all));
                                })),
                        ))
                        .children(changed)
                    })
                    .when(ns + nc == 0, |s| {
                        s.child(
                            div()
                                .pt(px(40.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .text_size(px(13.))
                                .text_color(hex(p.muted))
                                .child(glyph(icon::CHECK, hex(p.green), cx).text_size(px(28.)))
                                .child("Nada a commitar."),
                        )
                    }),
            )
            .into_any_element()
    }

    fn tasks_panel(&self, pr: &Project, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let mut last = "";
        let mut rows: Vec<AnyElement> = vec![];
        for (n, t) in pr.tasks.iter().enumerate() {
            if t.group != last {
                last = t.group;
                rows.push(heading(t.group, cx).px_2().pt_2().pb_1().into_any_element());
            }
            let task = t.clone();
            rows.push(
                row(("task", n), false, cx)
                    .h(px(42.))
                    .child(glyph(
                        if t.remote { icon::CLOUD } else { icon::TASKS },
                        hex(if t.remote { p.yellow } else { p.green }),
                        cx,
                    ))
                    .child(
                        div().flex_1().min_w_0().child(t.label.clone()).child(
                            div()
                                .truncate()
                                .font_family(mono(cx))
                                .text_size(px(11.))
                                .text_color(hex(p.muted))
                                .child(t.command.clone()),
                        ),
                    )
                    .on_click(cx.listener(move |w, _, window, cx| w.run_task(task.clone(), window, cx)))
                    .into_any_element(),
            );
        }
        self.panel("Tarefas", cx)
            .child(
                div()
                    .id("tasks-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_1()
                    .when(rows.is_empty(), |s| {
                        s.child(div().px_2().text_size(px(13.)).text_color(hex(p.muted)).child("Nenhuma tarefa detectada."))
                    })
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .text_size(px(12.))
                    .text_color(hex(p.muted))
                    .child(glyph(icon::CLOUD, hex(p.yellow), cx))
                    .child("Estes ficam no terminal até você apertar Enter."),
            )
            .into_any_element()
    }

    fn music_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let on = self.page == Page::Music;
        let player = self.player.read(cx);
        let title = player.state.as_ref().map_or("Música".to_string(), |s| s.track.title.clone());
        let playing = player.playing() && config(cx).ui.animations;
        div()
            .id("music-tab")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(28.))
            .max_w(px(240.))
            .pl_3()
            .pr_2()
            .rounded(px(7.))
            .text_size(px(13.))
            .cursor_pointer()
            .when(on, |s| s.bg(hex(p.raised)).child(underline("music-line", cx)))
            .when(!on, |s| s.text_color(hex(p.muted)).hover(|s| s.text_color(hex(p.fg)).bg(hex(p.raised).opacity(0.5))))
            .child(equalizer(playing, hex(p.accent)))
            .child(div().truncate().child(title))
            .child(
                div()
                    .id("close-music")
                    .font_family(mono(cx))
                    .text_size(px(12.))
                    .text_color(hex(p.muted))
                    .hover(|s| s.text_color(hex(p.red)))
                    .child(icon::CLOSE)
                    .on_click(cx.listener(|w, _, window, cx| {
                        cx.stop_propagation();
                        w.music_tab = false;
                        w.go(if w.page == Page::Music { Page::Docs } else { w.page }, window, cx);
                    })),
            )
            .on_click(cx.listener(|w, _, window, cx| w.go(Page::Music, window, cx)))
            .into_any_element()
    }

    fn tab_bar(&self, pr: &Project, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let music = self.music_tab.then(|| self.music_chip(cx));
        let tabs: Vec<_> = pr
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let d = t.read(cx);
                let on = i == pr.active && self.page == Page::Docs;
                let (g, c) = if d.diff.is_some() { (icon::GIT, hex(p.orange)) } else { file_icon(Path::new(&d.title), cx) };
                let dirty = d.dirty;
                div()
                    .id(("tab", i))
                    .group("tab")
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .pl_3()
                    .pr_2()
                    .rounded(px(7.))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .when(on, |s| s.bg(hex(p.raised)).child(underline(("tab-line", t.entity_id()), cx)))
                    .when(!on, |s| s.text_color(hex(p.muted)).hover(|s| s.text_color(hex(p.fg)).bg(hex(p.raised).opacity(0.5))))
                    .child(glyph(g, c, cx))
                    .child(div().when(d.errors > 0, |s| s.text_color(hex(p.red))).child(d.title.clone()))
                    .child(
                        div()
                            .id(("close-tab", i))
                            .w(px(14.))
                            .font_family(mono(cx))
                            .text_size(px(12.))
                            .text_color(hex(if dirty { p.yellow } else { p.muted }))
                            .when(!dirty && !on, |s| s.opacity(0.).group_hover("tab", |s| s.opacity(1.)))
                            .hover(|s| s.text_color(hex(p.red)))
                            .child(if dirty { icon::DOT } else { icon::CLOSE })
                            .on_click(cx.listener(move |w, _, window, cx| {
                                cx.stop_propagation();
                                w.close_tab(i, false, window, cx);
                            })),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |w, _, window, cx| w.close_tab(i, false, window, cx)),
                    )
                    .on_click(cx.listener(move |w, _, window, cx| {
                        if let Some(p) = w.projects.get_mut(w.current) {
                            p.active = i;
                        }
                        w.after_tab(window, cx);
                    }))
            })
            .collect();
        div()
            .id("tabs")
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(40.))
            .px(px(6.))
            .overflow_x_scroll()
            .border_b_1()
            .border_color(hex(p.border).opacity(0.7))
            .children(tabs)
            .children(music)
    }

    /// Caminho do arquivo aberto, com as alterações dele à direita.
    fn breadcrumb(&self, pr: &Project, cx: &mut Context<Self>) -> Option<Div> {
        let d = pr.doc().filter(|_| self.page == Page::Docs)?.read(cx);
        let path = d.path.as_ref().filter(|_| d.diff.is_none())?;
        let p = palette(cx);
        let rel = path.strip_prefix(&pr.root).unwrap_or(path);
        let mut parts: Vec<String> = vec![pr.name.clone()];
        parts.extend(rel.iter().map(|s| s.to_string_lossy().into_owned()));
        let last = parts.len() - 1;
        let change = path.strip_prefix(&pr.git_root).ok().and_then(|f| {
            let file = pr.git.as_ref()?.files.iter().find(|g| g.path == f)?.clone();
            Some((pr.lines.get(f).copied().unwrap_or_default(), file))
        });
        let (g, c) = file_icon(path, cx);
        let mut crumbs: Vec<AnyElement> = vec![];
        for (i, s) in parts.into_iter().enumerate() {
            if i > 0 {
                crumbs.push(glyph(icon::RIGHT, hex(p.comment), cx).text_size(px(10.)).into_any_element());
            }
            if i == last {
                crumbs.push(glyph(g, c, cx).into_any_element());
            }
            crumbs.push(div().flex_none().when(i == last, |s| s.text_color(hex(p.fg))).child(s).into_any_element());
        }
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1p5()
                .h(px(26.))
                .px_3()
                .text_size(px(12.))
                .text_color(hex(p.muted))
                .child(div().flex().flex_1().min_w_0().overflow_hidden().items_center().gap_1p5().children(crumbs))
                .when_some(change, |s, ((added, removed), file)| {
                    s.child(
                        div()
                            .id("crumb-diff")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_2()
                            .px_1p5()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(hex(p.raised)).text_color(hex(p.fg)))
                            .child(diff::counts(added, removed, cx))
                            .child("Ver alterações")
                            .on_click(cx.listener(move |w, _, window, cx| w.open_diff(file.clone(), window, cx))),
                    )
                }),
        )
    }

    /// Tela sem arquivo aberto, no estilo do dashboard do LazyVim.
    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let none = self.projects.is_empty();
        let list: &[(&'static str, Command)] = if none {
            &[(icon::ADD, Command::AddProject), (icon::GEAR, Command::Settings), (icon::COMMAND, Command::Palette)]
        } else {
            &[
                (icon::FILES, Command::FindFile),
                (icon::SEARCH, Command::SearchProject),
                (icon::ROBOT, Command::NewAgent),
                (icon::OFFICE, Command::Office),
                (icon::TERMINAL, Command::Terminal),
                (icon::GIT, Command::Git),
                (icon::PALETTE, Command::Theme),
                (icon::COMMAND, Command::Palette),
            ]
        };
        let vim = config(cx).editor.vim;
        let logo = LOGO.iter().enumerate().map(|(i, l)| {
            let t = i as f32 / (LOGO.len() - 1) as f32;
            let c = if t < 0.5 { mix(p.accent, p.cyan, t * 2.) } else { mix(p.cyan, p.magenta, t * 2. - 1.) };
            appear_late(div().h(px(16.)).text_color(hex(c)).child(*l), ("logo", i), i as u64 * 45, cx)
        });
        let rows: Vec<_> = list
            .iter()
            .enumerate()
            .map(|(i, (g, c))| {
                let c = *c;
                let keys = if vim && !c.info().3.is_empty() { format!("Espaço {}", c.info().3) } else { c.shortcut() };
                let line = row(c.info().1, false, cx)
                    .h(px(32.))
                    .gap_3()
                    .child(glyph(g, hex(p.accent), cx).w(px(18.)).text_size(px(15.)))
                    .child(div().flex_1().child(c.info().1))
                    .child(keycap(keys, cx))
                    .on_click(cx.listener(move |w, _, window, cx| w.run(c, window, cx)));
                appear_late(div().child(line), ("start", i), 220 + i as u64 * 35, cx)
            })
            .collect();
        let late = 260 + list.len() as u64 * 35;
        let changed: Vec<FileStatus> = self
            .project()
            .and_then(|pr| pr.git.as_ref())
            .map(|g| g.files.iter().filter(|f| f.letter() != 'D').take(4).cloned().collect())
            .unwrap_or_default();
        let top = self.project().map(|p| p.git_root.clone()).unwrap_or_default();
        let recent = (!changed.is_empty()).then(|| {
            let rows = changed.into_iter().enumerate().map(|(i, f)| {
                let (g, c) = file_icon(&f.path, cx);
                let (path, tone) = (top.join(&f.path), hex(letter_color(f.letter(), p)));
                row(("changed", i), false, cx)
                    .gap_3()
                    .child(glyph(g, c, cx).w(px(18.)))
                    .child(div().flex_1().min_w_0().truncate().child(f.path.display().to_string()))
                    .child(glyph_text(f.letter().to_string(), tone, cx))
                    .on_click(cx.listener(move |w, _, window, cx| w.open_file(path.clone(), window, cx)))
            });
            let block = div().pt_4().child(heading("Alterados agora", cx).px_2().pb_1()).children(rows);
            appear_late(block, "recent", late, cx)
        });
        let name = match self.project() {
            Some(p) => p.name.clone(),
            None => "Abra um projeto para começar".into(),
        };
        div()
            .id("welcome")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(div().flex_1())
            .child(
                div().flex_none().w(px(430.)).max_w_full().py_6().flex().flex_col().child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .font_family(mono(cx))
                        .text_size(px(13.))
                        .line_height(px(16.))
                        .whitespace_nowrap()
                        .children(logo),
                )
                .child(appear_late(
                    div().pt_3().pb_5().flex().justify_center().text_size(px(14.)).text_color(hex(p.muted)).child(name),
                    "start-name",
                    180,
                    cx,
                ))
                .children(rows)
                .children(recent)
                .when_some(crate::ready_in(), |s, ms| {
                    s.child(appear_late(
                        div()
                            .pt_5()
                            .flex()
                            .justify_center()
                            .gap_2()
                            .text_size(px(12.))
                            .text_color(hex(p.comment))
                            .child(glyph(icon::BOLT, hex(p.yellow), cx))
                            .child(format!("TupinIDE abriu em {ms} ms")),
                        "start-time",
                        late + 80,
                        cx,
                    ))
                }),
            )
            .child(div().flex_1())
            .into_any_element()
    }

    fn terminal_panel(&self, pr: &Project, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let tabs: Vec<_> = pr
            .terminals
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let on = i == pr.terminal;
                let entity = t.clone();
                div()
                    .id(("term", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(26.))
                    .max_w(px(220.))
                    .px_2()
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(on, |s| s.bg(hex(p.raised)))
                    .when(!on, |s| s.text_color(hex(p.muted)))
                    .child(glyph(icon::TERMINAL, hex(if on { p.green } else { p.comment }), cx))
                    .child(div().truncate().child(t.read(cx).title.clone()))
                    .child(
                        div()
                            .id(("close-term", i))
                            .font_family(mono(cx))
                            .text_color(hex(p.muted))
                            .hover(|s| s.text_color(hex(p.red)))
                            .child(icon::CLOSE)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                entity.update(cx, |_, cx| cx.emit(TerminalEvent::Closed));
                            })),
                    )
                    .on_click(cx.listener(move |w, _, window, cx| {
                        if let Some(p) = w.projects.get_mut(w.current) {
                            p.terminal = i;
                        }
                        w.open_terminal(false, window, cx);
                    }))
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .h(px(38.))
                    .px_2()
                    .child(div().id("terms").flex().flex_1().min_w_0().gap_1().overflow_x_scroll().children(tabs))
                    .child(
                        icon_button("new-term", icon::ADD, "Novo terminal", cx)
                            .on_click(cx.listener(|w, _, window, cx| drop(w.open_terminal(true, window, cx)))),
                    )
                    .child(icon_button("hide-term", icon::CLOSE, "Ocultar", cx).on_click(cx.listener(
                        |w, _, window, cx| {
                            w.show_terminal = false;
                            w.focus_center(window, cx);
                            cx.notify();
                        },
                    ))),
            )
            .children(pr.terminals.get(pr.terminal).map(|t| div().flex_1().min_h_0().child(t.clone())))
    }

    /// Barra no formato da lualine: blocos inclinados nas pontas, texto no meio.
    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let cfg = config(cx).clone();
        let back = hex(frame(p));
        let raised = hex(mix(p.raised, p.accent, 0.08));
        let mini = self.player.update(cx, |p, cx| p.mini(cx));
        let doc = self.doc().filter(|_| self.page == Page::Docs).map(|d| d.read(cx));
        let file = doc.filter(|d| d.diff.is_none());
        let (label, color, pending) = match (cfg.editor.vim, doc) {
            (_, Some(d)) if d.diff.is_some() => ("DIFF", p.orange, String::new()),
            (true, Some(d)) => (
                d.vim_mode().label(),
                match d.vim_mode() {
                    vim::Mode::Normal => p.accent,
                    vim::Mode::Insert => p.green,
                    _ => p.magenta,
                },
                d.vim_pending(),
            ),
            (true, None) => ("NORMAL", p.accent, String::new()),
            _ => ("EDITAR", p.accent, String::new()),
        };
        let color = hex(color);
        let ink = hex(if p.dark { frame(p) } else { 0xffffff });
        let block = |bg: Hsla| div().flex().flex_none().items_center().gap_1p5().h_full().px_2().bg(bg);
        let branch = self.project().and_then(|p| p.git.as_ref()).map(|g| {
            let mut text = g.branch.clone();
            for (n, s) in [(g.ahead, "↑"), (g.behind, "↓")] {
                if n > 0 {
                    text.push_str(&format!(" {s}{n}"));
                }
            }
            text
        });
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(26.))
            .text_size(px(12.))
            .text_color(hex(p.muted))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h_full()
                    .child(block(color).pl_3().text_color(ink).font_family(mono(cx)).font_weight(FontWeight::BOLD).child(label))
                    .child(slant(color, if branch.is_some() { raised } else { back }))
                    .when_some(branch, |s, b| {
                        s.child(
                            block(raised).text_color(hex(p.fg)).child(glyph(icon::BRANCH, color, cx)).child(b),
                        )
                        .child(slant(raised, back))
                    }),
            )
            .when(!pending.is_empty(), |s| s.child(div().font_family(mono(cx)).text_color(hex(p.yellow)).child(pending)));
        if let Some(d) = file.filter(|d| d.errors + d.warnings > 0) {
            bar = bar.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(glyph(icon::ERROR, hex(p.red), cx))
                    .child(d.errors.to_string())
                    .child(glyph(icon::WARNING, hex(p.yellow), cx).ml_1())
                    .child(d.warnings.to_string()),
            );
        }
        bar = bar.child(div().flex_1());
        let place = file.map(|d| {
            let (l, c) = d.position(cx);
            let (g, tone) = d.path.as_ref().map_or((icon::CODE, hex(p.muted)), |f| file_icon(f, cx));
            (format!("{l}:{c}"), d.percent(cx), d.lang.name, g, tone, d.has_lsp())
        });
        let link = |id: &'static str, text: String, c: Command| {
            div()
                .id(id)
                .flex_none()
                .cursor_pointer()
                .hover(|s| s.text_color(hex(p.fg)))
                .child(text)
                .on_click(cx.listener(move |w, _, window, cx| w.run(c, window, cx)))
        };
        let on = |b: bool| if b { "on" } else { "off" };
        let song = self.player.read(cx).state.as_ref().map(|s| format!("{} – {}", s.track.title, s.track.artist));
        bar.when_some(song.zip(mini), |b, (song, mini)| {
            b.child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(mini)
                    .child(link("st-song", song, Command::Music).flex_initial().min_w_0().max_w(px(220.)).truncate()),
            )
        })
        .child(link("st-vim", format!("Vim {}", on(cfg.editor.vim)), Command::ToggleVim))
        .child(link("st-ai", format!("IA {}", on(cfg.ai.completion.enabled)), Command::ToggleAi))
        .child(link("st-theme", p.name.to_string(), Command::Theme))
        .when_some(place, |s, (at, percent, lang, g, tone, lsp)| {
            s.child(
                div()
                    .flex()
                    .flex_none()
                    .h_full()
                    .child(slant(back, raised))
                    .child(
                        block(raised)
                            .text_color(hex(p.fg))
                            .child(glyph(g, tone, cx))
                            .child(lang)
                            .when(lsp, |s| s.child(glyph(icon::BOLT, hex(p.green), cx).text_size(px(10.)))),
                    )
                    .child(slant(raised, color))
                    .child(block(color).pr_3().text_color(ink).font_family(mono(cx)).child(percent).child(at)),
            )
        })
        .when(file.is_none(), |s| s.pr_3())
    }

    fn which_key(&self, keys: &str, cx: &App) -> Option<impl IntoElement + use<>> {
        let Leader::More(next) = commands::leader(keys) else { return None };
        let p = palette(cx);
        Some(
            div().absolute().bottom(px(38.)).left_0().right_0().flex().justify_center().child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_4()
                    .gap_y_1()
                    .w(px(760.))
                    .p_4()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(hex(mix(p.border, p.accent, 0.45)))
                    .bg(hex(p.panel))
                    .shadow_lg()
                    .text_size(px(13.))
                    .children(next.into_iter().map(|(k, label)| {
                        let group = label.starts_with('+');
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .w(px(230.))
                            .child(keycap(k.to_string(), cx).text_color(hex(p.accent)))
                            .child(
                                div()
                                    .truncate()
                                    .when(group, |s| s.text_color(hex(p.magenta)))
                                    .child(label.trim_start_matches('+').to_string()),
                            )
                    })),
            ),
        )
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let c = config(cx).clone();
        let section = |title: &'static str| {
            div().mt_5().mb_1().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title)
        };
        let line = |title: &'static str, about: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_4()
                .py_2()
                .border_b_1()
                .border_color(hex(p.border))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .child(title)
                        .child(div().text_size(px(12.)).text_color(hex(p.muted)).child(about)),
                )
        };
        type Set = fn(&mut Config, bool);
        let switch = |id: &'static str, on: bool, set: Set| {
            Switch::new(id).checked(on).on_click(cx.listener(move |w, v: &bool, window, cx| {
                let v = *v;
                w.configure(window, cx, |c| set(c, v));
                if id == "lsp" {
                    w.restart_servers(window, cx);
                }
            }))
        };
        type Step = fn(&mut Config, f32);
        let stepper = |id: &'static str, value: String, step: Step| {
            let button = |n: usize, g: &'static str, by: f32| {
                icon_button((id, n), g, if by > 0. { "Aumentar" } else { "Diminuir" }, cx)
                    .on_click(cx.listener(move |w, _, window, cx| w.configure(window, cx, |c| step(c, by))))
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(button(0, icon::MINUS, -1.))
                .child(div().w(px(30.)).flex().justify_center().text_size(px(13.)).child(value))
                .child(button(1, icon::ADD, 1.))
        };
        let provider = |id: &'static str, v: Provider| {
            let on = c.ai.default_provider == v;
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded(px(4.))
                .text_size(px(13.))
                .cursor_pointer()
                .when(on, |s| s.bg(hex(p.raised)))
                .when(!on, |s| s.text_color(hex(p.muted)))
                .child(v.label())
                .on_click(cx.listener(move |w, _, window, cx| {
                    w.configure(window, cx, |c| c.ai.default_provider = v);
                }))
        };
        let themes = tupin_core::theme::THEMES.iter().map(|t| {
            let on = t.id == p.id;
            div()
                .id(t.id)
                .w(px(158.))
                .rounded(px(6.))
                .border_1()
                .border_color(hex(if on { p.accent } else { p.border }))
                .overflow_hidden()
                .cursor_pointer()
                .child(
                    div().flex().items_center().gap_1().h(px(40.)).px_3().bg(hex(t.bg)).children(
                        [t.accent, t.red, t.yellow, t.green, t.blue, t.magenta]
                            .map(|c| div().size(px(12.)).rounded(px(3.)).bg(hex(c))),
                    ),
                )
                .child(div().px_3().py_1().bg(hex(t.panel)).text_color(hex(t.fg)).text_size(px(12.)).child(t.name))
                .on_click(cx.listener(move |w, _, window, cx| {
                    w.configure(window, cx, |c| c.ui.theme = t.id.into());
                }))
        });
        let ai_about = if c.ai.completion.model.is_empty() {
            "Ghost text enquanto digita. Defina [ai.completion] no config.toml para usar."
        } else {
            "Ghost text enquanto digita. Envia o trecho ao redor do cursor ao servidor configurado."
        };
        div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .max_w(px(720.))
                    .mx_auto()
                    .px_6()
                    .py_6()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().flex_1().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child("Configurações"))
                            .child(
                                Button::new("open-config")
                                    .small()
                                    .label("Abrir config.toml")
                                    .on_click(cx.listener(|w, _, window, cx| w.open_config(window, cx))),
                            ),
                    )
                    .child(section("Tema"))
                    .child(div().flex().flex_wrap().gap_2().py_2().children(themes))
                    .child(section("Editor"))
                    .child(line("Modo Vim", "Motions, operadores, visual, busca e leader no Espaço.").child(switch("vim", c.editor.vim, |c, v| c.editor.vim = v)))
                    .child(line("Autocomplete", "Sugestões do servidor de linguagem ao digitar.").child(switch("auto", c.editor.autocomplete, |c, v| c.editor.autocomplete = v)))
                    .child(line("Completion por IA", ai_about).child(switch("ai", c.ai.completion.enabled, |c, v| c.ai.completion.enabled = v)))
                    .child(line("Ligatures", "Une sequências como => e !== num só desenho.").child(switch("liga", c.editor.ligatures, |c, v| c.editor.ligatures = v)))
                    .child(line("Números de linha", "").child(switch("num", c.editor.line_numbers, |c, v| c.editor.line_numbers = v)))
                    .child(line("Quebra automática de linha", "").child(switch("wrap", c.editor.soft_wrap, |c, v| c.editor.soft_wrap = v)))
                    .child(line("Formatar ao salvar", "Usa o servidor de linguagem, quando houver.").child(switch("fmt", c.editor.format_on_save, |c, v| c.editor.format_on_save = v)))
                    .child(line("Tamanho da fonte", "").child(stepper("font", format!("{}", c.editor.font_size), |c, d| c.editor.font_size = (c.editor.font_size + d).clamp(8., 48.))))
                    .child(line("Largura do tab", "").child(stepper("tab", c.editor.tab_size.to_string(), |c, d| c.editor.tab_size = (c.editor.tab_size as f32 + d).clamp(1., 16.) as usize)))
                    .child(line("Servidores de linguagem", "Desligue para gastar o mínimo de memória.").child(switch("lsp", c.lsp.enabled, |c, v| c.lsp.enabled = v)))
                    .child(section("Movimento"))
                    .child(line("Animações", "Liga ou desliga todo o movimento da interface e dos personagens.").child(switch("anim", c.ui.animations, |c, v| c.ui.animations = v)))
                    .child(line("Rolagem suave", "O arquivo desliza quando o cursor salta.").child(switch("glide", c.editor.smooth_scroll, |c, v| c.editor.smooth_scroll = v)))
                    .child(line("Rastro do cursor", "O cursor estica até o novo lugar.").child(switch("smear", c.editor.smear_cursor, |c, v| c.editor.smear_cursor = v)))
                    .child(line("Bloco atual", "Acende a guia do trecho de código em volta do cursor.").child(switch("scope", c.editor.indent_scope, |c, v| c.editor.indent_scope = v)))
                    .child(section("Agentes"))
                    .child(line("Agente padrão", "Vale para novas sessões.").child(provider("pv-claude", Provider::Claude)).child(provider("pv-codex", Provider::Codex)))
                    .child(section("Interface"))
                    .child(line("Diff lado a lado", "Duas colunas; desligado, mostra uma só.").child(switch("diff", c.editor.diff_side_by_side, |c, v| c.editor.diff_side_by_side = v)))
                    .child(line("Fonte do terminal", "").child(stepper("term", format!("{}", c.terminal.font_size), |c, d| c.terminal.font_size = (c.terminal.font_size + d).clamp(8., 48.)))),
            )
            .into_any_element()
    }
}

/// Letreiro da tela inicial.
const LOGO: [&str; 6] = [
    "████████╗██╗   ██╗██████╗ ██╗███╗   ██╗",
    "╚══██╔══╝██║   ██║██╔══██╗██║████╗  ██║",
    "   ██║   ██║   ██║██████╔╝██║██╔██╗ ██║",
    "   ██║   ██║   ██║██╔═══╝ ██║██║╚██╗██║",
    "   ██║   ╚██████╔╝██║     ██║██║ ╚████║",
    "   ╚═╝    ╚═════╝ ╚═╝     ╚═╝╚═╝  ╚═══╝",
];

/// Cada projeto tem sua cor, sempre a mesma.
fn project_color(name: &str, p: &tupin_core::theme::Palette) -> u32 {
    let all = [p.accent, p.orange, p.magenta, p.blue, p.green, p.red, p.cyan, p.yellow];
    let n = name.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
    all[n % all.len()]
}

/// Traço sob a aba ativa, que se abre do centro.
fn underline(id: impl Into<ElementId>, cx: &App) -> AnyElement {
    let c = hex(palette(cx).accent);
    let line = move |k: f32| {
        div().absolute().bottom_0().left_0().right_0().flex().justify_center().child(
            div().w(relative(0.2 + 0.5 * k)).h(px(2.)).rounded_full().bg(c),
        )
    };
    if !config(cx).ui.animations {
        return line(1.).into_any_element();
    }
    let grow = Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint());
    div().absolute().inset_0().child(line(0.)).with_animation(id, grow, move |_, k| div().absolute().inset_0().child(line(k))).into_any_element()
}

/// Barrinhas que pulam enquanto há música; paradas quando pausada.
fn equalizer(playing: bool, color: Hsla) -> AnyElement {
    let bars = move |k: f32| {
        div().flex().flex_none().items_end().gap(px(2.)).h(px(12.)).children((0..4).map(move |i| {
            let h = if k < 0. { 3. } else { 3. + 9. * ((k * std::f32::consts::TAU * (1. + (i % 2) as f32) + i as f32 * 1.9).sin() * 0.5 + 0.5) };
            div().w(px(2.5)).h(px(h)).rounded(px(1.)).bg(color)
        }))
    };
    if !playing {
        return bars(-1.).into_any_element();
    }
    let spin = Animation::new(Duration::from_millis(1100)).repeat().with_max_fps(15.);
    div().child(bars(0.)).with_animation("equalizer", spin, move |_, k| div().child(bars(k))).into_any_element()
}

fn glyph_text(s: String, c: Hsla, cx: &App) -> Div {
    div().flex_none().font_family(mono(cx)).text_size(px(11.)).text_color(c).child(s)
}

fn letter_color(l: char, p: &tupin_core::theme::Palette) -> u32 {
    match l {
        'N' | 'A' => p.green,
        'D' => p.red,
        'U' => p.magenta,
        _ => p.yellow,
    }
}

/// Letra e cor do git para um item da árvore; pasta herda a mudança dos filhos.
fn git_mark(pr: &Project, e: &Entry, p: &tupin_core::theme::Palette) -> Option<(char, u32)> {
    let g = pr.git.as_ref()?;
    let rel = e.path.strip_prefix(&pr.git_root).ok()?;
    let f = g.files.iter().find(|f| if e.dir { f.path.starts_with(rel) } else { f.path == rel })?;
    Some((f.letter(), letter_color(f.letter(), p)))
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ready_in();
        let p = palette(cx);
        let project = self.project();
        let side = project.zip(self.side).map(|(pr, s)| match s {
            Side::Explorer => self.explorer(pr, cx),
            Side::Search => self.search_panel(pr, cx),
            Side::Git => self.git_panel(pr, cx),
            Side::Tasks => self.tasks_panel(pr, cx),
        });
        let editor = match (self.page, self.doc()) {
            (Page::Settings, _) => self.settings_page(cx),
            (Page::Music, _) => self.player.clone().into_any_element(),
            (Page::Docs, Some(d)) => d.clone().into_any_element(),
            (Page::Docs, None) => self.welcome(cx),
        };
        let tabs = project.filter(|p| self.music_tab || !p.tabs.is_empty()).map(|p| self.tab_bar(p, cx));
        let terminal =
            project.filter(|p| self.show_terminal && !p.terminals.is_empty()).map(|p| self.terminal_panel(p, cx));
        let crumbs = project.and_then(|p| self.breadcrumb(p, cx));
        let writing = self.page == Page::Docs && self.doc().is_some_and(|d| d.read(cx).is_focused(window, cx));
        let typing = self.terminal_focused(window, cx);
        let editor = island(
            p.bg,
            writing,
            div().flex().flex_col().size_full().children(tabs).children(crumbs).child(div().flex_1().min_h_0().child(editor)),
            cx,
        );
        let terminal = terminal.map(|t| island(p.panel, typing, t, cx));
        let split = terminal.is_some();
        let center = v_resizable("center")
            .with_handle_appearance(gap())
            .child(resizable_panel().child(div().size_full().when(split, |s| s.pb(px(3.))).child(editor)))
            .when_some(terminal, |s, t| {
                s.child(
                    resizable_panel().size(px(260.)).size_range(px(90.)..px(900.)).child(div().size_full().pt(px(3.)).child(t)),
                )
            });
        let (left, right) = (side.is_some(), self.show_studio);
        let kind = self.side.map_or(0, |s| s as usize);
        let body = h_resizable("body")
            .with_handle_appearance(gap())
            .when_some(side, |s, e| {
                let inside = appear(div().size_full().child(e), ("side", kind), 8., cx);
                s.child(
                    resizable_panel()
                        .size(px(270.))
                        .size_range(px(180.)..px(560.))
                        .child(div().size_full().pr(px(3.)).child(island(p.panel, false, inside, cx))),
                )
            })
            .child(
                resizable_panel()
                    .child(div().size_full().when(left, |s| s.pl(px(3.))).when(right, |s| s.pr(px(3.))).child(center)),
            )
            .when(right, |s| {
                s.child(
                    resizable_panel()
                        .size(px(400.))
                        .size_range(px(300.)..px(900.))
                        .child(div().size_full().pl(px(3.)).child(island(p.panel, false, self.studio.clone(), cx))),
                )
            });
        let which = self.leader.as_ref().and_then(|k| self.which_key(k, cx));
        div()
            .id("workspace")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(hex(frame(p)))
            .text_color(hex(p.fg))
            .child(self.title_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .pr(px(6.))
                    .pb(px(6.))
                    .child(self.rail(cx))
                    .child(div().flex_1().min_w_0().child(body)),
            )
            .child(self.status_bar(cx))
            .children(which)
            .when_some(self.picker.as_ref(), |s, (picker, _)| {
                s.child(
                    deferred(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .justify_center()
                            .pt(px(90.))
                            .items_start()
                            .child(appear(div().child(picker.clone()), "picker-in", -14., cx)),
                    )
                    .with_priority(1),
                )
            })
    }
}
