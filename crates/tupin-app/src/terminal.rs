//! Terminal integrado: emulação do alacritty, desenho do GPUI.

use crate::theme::{config, hex, mono_font, palette};
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::*;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use tupin_core::theme::Palette;

#[derive(Clone)]
struct Listener(UnboundedSender<TermEvent>);
impl EventListener for Listener {
    fn send_event(&self, e: TermEvent) {
        let _ = self.0.unbounded_send(e);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Size {
    cols: usize,
    rows: usize,
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub enum TerminalEvent {
    Closed,
}

pub struct Terminal {
    pub title: String,
    pub focus: FocusHandle,
    term: Arc<FairMutex<Term<Listener>>>,
    tx: EventLoopSender,
    size: Size,
    cell: gpui::Size<Pixels>,
    origin: Point<Pixels>,
    scroll: f32,
    selecting: bool,
}

impl EventEmitter<TerminalEvent> for Terminal {}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
    }
}

impl Terminal {
    pub fn spawn(cwd: &Path, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let size = Size { cols: 80, rows: 24 };
        let (tx, mut rx) = unbounded();
        let listener = Listener(tx);
        let cfg = config(cx);
        let shell = (!cfg.terminal.shell.is_empty()).then(|| Shell::new(cfg.terminal.shell.clone(), vec![]));
        let env = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "TupinIDE")];
        let options = Options {
            shell,
            working_directory: Some(cwd.into()),
            env: env.map(|(k, v)| (k.to_string(), v.to_string())).into(),
            ..Default::default()
        };
        let term = Term::new(TermConfig::default(), &size, listener.clone());
        let term = Arc::new(FairMutex::new(term));
        let pty = tty::new(&options, window_size(size, 8., 16.), 0)?;
        let events = EventLoop::new(term.clone(), listener, pty, false, false)?;
        let tx = events.channel();
        events.spawn();

        Ok(cx.new(|cx| {
            cx.spawn(async move |this: WeakEntity<Self>, cx| {
                while let Some(e) = rx.next().await {
                    if this.update(cx, |t, cx| t.on_event(e, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Terminal {
                title: "shell".into(),
                focus: cx.focus_handle(),
                term,
                tx,
                size,
                cell: gpui::size(px(8.), px(16.)),
                origin: Point::default(),
                scroll: 0.,
                selecting: false,
            }
        }))
    }

    fn on_event(&mut self, e: TermEvent, cx: &mut Context<Self>) {
        match e {
            TermEvent::Title(t) => self.title = t,
            TermEvent::ResetTitle => self.title = "shell".into(),
            TermEvent::PtyWrite(s) => self.write(s.into_bytes()),
            TermEvent::ClipboardStore(_, s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
            TermEvent::ColorRequest(i, reply) => {
                let c = Rgba::from(ansi(Color::Indexed(i.min(255) as u8), palette(cx)));
                let byte = |v: f32| (v * 255.) as u8;
                let rgb = alacritty_terminal::vte::ansi::Rgb { r: byte(c.r), g: byte(c.g), b: byte(c.b) };
                self.write(reply(rgb).into_bytes());
            }
            TermEvent::TextAreaSizeRequest(reply) => {
                let s = window_size(self.size, self.cell.width.as_f32(), self.cell.height.as_f32());
                self.write(reply(s).into_bytes());
            }
            TermEvent::Exit | TermEvent::ChildExit(_) => cx.emit(TerminalEvent::Closed),
            // leitura da área de transferência por programas do terminal fica bloqueada
            _ => {}
        }
        cx.notify();
    }

    fn write(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.tx.send(Msg::Input(bytes.into()));
        }
    }

    /// Digita um texto; `run` acrescenta Enter.
    pub fn type_text(&self, text: &str, run: bool) {
        self.write(format!("{text}{}", if run { "\r" } else { "" }).into_bytes());
    }

    pub fn paste_text(&self, text: &str) {
        let text = text.replace("\r\n", "\r").replace('\n', "\r").replace('\x1b', "");
        if self.term.lock().mode().contains(TermMode::BRACKETED_PASTE) {
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    fn resize(&mut self, bounds: Bounds<Pixels>, cell: gpui::Size<Pixels>) {
        self.origin = bounds.origin;
        let size = Size {
            cols: ((bounds.size.width / cell.width) as usize).max(2),
            rows: ((bounds.size.height / cell.height) as usize).max(1),
        };
        if size != self.size || cell != self.cell {
            self.size = size;
            self.cell = cell;
            self.term.lock().resize(size);
            let _ = self.tx.send(Msg::Resize(window_size(size, cell.width.as_f32(), cell.height.as_f32())));
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        if (m.control && m.shift) || m.platform {
            match k.key.as_str() {
                "c" => {
                    if let Some(s) = self.term.lock().selection_to_string() {
                        cx.write_to_clipboard(ClipboardItem::new_string(s));
                    }
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    if let Some(s) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.paste_text(&s);
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        let app = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = encode(k, app) {
            {
                let mut t = self.term.lock();
                t.scroll_display(Scroll::Bottom);
                t.selection = None;
            }
            self.write(bytes);
            // texto comum segue para o input handler (acentos e IME)
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn point_at(&self, p: Point<Pixels>) -> (GridPoint, Side) {
        let x = ((p.x - self.origin.x) / self.cell.width).max(0.);
        let y = ((p.y - self.origin.y) / self.cell.height).max(0.) as usize;
        let offset = self.term.lock().grid().display_offset() as i32;
        let col = (x as usize).min(self.size.cols - 1);
        let line = y.min(self.size.rows - 1) as i32 - offset;
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        (GridPoint::new(Line(line), Column(col)), side)
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (p, side) = self.point_at(e.position);
        let ty = match e.click_count {
            1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        self.term.lock().selection = Some(Selection::new(ty, p, side));
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && e.pressed_button == Some(MouseButton::Left) {
            let (p, side) = self.point_at(e.position);
            if let Some(s) = &mut self.term.lock().selection {
                s.update(p, side);
            }
            cx.notify();
        }
    }

    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll += e.delta.pixel_delta(self.cell.height).y / self.cell.height;
        let lines = self.scroll.trunc() as i32;
        self.scroll -= lines as f32;
        if lines == 0 {
            return;
        }
        let mode = *self.term.lock().mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            // programas de tela cheia recebem setas, como nos terminais comuns
            let key: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            self.write(key.repeat(lines.unsigned_abs() as usize));
        } else {
            self.term.lock().scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
    }

    fn rows(&self, cx: &App) -> Frame {
        let p = palette(cx);
        let base = mono_font(cx);
        let term = self.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let selection = content.selection;
        let mut frame = Frame::default();
        frame.rows.resize_with(self.size.rows, Default::default);
        for cell in content.display_iter {
            let row = (cell.point.line.0 + offset) as usize;
            let col = cell.point.column.0;
            if row >= frame.rows.len() || cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let (mut fg, mut bg) = (cell.fg, cell.bg);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::BOLD)
                && let Color::Named(n) = fg
            {
                fg = Color::Named(n.to_bright());
            }
            let wide = 1 + usize::from(cell.flags.contains(Flags::WIDE_CHAR));
            let selected = selection.is_some_and(|s| s.contains(cell.point));
            if selected {
                frame.fills.push((row, col, wide, hex(p.selection)));
            } else if bg != Color::Named(NamedColor::Background) {
                frame.fills.push((row, col, wide, ansi(bg, p)));
            }
            let hidden = cell.flags.contains(Flags::HIDDEN);
            if (cell.c == ' ' || hidden) && !cell.flags.intersects(Flags::ALL_UNDERLINES) {
                continue;
            }
            let mut color = ansi(fg, p);
            if cell.flags.contains(Flags::DIM) {
                color = color.opacity(0.65);
            }
            let mut font = base.clone();
            if cell.flags.contains(Flags::BOLD) {
                font.weight = FontWeight::BOLD;
            }
            if cell.flags.contains(Flags::ITALIC) {
                font.style = FontStyle::Italic;
            }
            let mut s = cell.c.to_string();
            s.extend(cell.zerowidth().into_iter().flatten());
            let underline = cell
                .flags
                .intersects(Flags::ALL_UNDERLINES)
                .then(|| UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false });
            let run = TextRun {
                len: s.len(),
                font,
                color,
                background_color: None,
                underline,
                strikethrough: None,
            };
            // junta células vizinhas de mesmo estilo; o avanço fixo mantém a grade
            match frame.rows[row].last_mut() {
                Some(seg) if seg.end == col && wide == 1 && same_style(&seg.run, &run) => {
                    seg.text.push_str(&s);
                    seg.run.len += s.len();
                    seg.end += 1;
                }
                _ => frame.rows[row].push(Segment { col, end: col + wide, text: s, run }),
            }
        }
        let c = content.cursor;
        if c.shape != CursorShape::Hidden {
            frame.cursor = Some(((c.point.line.0 + offset) as usize, c.point.column.0, c.shape));
        }
        frame
    }
}

fn same_style(a: &TextRun, b: &TextRun) -> bool {
    a.color == b.color && a.font == b.font && a.underline == b.underline
}

struct Segment {
    col: usize,
    end: usize,
    text: String,
    run: TextRun,
}

#[derive(Default)]
struct Frame {
    rows: Vec<Vec<Segment>>,
    fills: Vec<(usize, usize, usize, Hsla)>,
    cursor: Option<(usize, usize, CursorShape)>,
}

fn window_size(s: Size, w: f32, h: f32) -> WindowSize {
    WindowSize { num_lines: s.rows as u16, num_cols: s.cols as u16, cell_width: w as u16, cell_height: h as u16 }
}

pub fn ansi(c: Color, p: &Palette) -> Hsla {
    let base = [p.raised, p.red, p.green, p.yellow, p.blue, p.magenta, p.cyan, p.fg];
    match c {
        Color::Spec(rgb) => hex((rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32),
        Color::Named(n) => match n {
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => hex(p.fg),
            NamedColor::Background => hex(p.panel),
            NamedColor::Cursor => hex(p.accent),
            n if (n as usize) < 16 => ansi(Color::Indexed(n as u8), p),
            n => ansi(Color::Indexed((n as usize - NamedColor::DimBlack as usize) as u8 & 7), p).opacity(0.65),
        },
        Color::Indexed(0) => hex(if p.dark { p.raised } else { p.fg }),
        Color::Indexed(7) if !p.dark => hex(p.muted),
        Color::Indexed(i @ 1..=7) => hex(base[i as usize]),
        Color::Indexed(8) => hex(p.comment),
        Color::Indexed(15) => hex(p.fg),
        Color::Indexed(i @ 9..=14) => hex(base[i as usize - 8]),
        Color::Indexed(i @ 16..=231) => {
            let i = i as u32 - 16;
            let v = |n: u32| if n == 0 { 0 } else { 55 + 40 * n };
            hex(v(i / 36) << 16 | v(i / 6 % 6) << 8 | v(i % 6))
        }
        Color::Indexed(i) => {
            let g = 8 + 10 * (i as u32 - 232);
            hex(g << 16 | g << 8 | g)
        }
    }
}

/// Sequência de bytes das teclas que não são texto comum.
fn encode(k: &Keystroke, app: bool) -> Option<Vec<u8>> {
    let m = k.modifiers;
    let modifier = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let arrow = |c: char| {
        Some(match (modifier, app) {
            (1, true) => format!("\x1bO{c}").into_bytes(),
            (1, false) => format!("\x1b[{c}").into_bytes(),
            _ => format!("\x1b[1;{modifier}{c}").into_bytes(),
        })
    };
    let tilde = |n: u8| {
        Some(if modifier == 1 {
            format!("\x1b[{n}~").into_bytes()
        } else {
            format!("\x1b[{n};{modifier}~").into_bytes()
        })
    };
    match k.key.as_str() {
        "enter" if m.alt || m.shift => return Some(b"\x1b\r".to_vec()),
        "enter" => return Some(b"\r".to_vec()),
        "tab" if m.shift => return Some(b"\x1b[Z".to_vec()),
        "tab" => return Some(b"\t".to_vec()),
        "escape" => return Some(b"\x1b".to_vec()),
        "backspace" if m.control => return Some(b"\x17".to_vec()),
        "backspace" if m.alt => return Some(b"\x1b\x7f".to_vec()),
        "backspace" => return Some(b"\x7f".to_vec()),
        "up" => return arrow('A'),
        "down" => return arrow('B'),
        "right" => return arrow('C'),
        "left" => return arrow('D'),
        "home" => return arrow('H'),
        "end" => return arrow('F'),
        "insert" => return tilde(2),
        "delete" => return tilde(3),
        "pageup" => return tilde(5),
        "pagedown" => return tilde(6),
        "f1" => return Some(b"\x1bOP".to_vec()),
        "f2" => return Some(b"\x1bOQ".to_vec()),
        "f3" => return Some(b"\x1bOR".to_vec()),
        "f4" => return Some(b"\x1bOS".to_vec()),
        "f5" => return tilde(15),
        "f6" => return tilde(17),
        "f7" => return tilde(18),
        "f8" => return tilde(19),
        "f9" => return tilde(20),
        "f10" => return tilde(21),
        "f11" => return tilde(23),
        "f12" => return tilde(24),
        "space" if m.control => return Some(vec![0]),
        _ => {}
    }
    let mut chars = k.key.chars();
    let (c, None) = (chars.next()?, chars.next()) else { return None };
    if m.control && !m.platform {
        let byte = match c.to_ascii_lowercase() {
            c @ 'a'..='z' => c as u8 - b'a' + 1,
            '[' => 27,
            '\\' => 28,
            ']' => 29,
            '/' | '_' => 31,
            _ => return None,
        };
        return Some(if m.alt { vec![27, byte] } else { vec![byte] });
    }
    // AltGr chega com key_char e deve virar texto
    if m.alt && k.key_char.is_none() {
        return Some(format!("\x1b{c}").into_bytes());
    }
    None
}

impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(text.as_bytes().to_vec());
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focus = self.focus.clone();
        let p = palette(cx);
        let font_size = px(config(cx).terminal.font_size);
        let font = mono_font(cx);
        let measure = entity.clone();
        div()
            .id("terminal")
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .px_2()
            .pt_1()
            .cursor_text()
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|t, _, _, _| t.selecting = false))
            .on_scroll(cx.listener(Self::wheel))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let ts = window.text_system().clone();
                        let id = ts.resolve_font(&font);
                        let width = ts.advance(id, font_size, 'm').map_or(font_size * 0.6, |a| a.width);
                        let cell = gpui::size(width, (font_size * 1.35).round());
                        measure.update(cx, |t, _| t.resize(bounds, cell));
                        let frame = measure.read(cx).rows(cx);
                        let mut lines = vec![];
                        for (row, segments) in frame.rows.into_iter().enumerate() {
                            for s in segments {
                                let line = ts.shape_line(s.text.into(), font_size, &[s.run], Some(width));
                                lines.push((row, s.col, line));
                            }
                        }
                        (cell, lines, frame.fills, frame.cursor)
                    },
                    move |bounds, (cell, lines, fills, cursor), window, cx| {
                        let at = |row: usize, col: usize| {
                            bounds.origin + point(cell.width * col as f32, cell.height * row as f32)
                        };
                        for (row, col, wide, color) in fills {
                            let size = gpui::size(cell.width * wide as f32, cell.height);
                            window.paint_quad(fill(Bounds::new(at(row, col), size), color));
                        }
                        let focused = focus.is_focused(window);
                        if let Some((row, col, shape)) = cursor {
                            let accent = hex(p.accent);
                            let b = Bounds::new(at(row, col), cell);
                            if !focused {
                                window.paint_quad(outline(b, accent.opacity(0.6), BorderStyle::Solid));
                            } else if shape == CursorShape::Beam {
                                window.paint_quad(fill(Bounds::new(b.origin, gpui::size(px(2.), cell.height)), accent));
                            } else {
                                window.paint_quad(fill(b, accent.opacity(0.55)));
                            }
                        }
                        for (row, col, line) in lines {
                            let _ = line.paint(at(row, col), cell.height, TextAlign::Left, None, window, cx);
                        }
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn encodes_special_keys() {
        let e = |s: &'static str, app| encode(&Keystroke::parse(s).unwrap(), app).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(e("ctrl-c", false).as_deref(), Some("\x03"));
        assert_eq!(e("up", true).as_deref(), Some("\x1bOA"));
        assert_eq!(e("ctrl-right", false).as_deref(), Some("\x1b[1;5C"));
        assert_eq!(e("a", false), None);
        assert_eq!(e("shift-tab", false).as_deref(), Some("\x1b[Z"));
    }
}
