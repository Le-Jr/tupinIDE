//! Tela de diff: duas colunas ou uma, com realce de sintaxe, de palavra e trechos dobrados.

use crate::editor::DocEvent;
use crate::fx::Glide;
use crate::theme::{change, config, hex, mono, palette};
use crate::ui::{file_icon, glyph, icon, icon_button};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui_component::input::Rope;
use gpui_component::ActiveTheme as _;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tupin_core::diff::Diff;
use tupin_core::git::{self, FileStatus};
use tupin_core::{lang, theme::Palette};

const ROW: f32 = 22.;
/// Linhas iguais mostradas em volta de cada mudança.
const CONTEXT: usize = 3;
const FLASH: Duration = Duration::from_millis(700);
const ENTER: Duration = Duration::from_millis(380);
const MAX_HIGHLIGHT: usize = 1_000_000;

type Styles = Vec<Vec<(Range<usize>, HighlightStyle)>>;

#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// Linhas iguais escondidas: bloco e quantidade.
    Fold(usize, usize),
    Line { old: Option<usize>, new: Option<usize>, change: Option<usize> },
}

pub struct DiffView {
    top: PathBuf,
    pub file: FileStatus,
    /// Já não há nada a commitar neste arquivo.
    clean: bool,
    data: Option<Arc<Diff>>,
    text: (String, String),
    styles: (Styles, Styles),
    themed: &'static str,
    error: Option<String>,
    loads: usize,
    open: BTreeSet<usize>,
    rows: Vec<Row>,
    /// `rows` foi montado para duas colunas.
    two: bool,
    /// Primeira linha da lista de cada mudança.
    marks: Vec<(usize, usize)>,
    at: Option<usize>,
    flash: Option<Instant>,
    shown: Instant,
    glide: Option<Glide>,
    scroll: UniformListScrollHandle,
    shift: Pixels,
    width: Rc<Cell<Pixels>>,
    focus: FocusHandle,
}

impl EventEmitter<DocEvent> for DiffView {}

/// Linhas da tela para um diff já calculado.
fn layout(d: &Diff, split: bool, open: &BTreeSet<usize>) -> (Vec<Row>, Vec<(usize, usize)>) {
    let (mut rows, mut marks) = (vec![], vec![]);
    for (n, b) in d.blocks.iter().enumerate() {
        if b.changed {
            let start = rows.len();
            let change = Some(marks.len());
            if split {
                rows.extend((0..b.old.len().max(b.new.len())).map(|i| Row::Line {
                    old: (i < b.old.len()).then(|| b.old.start + i),
                    new: (i < b.new.len()).then(|| b.new.start + i),
                    change,
                }));
            } else {
                rows.extend(b.old.clone().map(|l| Row::Line { old: Some(l), new: None, change }));
                rows.extend(b.new.clone().map(|l| Row::Line { old: None, new: Some(l), change }));
            }
            marks.push((start, rows.len() - start));
            continue;
        }
        let len = b.old.len();
        let head = if n == 0 { 0 } else { CONTEXT };
        let tail = if n + 1 == d.blocks.len() { 0 } else { CONTEXT };
        let hidden = len.saturating_sub(head + tail);
        // dobrar duas linhas não economiza nada
        let fold = hidden > 2 && !open.contains(&n);
        let line = |i: usize| Row::Line { old: Some(b.old.start + i), new: Some(b.new.start + i), change: None };
        if fold {
            rows.extend((0..head).map(line));
            rows.push(Row::Fold(n, hidden));
            rows.extend((len - tail..len).map(line));
        } else {
            rows.extend((0..len).map(line));
        }
    }
    (rows, marks)
}

fn highlight(lines: &[String], grammar: &str, theme: &HighlightTheme) -> Styles {
    let text = lines.join("\n");
    let mut out: Styles = vec![vec![]; lines.len()];
    if text.len() > MAX_HIGHLIGHT || text.is_empty() {
        return out;
    }
    let mut h = SyntaxHighlighter::new(grammar);
    h.update(None, &Rope::from(text.as_str()), Some(Duration::from_secs(2)));
    let (mut line, mut start) = (0, 0);
    for (r, style) in h.styles(&(0..text.len()), theme) {
        // um trecho pode atravessar linhas, como num comentário longo
        while line < lines.len() && start + lines[line].len() < r.start {
            start += lines[line].len() + 1;
            line += 1;
        }
        let (mut l, mut s) = (line, start);
        while l < lines.len() && s < r.end {
            let e = s + lines[l].len();
            let (a, b) = (r.start.max(s), r.end.min(e));
            if a < b {
                out[l].push((a - s..b - s, style));
            }
            s = e + 1;
            l += 1;
        }
    }
    out
}

impl DiffView {
    pub fn new(top: PathBuf, file: FileStatus, cx: &mut Context<Self>) -> Self {
        let mut d = DiffView {
            top,
            file,
            clean: false,
            data: None,
            text: Default::default(),
            styles: Default::default(),
            themed: "",
            error: None,
            loads: 0,
            open: BTreeSet::new(),
            rows: vec![],
            two: false,
            marks: vec![],
            at: None,
            flash: None,
            shown: Instant::now(),
            glide: None,
            scroll: UniformListScrollHandle::new(),
            shift: px(0.),
            width: Rc::default(),
            focus: cx.focus_handle(),
        };
        d.load(cx);
        d
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }
    pub fn path(&self) -> PathBuf {
        self.top.join(&self.file.path)
    }
    pub fn counts(&self) -> Option<(usize, usize)> {
        self.data.as_ref().map(|d| (d.added, d.removed))
    }

    /// O estado do git mudou: `None` quando o arquivo saiu da lista de alterações.
    pub fn sync(&mut self, file: Option<FileStatus>, cx: &mut Context<Self>) {
        self.clean = file.is_none();
        if let Some(f) = file {
            self.file = f;
        }
        self.load(cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.loads += 1;
        let (run, top, file) = (self.loads, self.top.clone(), self.file.clone());
        let (before, tab) = (self.text.clone(), config(cx).editor.tab_size);
        let first = self.data.is_none();
        let work = cx.background_spawn(async move {
            let text = git::versions(&top, &file).map_err(|e| format!("{e:#}"))?;
            if text == before && !first {
                return Ok(None);
            }
            let d = Diff::new(&text.0, &text.1, tab);
            Ok::<_, String>(Some((text, d)))
        });
        cx.spawn(async move |this, cx| {
            let r = work.await;
            let _ = this.update(cx, |v, cx| {
                if v.loads != run {
                    return;
                }
                match r {
                    Err(e) => v.error = Some(e),
                    Ok(None) => v.error = None,
                    Ok(Some((text, d))) => {
                        v.error = None;
                        v.text = text;
                        // os números dos blocos mudaram
                        v.open.clear();
                        v.data = Some(Arc::new(d));
                        v.themed = "";
                        v.layout(cx);
                        if first {
                            v.shown = Instant::now();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Arquivo novo ou removido não tem com o que comparar lado a lado.
    fn split(&self, cx: &App) -> bool {
        let both = self.data.as_ref().is_some_and(|d| !d.old.is_empty() && !d.new.is_empty());
        let w = self.width.get();
        config(cx).editor.diff_side_by_side && both && (w.is_zero() || w > px(560.))
    }

    fn layout(&mut self, cx: &App) {
        if let Some(d) = &self.data {
            self.two = self.split(cx);
            (self.rows, self.marks) = layout(d, self.two, &self.open);
            self.at = self.at.filter(|i| *i < self.marks.len());
        }
    }

    fn colorize(&mut self, cx: &mut Context<Self>) {
        let p = palette(cx);
        let Some(d) = self.data.clone().filter(|_| self.themed != p.id) else { return };
        self.themed = p.id;
        let run = self.loads;
        let grammar = lang::detect(&self.file.path).grammar;
        let theme = cx.theme().highlight_theme.clone();
        let work = cx.background_spawn(async move {
            (highlight(&d.old, grammar, &theme), highlight(&d.new, grammar, &theme))
        });
        cx.spawn(async move |this, cx| {
            let s = work.await;
            let _ = this.update(cx, |v, cx| {
                if v.loads == run || v.data.as_ref().is_some_and(|d| d.new.len() == s.1.len() && d.old.len() == s.0.len()) {
                    v.styles = s;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- navegação ----------------------------------------------------------------

    fn handle(&self) -> ScrollHandle {
        self.scroll.0.borrow().base_handle.clone()
    }

    fn scroll_to(&mut self, y: f32, cx: &mut Context<Self>) {
        let h = self.handle();
        let from = h.offset().y.as_f32() as f64;
        let to = (-y).clamp(-h.max_offset().y.as_f32().max(0.), 0.) as f64;
        let smooth = config(cx).ui.animations && config(cx).editor.smooth_scroll;
        if smooth {
            self.glide = Some(Glide::new(from, to));
        } else {
            h.set_offset(point(px(0.), px(to as f32)));
        }
        cx.notify();
    }

    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.marks.len() as isize;
        if n == 0 {
            return;
        }
        let to = match self.at {
            Some(i) => (i as isize + by).rem_euclid(n),
            None if by > 0 => 0,
            None => n - 1,
        } as usize;
        self.at = Some(to);
        self.flash = Some(Instant::now());
        let (row, len) = self.marks[to];
        let height = self.handle().bounds().size.height.as_f32();
        let free = (height - len as f32 * ROW).max(0.) / 2.;
        self.scroll_to(row as f32 * ROW - free.min(height * 0.35), cx);
    }

    fn scroll_rows(&mut self, rows: f32, cx: &mut Context<Self>) {
        let y = self.glide.take().map_or(self.handle().offset().y.as_f32(), |g| g.now().0 as f32);
        self.scroll_to(-y + rows * ROW, cx);
    }

    fn toggle_split(&mut self, split: bool, cx: &mut Context<Self>) {
        if let Err(e) = change(cx, |c| c.editor.diff_side_by_side = split) {
            cx.emit(DocEvent::Message { text: format!("Não foi possível gravar a configuração: {e}"), error: true });
        }
        self.layout(cx);
        if split && !self.two {
            cx.emit(DocEvent::Message { text: "Sem espaço ou sem outro lado para mostrar duas colunas; alargue a área.".into(), error: false });
        }
        cx.notify();
    }

    fn open_file(&self, line: Option<usize>, cx: &mut Context<Self>) {
        let at = line.or_else(|| {
            let d = self.data.as_ref()?;
            let b = d.blocks.iter().filter(|b| b.changed).nth(self.at.unwrap_or(0))?;
            Some(b.new.start)
        });
        if self.path().is_file() {
            cx.emit(DocEvent::Goto(self.path(), at.unwrap_or(0) as u32, 0));
        }
    }

    /// Copia o lado novo da mudança atual, com os tabs originais.
    fn copy(&self, cx: &mut Context<Self>) {
        let Some(d) = &self.data else { return };
        let Some(b) = d.blocks.iter().filter(|b| b.changed).nth(self.at.unwrap_or(0)) else { return };
        let (text, r) = if b.new.is_empty() { (&self.text.0, &b.old) } else { (&self.text.1, &b.new) };
        let part: Vec<_> = text.lines().skip(r.start).take(r.len()).collect();
        cx.write_to_clipboard(ClipboardItem::new_string(part.join("\n")));
        cx.emit(DocEvent::Message { text: crate::studio::plural(part.len(), "linha copiada").replace("linha copiadas", "linhas copiadas"), error: false });
    }

    fn stage(&self, cx: &mut Context<Self>) {
        let undo = self.file.staged() && !self.file.unstaged();
        cx.emit(DocEvent::Stage(self.file.path.clone(), !undo));
    }

    /// Devolve `true` se a tecla foi consumida.
    pub fn key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = k.modifiers;
        if m.alt || m.platform {
            return false;
        }
        let page = (self.handle().bounds().size.height.as_f32() / ROW).max(4.);
        match (k.key.as_str(), m.control, m.shift) {
            ("c", true, false) | ("y", false, false) => self.copy(cx),
            ("d", true, false) => self.scroll_rows(page / 2., cx),
            ("u", true, false) => self.scroll_rows(-page / 2., cx),
            (_, true, _) => return false,
            ("n", _, false) | ("f7", _, false) | ("]", ..) => self.step(1, cx),
            ("n", _, true) | ("f7", _, true) | ("[", ..) => self.step(-1, cx),
            ("j" | "down", _, false) => self.scroll_rows(3., cx),
            ("k" | "up", _, false) => self.scroll_rows(-3., cx),
            ("pagedown", ..) => self.scroll_rows(page - 2., cx),
            ("pageup", ..) => self.scroll_rows(2. - page, cx),
            ("g", _, false) | ("home", ..) => self.scroll_to(0., cx),
            ("g", _, true) | ("end", ..) => self.scroll_to(f32::MAX, cx),
            ("v", _, false) => self.toggle_split(!config(cx).editor.diff_side_by_side, cx),
            ("s", _, false) if !self.clean => self.stage(cx),
            ("enter" | "o", _, false) => self.open_file(None, cx),
            _ => return false,
        }
        true
    }

    // ---- desenho --------------------------------------------------------------------

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let (g, c) = file_icon(&self.file.path, cx);
        let name = crate::studio::folder(&self.file.path);
        let dir = self.file.path.parent().map(|d| d.display().to_string()).unwrap_or_default();
        let (label, tone) = match self.file.letter() {
            _ if self.clean => ("sem mudanças", p.muted),
            'N' | 'A' => ("novo", p.green),
            'D' => ("removido", p.red),
            'R' => ("renomeado", p.magenta),
            'U' => ("em conflito", p.red),
            _ => ("modificado", p.yellow),
        };
        let (added, removed) = self.counts().unwrap_or_default();
        let n = self.marks.len();
        let place = match self.at {
            Some(i) => format!("{} de {n}", i + 1),
            None => crate::studio::plural(n, "mudança"),
        };
        let split = self.two;
        let view = |id: &'static str, label: &'static str, on: bool, v: bool| {
            div()
                .id(id)
                .px_2()
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .text_size(px(12.))
                .cursor_pointer()
                .when(on, |s| s.bg(hex(p.border)).text_color(hex(p.fg)))
                .when(!on, |s| s.text_color(hex(p.muted)).hover(|s| s.text_color(hex(p.fg))))
                .child(label)
                .on_click(cx.listener(move |d, _, _, cx| d.toggle_split(v, cx)))
        };
        let staged = self.file.staged() && !self.file.unstaged();
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py(px(7.))
            .border_b_1()
            .border_color(hex(p.border))
            .text_size(px(13.))
            .child(glyph(g, c, cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
            .when(!dir.is_empty(), |s| s.child(div().text_size(px(12.)).text_color(hex(p.muted)).child(dir)))
            .child(
                div().px_1p5().rounded(px(4.)).bg(hex(tone).opacity(0.16)).text_color(hex(tone)).text_size(px(11.)).child(label),
            )
            .child(counts(added, removed, cx))
            .child(meter(added, removed, p))
            .child(div().flex_1())
            .when(n > 0, |s| {
                s.child(div().text_size(px(12.)).text_color(hex(p.muted)).child(place))
                    .child(icon_button("diff-prev", icon::UP, "Mudança anterior (Shift+N)", cx).on_click(cx.listener(|d, _, _, cx| d.step(-1, cx))))
                    .child(icon_button("diff-next", icon::ARROW_DOWN, "Próxima mudança (N)", cx).on_click(cx.listener(|d, _, _, cx| d.step(1, cx))))
            })
            .child(
                div()
                    .flex()
                    .p(px(2.))
                    .rounded(px(7.))
                    .bg(hex(p.raised))
                    .child(view("diff-split", "Lado a lado", split, true))
                    .child(view("diff-one", "Unificado", !split, false)),
            )
            .when(!self.clean, |s| {
                s.child(
                    icon_button(
                        "diff-stage",
                        if staged { icon::MINUS } else { icon::ADD },
                        if staged { "Retirar do commit (S)" } else { "Preparar para o commit (S)" },
                        cx,
                    )
                    .on_click(cx.listener(|d, _, _, cx| d.stage(cx))),
                )
            })
            .child(
                icon_button("diff-open", icon::OPEN, "Abrir o arquivo (Enter)", cx)
                    .on_click(cx.listener(|d, _, _, cx| d.open_file(None, cx))),
            )
    }

    /// Um lado de uma linha: número, sinal e código.
    fn cell(&self, d: &Diff, old: bool, line: Option<usize>, change: bool, both: bool, cx: &App) -> Div {
        let p = palette(cx);
        let Some(n) = line else {
            return div().size_full().bg(pattern_slash(hex(p.border).opacity(0.55), 1., 7.));
        };
        let tone = hex(if old { p.red } else { p.green });
        let (text, styles, marks) = if old {
            (&d.old[n], self.styles.0.get(n), d.old_marks.get(&n))
        } else {
            (&d.new[n], self.styles.1.get(n), d.new_marks.get(&n))
        };
        // o realce pode chegar atrasado em relação ao texto
        let fits = |r: &Range<usize>| r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end);
        let base = styles.into_iter().flatten().filter(|(r, _)| fits(r)).cloned();
        let word = HighlightStyle { background_color: Some(tone.opacity(0.34)), ..Default::default() };
        let marks = marks.into_iter().flatten().filter(|_| change).map(|r| (r.clone(), word));
        let code = StyledText::new(text.clone()).with_highlights(combine_highlights(base, marks).collect::<Vec<_>>());
        let number = |n: Option<usize>| {
            div()
                .flex_none()
                .w(px(40.))
                .flex()
                .justify_end()
                .text_color(if change { tone } else { hex(p.comment) })
                .text_size(px(config(cx).editor.font_size - 2.))
                .children(n.map(|n| (n + 1).to_string()))
        };
        div()
            .flex()
            .items_center()
            .size_full()
            .when(change, |s| s.bg(tone.opacity(0.11)))
            .when(both, |s| s.child(number(if old { Some(n) } else { None })))
            .child(number(if both && old { None } else { Some(n) }))
            .child(
                div().flex_none().w(px(22.)).flex().justify_center().text_color(tone).when(change, |s| s.child(if old { "−" } else { "+" })),
            )
            .child(
                div().flex_1().min_w_0().h_full().overflow_hidden().child(
                    div().h_full().flex().items_center().whitespace_nowrap().ml(-self.shift).child(code),
                ),
            )
    }

    fn line(&self, i: usize, split: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let d = self.data.clone()?;
        let (id, row) = (i, self.rows.get(i)?.clone());
        let delay = (i as f32 + self.handle().offset().y.as_f32() / ROW).max(0.) * 0.012;
        let k = ((self.shown.elapsed().as_secs_f32() - delay) / 0.16).clamp(0., 1.);
        let k = if config(cx).ui.animations && self.shown.elapsed() < ENTER * 2 { k } else { 1. };
        let base = div().id(id).relative().flex().w_full().h(px(ROW)).opacity(k);
        Some(match row {
            Row::Fold(block, n) => base
                .items_center()
                .gap_2()
                .px_3()
                .cursor_pointer()
                .bg(hex(p.blue).opacity(0.07))
                .text_color(hex(p.muted))
                .text_size(px(12.))
                .hover(|s| s.bg(hex(p.blue).opacity(0.16)).text_color(hex(p.fg)))
                .child(glyph(icon::UNFOLD, hex(p.blue), cx))
                .child(format!("{n} linhas iguais"))
                .on_click(cx.listener(move |d, _, _, cx| {
                    d.open.insert(block);
                    d.layout(cx);
                    cx.notify();
                }))
                .into_any_element(),
            Row::Line { old, new, change } => {
                let current = change.is_some() && change == self.at;
                let glow = self.flash.filter(|_| current).map_or(0., |t| 1. - (t.elapsed().as_secs_f32() / FLASH.as_secs_f32()).min(1.));
                let target = new.or_else(|| {
                    // linha removida: vai para onde ela estava
                    d.blocks.iter().find(|b| b.changed && old.is_some_and(|o| b.old.contains(&o))).map(|b| b.new.start)
                });
                let c = change.is_some();
                let base = if split {
                    base.child(div().flex_1().min_w_0().h_full().child(self.cell(&d, true, old, c, false, cx)))
                        .child(div().flex_none().w(px(1.)).h_full().bg(hex(p.border)))
                        .child(div().flex_1().min_w_0().h_full().child(self.cell(&d, false, new, c, false, cx)))
                } else if c {
                    base.child(self.cell(&d, new.is_none(), old.or(new), true, true, cx))
                } else {
                    // igual nos dois lados: mostra os dois números
                    let cell = self.cell(&d, false, new, false, false, cx);
                    let n = old.map(|n| (n + 1).to_string()).unwrap_or_default();
                    base.child(
                        div()
                            .flex_none()
                            .w(px(40.))
                            .flex()
                            .items_center()
                            .justify_end()
                            .text_color(hex(p.comment))
                            .text_size(px(config(cx).editor.font_size - 2.))
                            .child(n),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(cell))
                };
                base.when(current, |s| {
                    s.child(div().absolute().left_0().top_0().w(px(3.)).h_full().bg(hex(p.accent)))
                        .when(glow > 0., |s| s.child(div().absolute().inset_0().bg(hex(p.accent).opacity(0.22 * glow))))
                })
                .hover(|s| s.bg(hex(p.raised).opacity(0.5)))
                .on_click(cx.listener(move |d, e: &ClickEvent, window, cx| {
                    d.focus(window, cx);
                    if let Some(c) = change {
                        d.at = Some(c);
                    }
                    if e.click_count() == 2 {
                        d.open_file(target, cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
            }
        })
    }

    /// Faixa à direita com todas as mudanças do arquivo.
    fn overview(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let total = self.rows.len().max(1) as f32;
        let ticks: Vec<(f32, f32, u32)> = self
            .marks
            .iter()
            .map(|(row, len)| {
                let kind = self.rows[*row..row + len].iter().fold((false, false), |(o, n), r| match r {
                    Row::Line { old, new, .. } => (o | old.is_some(), n | new.is_some()),
                    _ => (o, n),
                });
                let c = match kind {
                    (true, true) => p.yellow,
                    (true, false) => p.red,
                    _ => p.green,
                };
                (*row as f32 / total, *len as f32 / total, c)
            })
            .collect();
        let h = self.handle();
        let area: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let seen = area.clone();
        div()
            .id("overview")
            .flex_none()
            .w(px(12.))
            .h_full()
            .border_l_1()
            .border_color(hex(p.border))
            .cursor_pointer()
            .child(
                canvas(
                    move |b, _, _| seen.set(b),
                    move |b, _, window, _| {
                        let full = b.size.height.as_f32();
                        let (view, max) = (h.bounds().size.height.as_f32(), h.max_offset().y.as_f32());
                        if max > 1. {
                            let at = Bounds::new(
                                b.origin + point(px(0.), px(-h.offset().y.as_f32() / (view + max) * full)),
                                size(b.size.width, px(view / (view + max) * full)),
                            );
                            window.paint_quad(fill(at, hex(p.muted).opacity(0.18)));
                        }
                        let full = full.min(total * ROW);
                        for (y, len, c) in &ticks {
                            let r = Bounds::new(
                                b.origin + point(px(3.), px(y * full)),
                                size(px(6.), px((len * full).max(3.))),
                            );
                            window.paint_quad(fill(r, hex(*c)).corner_radii(px(1.5)));
                        }
                    },
                )
                .size_full(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(move |d, e: &MouseDownEvent, _, cx| {
                let b = area.get();
                let k = (e.position.y - b.top()).as_f32() / b.size.height.as_f32().max(1.);
                let view = d.handle().bounds().size.height.as_f32();
                d.scroll_to(k * d.rows.len() as f32 * ROW - view / 2., cx);
            }))
    }
}

/// `+12 −3` nas cores do git.
pub fn counts(added: usize, removed: usize, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .flex()
        .flex_none()
        .gap_1p5()
        .font_family(mono(cx))
        .text_size(px(11.))
        .when(added > 0, |s| s.child(div().text_color(hex(p.green)).child(format!("+{added}"))))
        .when(removed > 0, |s| s.child(div().text_color(hex(p.red)).child(format!("−{removed}"))))
}

/// Cinco quadradinhos com a proporção entre somado e removido.
fn meter(added: usize, removed: usize, p: &Palette) -> Div {
    let total = (added + removed).max(1);
    let mut green = (added * 5).div_ceil(total).min(5);
    if removed > 0 && green == 5 {
        green = 4;
    }
    let filled = if added + removed == 0 { 0 } else { 5 };
    div().flex().flex_none().gap(px(2.)).children((0..5).map(move |i| {
        let c = if i >= filled { p.border } else if i < green { p.green } else { p.red };
        div().size(px(7.)).rounded(px(2.)).bg(hex(c))
    }))
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        self.colorize(cx);
        if let Some(g) = self.glide {
            let (y, done) = g.now();
            self.handle().set_offset(point(px(0.), px(y as f32)));
            if done {
                self.glide = None;
            }
        }
        if self.flash.is_some_and(|t| t.elapsed() > FLASH) {
            self.flash = None;
        }
        let animated = config(cx).ui.animations;
        if self.glide.is_some() || animated && (self.flash.is_some() || self.shown.elapsed() < ENTER * 2) {
            window.request_animation_frame();
        }
        // a largura e a configuração mudam por fora: as linhas têm de acompanhar
        if self.two != self.split(cx) {
            self.layout(cx);
        }
        let split = self.two;
        let drawn = self.rows.len();
        let (width, me) = (self.width.clone(), cx.weak_entity());
        let note = match (&self.error, &self.data) {
            (Some(e), _) => Some((icon::WARNING, e.clone())),
            (_, None) => Some((icon::GIT, "Comparando…".to_string())),
            (_, Some(d)) if d.changes() == 0 => Some((
                icon::CHECK,
                if self.clean { "Tudo commitado: o arquivo está igual ao último commit." } else { "O texto é igual; mudou só o nome, a permissão ou o fim de linha." }.to_string(),
            )),
            _ => None,
        };
        div()
            .id("diff")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .child(self.header(cx))
            .when_some(note, |s, (g, text)| {
                s.child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .text_size(px(13.))
                        .text_color(hex(p.muted))
                        .child(glyph(g, hex(p.accent), cx).text_size(px(34.)))
                        .child(text),
                )
            })
            .when(self.error.is_none() && self.data.as_ref().is_some_and(|d| d.changes() > 0), |s| {
                s.child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .font_family(mono(cx))
                        .font_features(crate::theme::features(config(cx).editor.ligatures))
                        .text_size(px(config(cx).editor.font_size))
                        .child(
                            canvas(
                                move |b, _, cx| {
                                    // redesenha: pode ter ficado estreito demais para duas colunas
                                    if width.replace(b.size.width) != b.size.width {
                                        let me = me.clone();
                                        cx.defer(move |cx| {
                                            let _ = me.update(cx, |_, cx| cx.notify());
                                        });
                                    }
                                },
                                |_, _, _, _| (),
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            div()
                                .id("diff-body")
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .on_scroll(cx.listener(|d, e: &ScrollEvent, _, cx| {
                                    d.glide = None;
                                    let delta = e.delta.pixel_delta(px(ROW));
                                    let x = if e.modifiers.shift { delta.y } else { delta.x };
                                    if !x.is_zero() {
                                        let longest = d.data.as_ref().map_or(0, |d| {
                                            d.old.iter().chain(&d.new).map(String::len).max().unwrap_or(0)
                                        });
                                        let max = px(longest as f32 * config(cx).editor.font_size * 0.6);
                                        d.shift = (d.shift - x).clamp(px(0.), max);
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    uniform_list(
                                        "diff-rows",
                                        drawn,
                                        cx.processor(move |d, range: Range<usize>, _, cx| {
                                            range.filter_map(|i| d.line(i, split, cx)).collect()
                                        }),
                                    )
                                    .track_scroll(&self.scroll)
                                    .size_full(),
                                ),
                        )
                        .child(self.overview(cx)),
                )
            })
    }
}

/// Nome da aba de um diff.
pub fn title(path: &Path) -> String {
    format!("{} (diff)", crate::studio::folder(path))
}

#[cfg(test)]
impl DiffView {
    /// Duas colunas, e quantas linhas mostram só o lado antigo.
    pub fn shape(&self) -> (bool, usize) {
        let gone = self.rows.iter().filter(|r| matches!(r, Row::Line { old: Some(_), new: None, .. })).count();
        (self.two, gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sample() -> Diff {
        let old: String = (0..40).map(|i| format!("linha {i}\n")).collect();
        let new = old.replace("linha 20\n", "linha vinte\nextra\n");
        Diff::new(&old, &new, 2)
    }

    #[test]
    fn folds_unchanged_lines_and_expands() {
        let d = sample();
        let (rows, marks) = layout(&d, true, &BTreeSet::new());
        assert_eq!(rows[0], Row::Fold(0, 17));
        assert_eq!(marks, [(4, 2)]);
        assert_eq!(rows[5], Row::Line { old: None, new: Some(21), change: Some(0) });
        assert_eq!(rows.len(), 1 + 3 + 2 + 3 + 1);
        let (rows, marks) = layout(&d, false, &BTreeSet::from([0, 2]));
        assert_eq!((rows.len(), marks[0]), (42, (20, 3)));
    }

    #[test]
    fn highlight_is_split_by_line() {
        let lines = ["/* um".to_string(), "dois */ let é = 1;".to_string()];
        let s = highlight(&lines, "javascript", &HighlightTheme::default_dark());
        assert!(s[0].iter().all(|(r, _)| r.end <= 5) && !s[0].is_empty());
        assert!(s[1].iter().all(|(r, _)| lines[1].is_char_boundary(r.start) && lines[1].is_char_boundary(r.end)));
    }
}
