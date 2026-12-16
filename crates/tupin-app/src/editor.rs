//! Documento aberto: editor, Vim, LSP, marcas do git e completion por IA.

use crate::diff::DiffView;
use crate::fx::{self, Fx, Glide, Look};
use crate::theme::{config, features, hex, mono, palette};
use crate::ui::{appear, glyph, icon};
use anyhow::{Context as _, Result, bail};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::highlighter::{Diagnostic, DiagnosticSeverity};
use gpui_component::input::{
    CompletionProvider, DefinitionProvider, Editor, EditorState, GutterDecoration, GutterDecorationCollection,
    HoverProvider, InputEvent, Position, Rope, RopeExt, TabSize,
};
use lsp_types::{
    CompletionContext, CompletionResponse, InlineCompletionContext, InlineCompletionItem,
    InlineCompletionResponse,
};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tupin_core::completion;
use tupin_core::git::{self, Change};
use tupin_core::lang::{self, Lang};
use tupin_core::lsp::{self, Client};
use tupin_core::vim::{Effect, Key, Mode, View, Vim};

const MAX_FILE: u64 = 20_000_000;
/// Acima disso o highlight custa mais do que ajuda.
const MAX_HIGHLIGHT: usize = 2_000_000;

#[derive(Clone)]
pub enum DocEvent {
    Close { force: bool },
    Open(String),
    /// Abre outro arquivo numa posição (linha e coluna base 0).
    Goto(PathBuf, u32, u32),
    NextTab,
    PrevTab,
    Message { text: String, error: bool },
    Saved,
    /// Põe (`true`) ou tira um arquivo do próximo commit.
    Stage(PathBuf, bool),
}

pub struct Doc {
    pub path: Option<PathBuf>,
    pub title: String,
    pub state: Entity<EditorState>,
    pub lang: Lang,
    pub dirty: bool,
    pub errors: usize,
    pub warnings: usize,
    vim: Vim,
    readonly: bool,
    crlf: bool,
    saved: Rope,
    modified: Option<SystemTime>,
    /// O arquivo mudou no disco enquanto havia edição aqui.
    conflict: bool,
    gutter: Option<GutterDecorationCollection>,
    link: Rc<Link>,
    /// Esta aba mostra um diff no lugar do editor.
    pub diff: Option<Entity<DiffView>>,
    fx: Rc<RefCell<Fx>>,
    /// Cursor e tamanho do texto na última mudança vista.
    seen: (usize, usize),
    glide: Option<Glide>,
    /// Linhas que a tela deve andar junto com o cursor (Ctrl-D e parentes).
    stride: Option<f64>,
    /// Confere, depois da rolagem, se o cursor ficou à vista (dobras mudam a conta).
    settle: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<DocEvent> for Doc {}

fn read(path: &Path) -> Result<(String, bool, Option<SystemTime>)> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_FILE {
        bail!("arquivo grande demais ({} MB)", meta.len() / 1_000_000);
    }
    let text = String::from_utf8(std::fs::read(path)?).ok().context("não é um arquivo de texto UTF-8")?;
    if text.contains('\0') {
        bail!("não é um arquivo de texto");
    }
    let crlf = text.contains("\r\n");
    Ok((if crlf { text.replace("\r\n", "\n") } else { text }, crlf, meta.modified().ok()))
}

impl Doc {
    pub fn open(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Result<Self> {
        // caminho que ainda não existe é um arquivo novo, criado ao salvar
        let (text, crlf, modified) = if path.exists() { read(&path)? } else { (String::new(), false, None) };
        let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let lang = lang::detect(&path);
        let mut doc = Self::build(title, text, lang, false, window, cx);
        doc.path = Some(path);
        doc.crlf = crlf;
        doc.modified = modified;
        doc.refresh_gutter(cx);
        Ok(doc)
    }

    /// Aba só de leitura: um diff, ou nada.
    pub fn view(diff: Option<Entity<DiffView>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = diff.as_ref().map(|d| d.read(cx).file.path.clone()).unwrap_or_default();
        let mut doc = Self::build(crate::diff::title(&path), String::new(), lang::detect(&path), true, window, cx);
        if let Some(d) = &diff {
            doc._subs.push(cx.subscribe(d, |_, _, e: &DocEvent, cx| cx.emit(e.clone())));
            doc._subs.push(cx.observe(d, |_, _, cx| cx.notify()));
        }
        doc.diff = diff;
        doc
    }

    fn build(title: String, text: String, lang: Lang, readonly: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cfg = config(cx).editor.clone();
        let grammar = if text.len() > MAX_HIGHLIGHT { "text" } else { lang.grammar };
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(grammar)
                .line_number(cfg.line_numbers)
                .soft_wrap(cfg.soft_wrap)
                .folding(true)
                .tab_size(TabSize { tab_size: cfg.tab_size, hard_tabs: false })
                .default_value(text)
        });
        let saved = state.read(cx).text().clone();
        let link = Rc::new(Link {
            doc: cx.weak_entity(),
            lang,
            file: RefCell::default(),
            client: RefCell::default(),
            version: Cell::new(1),
            sent: RefCell::new(Rope::new()),
            debounce: Cell::new(config(cx).ai.completion.debounce_ms),
        });
        let provider = link.clone();
        state.update(cx, |s, _| {
            let l = s.lsp_mut();
            l.completion_provider = Some(provider.clone());
            l.hover_provider = Some(provider.clone());
            l.definition_provider = Some(provider.clone());
            l.completion_menu.max_width = px(480.);
            let doc = provider.doc.clone();
            l.show_document = Some(Rc::new(move |p, _, cx| {
                let Some(file) = lsp::path(p.uri.as_str()) else { return false };
                let at = p.selection.map_or(Position::new(0, 0), |r| r.start);
                doc.update(cx, |_, cx| cx.emit(DocEvent::Goto(file, at.line, at.character))).is_ok()
            }));
        });
        let sub = cx.subscribe(&state, |d, state, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                let text = state.read(cx).text().clone();
                d.dirty = text != d.saved;
                d.link.sync(&text);
                cx.notify();
            }
        });
        // Vim e barra de status acompanham cursor e seleção
        let obs = cx.observe(&state, |d, _, cx| {
            d.follow(cx);
            cx.notify();
        });
        Doc {
            path: None,
            title,
            state,
            lang,
            dirty: false,
            errors: 0,
            warnings: 0,
            vim: Vim::default(),
            readonly,
            crlf: false,
            saved,
            modified: None,
            conflict: false,
            gutter: None,
            link,
            diff: None,
            fx: Rc::default(),
            seen: (0, 0),
            glide: None,
            stride: None,
            settle: false,
            _subs: vec![sub, obs],
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        match &self.diff {
            Some(d) => d.update(cx, |d, cx| d.focus(window, cx)),
            None => self.state.update(cx, |s, cx| s.focus(window, cx)),
        }
    }

    /// O cursor saltou: em vez de pular, a tela desliza até ele.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let cfg = config(cx);
        let smooth = cfg.ui.animations && cfg.editor.smooth_scroll;
        let wrap = cfg.editor.soft_wrap;
        let s = self.state.read(cx);
        let now = (s.cursor(), s.text().len());
        let before = std::mem::replace(&mut self.seen, now);
        let stride = self.stride.take();
        if before.0 == now.0 || before.1 != now.1 || wrap {
            return;
        }
        let Some(row) = s.line_height().map(|h| h.as_f32() as f64) else { return };
        let (from, height, content) = (s.scroll_y_f64(), s.input_bounds().size.height.as_f32() as f64, s.content_height_f64());
        let line = s.cursor_position().line as usize;
        let to = match stride {
            Some(n) => Some(fx::limit(from - n * row, height, content)),
            None if smooth => fx::reveal(line, from, row, height, content),
            None => None,
        };
        let Some(to) = to.filter(|to| (to - from).abs() > 0.5) else { return };
        self.glide = smooth.then(|| Glide::new(from, to));
        let y = if smooth { from } else { to };
        self.state.update(cx, |s, cx| s.set_scroll_y_f64(y, cx));
    }

    /// Avança a rolagem em andamento, antes de o editor se desenhar.
    fn slide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(g) = self.glide {
            let (y, done) = g.now();
            self.state.update(cx, |s, cx| s.set_scroll_y_f64(y, cx));
            if done {
                self.glide = None;
                self.settle = true;
            }
            window.request_animation_frame();
        } else if std::mem::take(&mut self.settle) {
            let s = self.state.read(cx);
            if s.row_bounds(s.cursor_position().line as usize).is_none() {
                let (range, reversed) = s.selections().swap_remove(0);
                self.state.update(cx, |s, cx| s.set_selected_range_with_direction(range, reversed, cx));
            }
        }
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        match &self.diff {
            Some(d) => d.read(cx).is_focused(window),
            None => self.state.read(cx).focus_handle(cx).is_focused(window),
        }
    }

    /// Quanto do arquivo já passou: `Topo`, `37%`, `Fim`.
    pub fn percent(&self, cx: &App) -> String {
        let s = self.state.read(cx);
        let (line, total) = (s.cursor_position().line as usize, s.text().lines_len().max(1));
        match line {
            0 => "Topo".into(),
            l if l + 1 >= total => "Fim".into(),
            l => format!("{}%", l * 100 / total),
        }
    }

    pub fn position(&self, cx: &App) -> (u32, u32) {
        let p = self.state.read(cx).cursor_position();
        (p.line + 1, p.character + 1)
    }

    pub fn goto(&self, line: u32, col: u32, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| s.set_cursor_position(Position::new(line, col), window, cx));
    }

    pub fn apply_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = config(cx).editor.clone();
        self.state.update(cx, |s, cx| {
            s.set_line_number(cfg.line_numbers, window, cx);
            s.set_soft_wrap(cfg.soft_wrap, window, cx);
            s.set_tab_size(TabSize { tab_size: cfg.tab_size, hard_tabs: false }, cx);
        });
        self.link.debounce.set(config(cx).ai.completion.debounce_ms);
        self.vim.reset();
        self.refresh_gutter(cx);
        cx.notify();
    }

    fn say(&self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        cx.emit(DocEvent::Message { text: text.into(), error });
    }

    // ---- disco -----------------------------------------------------------------

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.path.is_none() || self.readonly {
            return;
        }
        if config(cx).editor.format_on_save && self.link.client.borrow().is_some() {
            self.format(true, window, cx);
        } else {
            self.write(cx);
        }
    }

    fn write(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else { return };
        let disk = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if disk.is_some() && disk != self.modified && !self.conflict {
            // outro programa (talvez um agente) escreveu: não sobrescreve sem avisar
            if read(&path).is_ok_and(|(t, ..)| self.saved != t.as_str()) {
                self.conflict = true;
                self.say("O arquivo mudou no disco. Salve de novo para sobrescrever.", true, cx);
                return;
            }
        }
        let rope = self.state.read(cx).text().clone();
        let mut text = rope.to_string();
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        if let Some(dir) = path.parent().filter(|_| disk.is_none()) {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&path, text) {
            self.say(format!("Não foi possível salvar: {e}"), true, cx);
            return;
        }
        self.modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        self.saved = rope;
        self.dirty = false;
        self.conflict = false;
        if let Some(c) = &*self.link.client.borrow() {
            c.notify("textDocument/didSave", json!({"textDocument": {"uri": lsp::uri(&path)}}));
        }
        self.refresh_gutter(cx);
        cx.emit(DocEvent::Saved);
        cx.notify();
    }

    /// Traz mudanças feitas fora da IDE, se não houver edição pendente.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.diff.is_some() {
            return;
        }
        let Some(path) = self.path.clone() else { return };
        let disk = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if disk.is_none() || disk == self.modified || self.dirty {
            return;
        }
        let Ok((text, crlf, modified)) = read(&path) else { return };
        self.crlf = crlf;
        self.modified = modified;
        let rope = Rope::from(text.as_str());
        if rope != *self.state.read(cx).text() {
            self.saved = rope;
            self.state.update(cx, |s, cx| {
                let at = s.cursor_position();
                s.replace_all(text, window, cx);
                s.set_cursor_position(at, window, cx);
            });
            self.saved = self.state.read(cx).text().clone();
            self.dirty = false;
        }
        self.refresh_gutter(cx);
    }

    pub fn refresh_gutter(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else { return };
        let changes = cx.background_spawn(async move { git::line_changes(&path) });
        cx.spawn(async move |this, cx| {
            let changes = changes.await;
            let _ = this.update(cx, |d, cx| {
                let p = palette(cx);
                let text = d.state.read(cx).text().clone();
                let marks: Vec<GutterDecoration> = changes
                    .into_iter()
                    .filter(|(l, _)| *l < text.lines_len())
                    .map(|(l, c)| {
                        let (a, b) = (text.line_start_offset(l), text.line_end_offset(l));
                        let (range, color) = match c {
                            Change::Added => (a..b, p.green),
                            Change::Modified => (a..b, p.yellow),
                            Change::Deleted => (b..b, p.red),
                        };
                        GutterDecoration::new(range).with_color(hex(color))
                    })
                    .collect();
                if d.gutter.is_none() && marks.is_empty() {
                    return;
                }
                if let Some(g) = &d.gutter {
                    g.set(marks, cx);
                } else {
                    d.gutter = Some(d.state.update(cx, |s, cx| s.create_gutter_decorations_collection(marks, cx)));
                }
            });
        })
        .detach();
    }

    // ---- LSP -------------------------------------------------------------------

    pub fn attach(&mut self, client: Arc<Client>, cx: &App) {
        let Some(path) = &self.path else { return };
        let text = self.state.read(cx).text().clone();
        *self.link.file.borrow_mut() = Some(path.clone());
        self.link.version.set(1);
        client.notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": lsp::uri(path), "languageId": lang::lsp_language_id(path), "version": 1, "text": text.to_string(),
            }}),
        );
        *self.link.sent.borrow_mut() = text;
        *self.link.client.borrow_mut() = Some(client);
    }

    pub fn detach(&mut self, cx: &mut Context<Self>) {
        self.link.client.borrow_mut().take();
        self.set_diagnostics(vec![], cx);
    }

    pub fn has_lsp(&self) -> bool {
        self.link.client.borrow().is_some()
    }

    pub fn set_diagnostics(&mut self, list: Vec<lsp_types::Diagnostic>, cx: &mut Context<Self>) {
        use lsp_types::DiagnosticSeverity as S;
        let count = |s: S| list.iter().filter(|d| d.severity.unwrap_or(S::ERROR) == s).count();
        self.errors = count(S::ERROR);
        self.warnings = count(S::WARNING);
        self.state.update(cx, |s, cx| {
            let text = s.text().clone();
            if let Some(set) = s.diagnostics_mut() {
                set.reset(&text);
                set.extend(list.into_iter().map(|d| {
                    let severity = match d.severity {
                        Some(S::WARNING) => DiagnosticSeverity::Warning,
                        Some(S::INFORMATION) => DiagnosticSeverity::Info,
                        Some(S::HINT) => DiagnosticSeverity::Hint,
                        _ => DiagnosticSeverity::Error,
                    };
                    let mut out = Diagnostic::new(d.range.start..d.range.end, d.message).with_severity(severity);
                    if let Some(source) = d.source {
                        out = out.with_source(source);
                    }
                    out
                }));
            }
            cx.notify();
        });
        cx.notify();
    }

    pub fn format(&mut self, then_save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let client = self.link.client.borrow().clone();
        let (Some(client), Some(path)) = (client, self.path.clone()) else {
            self.say("Nenhum servidor de linguagem ativo para formatar.", true, cx);
            return;
        };
        let before = self.state.read(cx).text().clone();
        self.link.sync(&before);
        let reply = client.request(
            "textDocument/formatting",
            json!({
                "textDocument": {"uri": lsp::uri(&path)},
                "options": {"tabSize": config(cx).editor.tab_size, "insertSpaces": true},
            }),
        );
        let timeout = cx.background_executor().timer(Duration::from_secs(4));
        cx.spawn_in(window, async move |this, cx| {
            let reply = futures::future::select(reply, timeout).await;
            let _ = this.update_in(cx, |d, window, cx| {
                let edits = match reply {
                    futures::future::Either::Left((Ok(Ok(v)), _)) => {
                        serde_json::from_value::<Option<Vec<lsp_types::TextEdit>>>(v).ok().flatten()
                    }
                    _ => None,
                };
                // se o texto mudou enquanto esperava, as posições não valem mais
                if let Some(mut edits) = edits
                    && *d.state.read(cx).text() == before
                {
                    edits.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
                    d.state.update(cx, |s, cx| {
                        let at = s.cursor_position();
                        s.apply_lsp_edits(&edits, window, cx);
                        s.set_cursor_position(at, window, cx);
                    });
                }
                if then_save {
                    d.write(cx);
                }
            });
        })
        .detach();
    }

    fn definition(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, offset) = {
            let s = self.state.read(cx);
            (s.text().clone(), s.cursor())
        };
        let Some(reply) = self.link.at("textDocument/definition", &text, offset, json!({})) else {
            self.say("Nenhum servidor de linguagem ativo.", true, cx);
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let links = reply.await.ok().and_then(Result::ok).map(locations).unwrap_or_default();
            let _ = this.update(cx, |d, cx| match links.first().and_then(|l| Some((lsp::path(l.target_uri.as_str())?, l))) {
                Some((file, l)) => {
                    let at = l.target_selection_range.start;
                    cx.emit(DocEvent::Goto(file, at.line, at.character));
                }
                None => d.say("Definição não encontrada.", false, cx),
            });
        })
        .detach();
    }

    // ---- Vim -------------------------------------------------------------------

    pub fn vim_mode(&self) -> Mode {
        self.vim.mode
    }

    pub fn vim_pending(&self) -> String {
        self.vim.pending()
    }

    /// O leader só vale com o Vim parado em modo normal ou visual.
    pub fn accepts_leader(&self) -> bool {
        self.vim.mode != Mode::Insert && self.vim.is_idle()
    }

    /// Devolve `true` se a tecla foi consumida.
    pub fn vim_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.diff.is_some() {
            return false;
        }
        let Some(key) = vim_key(k) else { return false };
        if matches!(key, Key::Char('p' | 'P'))
            && self.vim.mode != Mode::Insert
            && let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
        {
            self.vim.set_register(text);
        }
        let s = self.state.read(cx);
        let text = s.text().to_string();
        let (range, reversed) = s.selections().swap_remove(0);
        let page = (s.input_bounds().size.height / px(config(cx).editor.font_size * 1.5)) as usize;
        let out = self.vim.key(key, &View {
            text: &text,
            selection: range,
            reversed,
            page: page.max(2),
            tab: config(cx).editor.tab_size,
            comment: self.lang.comment,
        });
        if !out.handled {
            return false;
        }
        if key == Key::Esc {
            self.state.update(cx, |s, cx| s.dismiss_lsp_overlays(cx));
        }
        let (start, line) = {
            let s = self.state.read(cx);
            (s.selected_range().start, s.cursor_position().line as f64)
        };
        let edits = out.effects.iter().any(|e| matches!(e, Effect::Replace { .. }));
        let yanked = out.effects.iter().find_map(|e| match e {
            Effect::Yank(t) if !edits => Some(t.clone()),
            _ => None,
        });
        for e in out.effects {
            self.effect(e, window, cx);
        }
        let s = self.state.read(cx);
        if matches!(key, Key::Ctrl('d' | 'u' | 'f' | 'b') | Key::PageDown | Key::PageUp) {
            self.stride = Some(s.cursor_position().line as f64 - line);
        }
        if let Some(t) = yanked.filter(|t| !t.is_empty()) {
            // o texto copiado começa na seleção, no cursor ou no começo da linha
            let here = s.selected_range().start;
            let row = s.text().line_start_offset(s.cursor_position().line as usize);
            let found = [start, here, row].into_iter().find(|a| text.get(*a..).is_some_and(|r| r.starts_with(&t)));
            if let Some(a) = found {
                self.fx.borrow_mut().yank(a..a + t.len());
            }
        }
        cx.notify();
        true
    }

    fn effect(&mut self, e: Effect, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            Effect::Move(p) => self.state.update(cx, |s, cx| s.set_selected_range(p..p, cx)),
            Effect::Select { range, reversed } => {
                self.state.update(cx, |s, cx| s.set_selected_range_with_direction(range, reversed, cx))
            }
            Effect::Replace { range, text, cursor } => {
                if self.readonly {
                    return;
                }
                self.state.update(cx, |s, cx| {
                    s.set_selected_range(range, cx);
                    s.replace(text, window, cx);
                    s.set_selected_range(cursor..cursor, cx);
                })
            }
            Effect::Undo | Effect::Redo => {
                let action: Box<dyn Action> = match e {
                    Effect::Undo => Box::new(gpui_component::input::Undo),
                    _ => Box::new(gpui_component::input::Redo),
                };
                window.dispatch_action(action, cx);
                // desfazer pode deixar texto selecionado, o que viraria modo visual
                cx.defer_in(window, |d, _, cx| {
                    d.state.update(cx, |s, cx| {
                        let at = s.selected_range().start;
                        s.set_selected_range(at..at, cx);
                    })
                });
            }
            Effect::Yank(t) => cx.write_to_clipboard(ClipboardItem::new_string(t)),
            Effect::Save => self.save(window, cx),
            Effect::Close { force } => cx.emit(DocEvent::Close { force }),
            Effect::Open(p) => cx.emit(DocEvent::Open(p)),
            Effect::NextTab => cx.emit(DocEvent::NextTab),
            Effect::PrevTab => cx.emit(DocEvent::PrevTab),
            Effect::Hover => self.state.update(cx, |s, cx| s.show_hover(window, cx)),
            Effect::Definition => self.definition(window, cx),
            Effect::Message(m) => self.say(m, false, cx),
        }
    }
}

fn vim_key(k: &Keystroke) -> Option<Key> {
    let m = k.modifiers;
    if m.platform || (m.alt && k.key_char.is_none()) {
        return None;
    }
    Some(match k.key.as_str() {
        "escape" => Key::Esc,
        "enter" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "space" => Key::Char(' '),
        key if m.control => Key::Ctrl(key.chars().next().filter(|_| key.chars().count() == 1)?),
        key => {
            let s = k.key_char.as_deref().unwrap_or(key);
            let mut c = s.chars();
            let first = c.next()?;
            if c.next().is_some() {
                return None;
            }
            Key::Char(if m.shift && k.key_char.is_none() { first.to_ascii_uppercase() } else { first })
        }
    })
}

impl Render for Doc {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(d) = &self.diff {
            return d.clone().into_any_element();
        }
        self.slide(window, cx);
        let p = palette(cx);
        let cfg = config(cx);
        let (vim, animate) = (cfg.editor.vim, cfg.ui.animations);
        let ligatures = cfg.editor.ligatures;
        let look = Look {
            accent: hex(match self.vim.mode {
                Mode::Insert if vim => p.green,
                Mode::Normal => p.accent,
                _ if vim => p.magenta,
                _ => p.accent,
            }),
            yank: hex(p.orange),
            block: vim && self.vim.mode != Mode::Insert,
            smear: cfg.editor.smear_cursor,
            scope: cfg.editor.indent_scope,
            animate,
            font: crate::theme::mono_font(cx),
            size: px(cfg.editor.font_size),
            tab: cfg.editor.tab_size,
        };
        let (state, fx, me) = (self.state.clone(), self.fx.clone(), cx.weak_entity());
        let cmdline = self.vim.cmdline.clone().filter(|_| vim);
        let caret = || div().w(px(7.)).h(px(16.)).rounded(px(1.)).bg(hex(p.accent));
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        Editor::new(&self.state)
                            .size_full()
                            .h(relative(1.))
                            .appearance(false)
                            .bordered(false)
                            .readonly(self.readonly)
                            .font_features(features(ligatures)),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |area, _, window, cx| {
                                fx.borrow_mut().paint(area, &state, &look, window, cx);
                                // a mão na roda do mouse manda mais que a animação
                                window.on_mouse_event(move |e: &ScrollEvent, phase, _, cx| {
                                    if phase == DispatchPhase::Capture && area.contains(&e.position) {
                                        let _ = me.update(cx, |d, _| d.glide = None);
                                    }
                                });
                            },
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
            .when_some(cmdline, |s, (prefix, line)| {
                if prefix != ':' {
                    // busca: embaixo, para não cobrir o que se procura
                    return s.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(30.))
                            .px_3()
                            .border_t_1()
                            .border_color(hex(p.yellow).opacity(0.5))
                            .font_family(mono(cx))
                            .text_size(px(13.))
                            .child(glyph(icon::SEARCH, hex(p.yellow), cx))
                            .child(div().flex().items_center().child(line).child(caret())),
                    );
                }
                let popup = div()
                    .relative()
                    .w(px(460.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(40.))
                            .px_3()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(hex(p.accent).opacity(0.7))
                            .bg(hex(p.panel))
                            .shadow_lg()
                            .font_family(mono(cx))
                            .text_size(px(14.))
                            .child(glyph(icon::RIGHT, hex(p.accent), cx))
                            .child(div().flex().items_center().child(line).child(caret())),
                    )
                    .child(
                        div().absolute().top(px(-9.)).left_0().right_0().flex().justify_center().child(
                            div().px_2().rounded(px(4.)).bg(hex(p.panel)).text_size(px(12.)).text_color(hex(p.accent)).child("Comando"),
                        ),
                    );
                s.child(
                    div()
                        .absolute()
                        .top(relative(0.22))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(appear(popup, "cmdline", 14., cx)),
                )
            })
            .when(self.conflict, |s| {
                s.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(30.))
                        .px_3()
                        .bg(hex(p.yellow).opacity(0.14))
                        .text_size(px(12.))
                        .child(glyph(icon::WARNING, hex(p.yellow), cx))
                        .child("O arquivo mudou no disco; salvar agora sobrescreve a outra versão."),
                )
            })
            .into_any_element()
    }
}

// ---- provedores -----------------------------------------------------------------

/// Ponte entre o editor, o servidor LSP e a IA.
struct Link {
    doc: WeakEntity<Doc>,
    lang: Lang,
    file: RefCell<Option<PathBuf>>,
    client: RefCell<Option<Arc<Client>>>,
    version: Cell<i32>,
    sent: RefCell<Rope>,
    debounce: Cell<u64>,
}

impl Link {
    fn sync(&self, text: &Rope) {
        let (client, file) = (self.client.borrow(), self.file.borrow());
        let (Some(client), Some(file)) = (&*client, &*file) else { return };
        if *self.sent.borrow() == *text {
            return;
        }
        self.version.set(self.version.get() + 1);
        client.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": lsp::uri(file), "version": self.version.get()},
                "contentChanges": [{"text": text.to_string()}],
            }),
        );
        *self.sent.borrow_mut() = text.clone();
    }

    fn at(
        &self,
        method: &str,
        text: &Rope,
        offset: usize,
        mut params: Value,
    ) -> Option<futures::channel::oneshot::Receiver<Result<Value>>> {
        self.sync(text);
        let (client, file) = (self.client.borrow(), self.file.borrow());
        let (client, file) = (client.as_ref()?, file.as_ref()?);
        params["textDocument"] = json!({"uri": lsp::uri(file)});
        params["position"] = json!(text.offset_to_position(offset));
        Some(client.request(method, params))
    }
}

/// O servidor pode responder com uma posição, várias, ou links.
fn locations(v: Value) -> Vec<lsp_types::LocationLink> {
    let list = match v {
        Value::Array(l) => l,
        Value::Null => vec![],
        one => vec![one],
    };
    list.into_iter()
        .filter_map(|v| {
            serde_json::from_value::<lsp_types::LocationLink>(v.clone()).ok().or_else(|| {
                let l: lsp_types::Location = serde_json::from_value(v).ok()?;
                Some(lsp_types::LocationLink {
                    origin_selection_range: None,
                    target_uri: l.uri,
                    target_range: l.range,
                    target_selection_range: l.range,
                })
            })
        })
        .collect()
}

impl CompletionProvider for Link {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let empty = || Ok(CompletionResponse::Array(vec![]));
        let Some(reply) = self.at("textDocument/completion", text, offset, json!({"context": trigger})) else {
            return Task::ready(empty());
        };
        cx.background_spawn(async move {
            match reply.await {
                Ok(Ok(v)) if !v.is_null() => Ok(serde_json::from_value(v)?),
                _ => empty(),
            }
        })
    }

    fn inline_completion(
        &self,
        rope: &Rope,
        offset: usize,
        _: InlineCompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<InlineCompletionResponse>> {
        let cfg = config(cx).ai.completion.clone();
        let name = self.doc.upgrade().map(|d| d.read(cx).title.clone()).unwrap_or_default();
        let typing = self.doc.upgrade().is_some_and(|d| {
            let d = d.read(cx);
            !d.readonly && (!config(cx).editor.vim || d.vim.mode == Mode::Insert)
        });
        if !cfg.enabled || !typing || completion::is_sensitive(&name) {
            return Task::ready(Ok(InlineCompletionResponse::Array(vec![])));
        }
        let req = completion::Request::new(name, self.lang.name, &rope.to_string(), offset);
        cx.background_spawn(async move {
            let text = completion::complete(&cfg, &req)?;
            let items = if text.is_empty() {
                vec![]
            } else {
                vec![InlineCompletionItem {
                    insert_text: text,
                    filter_text: None,
                    range: None,
                    command: None,
                    insert_text_format: None,
                }]
            };
            Ok(InlineCompletionResponse::Array(items))
        })
    }

    fn inline_completion_debounce(&self) -> Duration {
        Duration::from_millis(self.debounce.get())
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, cx: &mut App) -> bool {
        config(cx).editor.autocomplete
            && self.client.borrow().is_some()
            && new_text.chars().last().is_some_and(|c| c.is_alphanumeric() || "_.$<:@/\"'-{|".contains(c))
    }
}

impl HoverProvider for Link {
    fn hover(&self, text: &Rope, offset: usize, _: &mut Window, cx: &mut App) -> Task<Result<Option<lsp_types::Hover>>> {
        let Some(reply) = self.at("textDocument/hover", text, offset, json!({})) else {
            return Task::ready(Ok(None));
        };
        cx.background_spawn(async move { Ok(serde_json::from_value(reply.await??)?) })
    }
}

impl DefinitionProvider for Link {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<lsp_types::LocationLink>>> {
        let Some(reply) = self.at("textDocument/definition", text, offset, json!({})) else {
            return Task::ready(Ok(vec![]));
        };
        cx.background_spawn(async move { Ok(locations(reply.await??)) })
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        if let (Some(c), Some(f)) = (&*self.link.client.borrow(), &*self.link.file.borrow()) {
            c.notify("textDocument/didClose", json!({"textDocument": {"uri": lsp::uri(f)}}));
        }
    }
}
