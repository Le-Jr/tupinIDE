//! Motor Vim puro: recebe o texto e uma tecla, devolve efeitos para o editor aplicar.
//! Não conhece a interface, por isso é testável sem janela.

use regex::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
        }
    }
    pub fn is_visual(self) -> bool {
        matches!(self, Mode::Visual | Mode::VisualLine)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Esc,
    Enter,
    Backspace,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Posiciona o cursor sem seleção.
    Move(usize),
    /// Seleciona o intervalo; `reversed` quando o cursor fica no início.
    Select { range: Range<usize>, reversed: bool },
    Replace { range: Range<usize>, text: String, cursor: usize },
    Undo,
    Redo,
    Yank(String),
    Save,
    Close { force: bool },
    Open(String),
    NextTab,
    PrevTab,
    Hover,
    Definition,
    Message(String),
}

/// O que o editor informa a cada tecla.
pub struct View<'a> {
    pub text: &'a str,
    pub selection: Range<usize>,
    pub reversed: bool,
    pub page: usize,
    pub tab: usize,
    /// Marcador de comentário de linha, ex.: `//`.
    pub comment: Option<&'a str>,
}

pub struct Output {
    /// `false`: a tecla deve seguir para o editor.
    pub handled: bool,
    pub effects: Vec<Effect>,
}

#[derive(Default)]
pub struct Vim {
    pub mode: Mode,
    pending: Vec<Key>,
    register: String,
    register_linewise: bool,
    anchor: usize,
    head: usize,
    want_col: Option<usize>,
    last_find: Option<(char, char)>,
    search: Option<(String, bool)>,
    /// Linha de comando aberta: prefixo (`:`, `/`, `?`) e conteúdo.
    pub cmdline: Option<(char, String)>,
    last_change: Vec<Key>,
    last_insert: String,
    insert_start: usize,
    recording: bool,
    replaying: bool,
}

enum Parsed {
    Incomplete,
    Invalid,
    Done(Cmd),
}

#[derive(Clone, Debug)]
struct Cmd {
    count: Option<usize>,
    op: Option<Op>,
    arg: Arg,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Lower,
    Upper,
    Toggle,
    Comment,
}

#[derive(Clone, Debug)]
enum Arg {
    Motion(Motion),
    Object { around: bool, kind: char },
    Line,
    Simple(Key),
    G(char),
    Replace(char),
    /// Operador sobre a seleção visual.
    Selection,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Motion {
    Left,
    Right,
    Up,
    Down,
    Word(bool),
    Back(bool),
    End(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    DocStart,
    DocEnd,
    Find(char, char),
    RepeatFind(bool),
    Match,
    Para(bool),
    Search(bool),
    Star,
    HalfPage(bool),
    Page(bool),
}

// ---- utilidades de texto -------------------------------------------------

fn next(t: &str, i: usize) -> usize {
    t[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}
fn prev(t: &str, i: usize) -> usize {
    t[..i].chars().next_back().map_or(0, |c| i - c.len_utf8())
}
fn at(t: &str, i: usize) -> Option<char> {
    t[i..].chars().next()
}
pub fn line_start(t: &str, i: usize) -> usize {
    t[..i].rfind('\n').map_or(0, |p| p + 1)
}
pub fn line_end(t: &str, i: usize) -> usize {
    t[i..].find('\n').map_or(t.len(), |p| i + p)
}
fn first_non_blank(t: &str, i: usize) -> usize {
    let s = line_start(t, i);
    let line = &t[s..line_end(t, i)];
    s + line.len() - line.trim_start().len()
}
/// Em modo normal o cursor não fica sobre a quebra de linha.
fn clamp(t: &str, i: usize) -> usize {
    let i = i.min(t.len());
    if i > line_start(t, i) && i == line_end(t, i) { prev(t, i) } else { i }
}
fn class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn word_forward(t: &str, mut i: usize, big: bool) -> usize {
    let Some(c) = at(t, i) else { return i };
    let k = class(c, big);
    if k != 0 {
        while at(t, i).is_some_and(|c| class(c, big) == k) {
            i = next(t, i);
        }
    }
    while let Some(c) = at(t, i) {
        if class(c, big) != 0 {
            break;
        }
        i = next(t, i);
        // linha vazia conta como palavra
        if c == '\n' && at(t, i) == Some('\n') {
            break;
        }
    }
    i
}

fn word_back(t: &str, mut i: usize, big: bool) -> usize {
    while i > 0 && at(t, prev(t, i)).is_some_and(|c| class(c, big) == 0) {
        i = prev(t, i);
    }
    if i == 0 {
        return 0;
    }
    let k = class(at(t, prev(t, i)).unwrap(), big);
    while i > 0 && at(t, prev(t, i)).is_some_and(|c| class(c, big) == k) {
        i = prev(t, i);
    }
    i
}

fn word_end(t: &str, i: usize, big: bool) -> usize {
    let mut i = next(t, i);
    while at(t, i).is_some_and(|c| class(c, big) == 0) {
        i = next(t, i);
    }
    let Some(c) = at(t, i) else { return prev(t, t.len()) };
    let k = class(c, big);
    loop {
        let n = next(t, i);
        if at(t, n).is_some_and(|c| class(c, big) == k) {
            i = n;
        } else {
            return i;
        }
    }
}

fn pair(c: char) -> Option<(char, char)> {
    Some(match c {
        '(' | ')' | 'b' => ('(', ')'),
        '[' | ']' => ('[', ']'),
        '{' | '}' | 'B' => ('{', '}'),
        '<' | '>' => ('<', '>'),
        _ => return None,
    })
}

fn find_close(t: &str, from: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (p, c) in t[from..].char_indices() {
        if c == close {
            if depth == 0 {
                return Some(from + p);
            }
            depth -= 1;
        } else if c == open {
            depth += 1;
        }
    }
    None
}
fn find_open(t: &str, before: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (p, c) in t[..before].char_indices().rev() {
        if c == open {
            if depth == 0 {
                return Some(p);
            }
            depth -= 1;
        } else if c == close {
            depth += 1;
        }
    }
    None
}

fn match_bracket(t: &str, i: usize) -> Option<usize> {
    let end = line_end(t, i);
    let (p, c) = t[i..end].char_indices().find(|(_, c)| "()[]{}".contains(*c))?;
    let p = i + p;
    let (open, close) = pair(c)?;
    if c == open {
        find_close(t, p + c.len_utf8(), open, close)
    } else {
        find_open(t, p, open, close)
    }
}

fn object(t: &str, i: usize, around: bool, kind: char) -> Option<(Range<usize>, bool)> {
    match kind {
        'w' | 'W' => {
            let big = kind == 'W';
            let k = class(at(t, i)?, big);
            let same = |c: char| class(c, big) == k && c != '\n';
            let mut s = i;
            while s > 0 && at(t, prev(t, s)).is_some_and(same) {
                s = prev(t, s);
            }
            let mut e = i;
            while at(t, e).is_some_and(same) {
                e = next(t, e);
            }
            if around {
                let blank = |c: char| c == ' ' || c == '\t';
                let before = e;
                while at(t, e).is_some_and(blank) {
                    e = next(t, e);
                }
                if e == before {
                    while s > 0 && at(t, prev(t, s)).is_some_and(blank) {
                        s = prev(t, s);
                    }
                }
            }
            Some((s..e, false))
        }
        '"' | '\'' | '`' => {
            let (ls, le) = (line_start(t, i), line_end(t, i));
            let mut quotes = vec![];
            let mut escaped = false;
            for (p, c) in t[ls..le].char_indices() {
                if c == kind && !escaped {
                    quotes.push(ls + p);
                }
                escaped = c == '\\' && !escaped;
            }
            let q = quotes.as_chunks::<2>().0.iter().find(|q| i <= q[1])?;
            Some(if around { (q[0]..q[1] + 1, false) } else { (q[0] + 1..q[1], false) })
        }
        'p' => {
            let blank = |s: usize| t[s..line_end(t, s)].trim().is_empty();
            let mut s = line_start(t, i);
            let kind_blank = blank(s);
            while s > 0 {
                let p = line_start(t, s - 1);
                if blank(p) != kind_blank {
                    break;
                }
                s = p;
            }
            let mut e = line_end(t, i);
            while e < t.len() && blank(e + 1) == kind_blank {
                e = line_end(t, e + 1);
            }
            if around {
                while e < t.len() && blank(e + 1) != kind_blank {
                    e = line_end(t, e + 1);
                }
            }
            Some((s..e, true))
        }
        't' => {
            // tag HTML/XML que envolve o cursor
            let re = Regex::new(r"<(/?)([A-Za-z][\w:.-]*)[^<>]*?(/?)>").ok()?;
            let mut stack: Vec<(String, Range<usize>)> = vec![];
            for m in re.captures_iter(t) {
                let all = m.get(0)?.range();
                if &m[3] == "/" {
                    continue;
                }
                if &m[1] == "/" {
                    if let Some(pos) = stack.iter().rposition(|(n, _)| *n == m[2]) {
                        let (_, open) = stack[pos].clone();
                        stack.truncate(pos);
                        if open.start <= i && i < all.end {
                            return Some((
                                if around { open.start..all.end } else { open.end..all.start },
                                false,
                            ));
                        }
                    }
                } else {
                    stack.push((m[2].to_string(), all));
                }
            }
            None
        }
        _ => {
            let (open, close) = pair(kind)?;
            let s = if at(t, i) == Some(open) { i } else { find_open(t, i, open, close)? };
            let e = find_close(t, s + 1, open, close)?;
            Some(if around { (s..e + 1, false) } else { (s + 1..e, false) })
        }
    }
}

fn smart_regex(pattern: &str) -> Option<Regex> {
    let insensitive = !pattern.chars().any(char::is_uppercase);
    let build = |p: &str| RegexBuilder::new(p).case_insensitive(insensitive).multi_line(true).build();
    build(pattern).or_else(|_| build(&regex::escape(pattern))).ok()
}

fn toggle_case(s: &str) -> String {
    s.chars()
        .flat_map(|c| -> Vec<char> {
            if c.is_lowercase() { c.to_uppercase().collect() } else { c.to_lowercase().collect() }
        })
        .collect()
}

// ---- parser ---------------------------------------------------------------

fn parse(keys: &[Key], visual: bool) -> Parsed {
    use Parsed::*;
    let mut i = 0;
    let number = |i: &mut usize| {
        let mut n: Option<usize> = None;
        while let Some(Key::Char(c)) = keys.get(*i) {
            match c.to_digit(10) {
                Some(d) if d != 0 || n.is_some() => {
                    n = Some((n.unwrap_or(0) * 10 + d as usize).min(99_999));
                    *i += 1;
                }
                _ => break,
            }
        }
        n
    };
    let mut count = number(&mut i);
    let Some(&first) = keys.get(i) else { return Incomplete };
    let g = matches!(first, Key::Char('g'));
    let second = keys.get(i + 1).copied();

    let op = match (first, second) {
        (Key::Char('d'), _) => Some((Op::Delete, 1)),
        (Key::Char('c'), _) => Some((Op::Change, 1)),
        (Key::Char('y'), _) => Some((Op::Yank, 1)),
        (Key::Char('>'), _) => Some((Op::Indent, 1)),
        (Key::Char('<'), _) => Some((Op::Outdent, 1)),
        (Key::Char('g'), Some(Key::Char('u'))) => Some((Op::Lower, 2)),
        (Key::Char('g'), Some(Key::Char('U'))) => Some((Op::Upper, 2)),
        (Key::Char('g'), Some(Key::Char('~'))) => Some((Op::Toggle, 2)),
        (Key::Char('g'), Some(Key::Char('c'))) => Some((Op::Comment, 2)),
        (Key::Char('u'), _) if visual => Some((Op::Lower, 1)),
        (Key::Char('U'), _) if visual => Some((Op::Upper, 1)),
        (Key::Char('~'), _) if visual => Some((Op::Toggle, 1)),
        (Key::Char('x') | Key::Char('X'), _) if visual => Some((Op::Delete, 1)),
        (Key::Char('s'), _) if visual => Some((Op::Change, 1)),
        _ => None,
    };
    if g && second.is_none() {
        return Incomplete;
    }

    let Some((op, len)) = op else {
        if visual && let Key::Char(c @ ('i' | 'a')) = first {
            return match second {
                None => Incomplete,
                Some(Key::Char(kind)) => {
                    Done(Cmd { count, op: None, arg: Arg::Object { around: c == 'a', kind } })
                }
                _ => Invalid,
            };
        }
        return match motion(&keys[i..]) {
            Ok(Some(m)) => Done(Cmd { count, op: None, arg: Arg::Motion(m) }),
            Ok(None) => Incomplete,
            Err(()) => match (first, second) {
                (Key::Char('r'), None) => Incomplete,
                (Key::Char('r'), Some(Key::Char(c))) => {
                    Done(Cmd { count, op: None, arg: Arg::Replace(c) })
                }
                (Key::Char('r'), _) => Invalid,
                (Key::Char('g'), Some(Key::Char(c))) => Done(Cmd { count, op: None, arg: Arg::G(c) }),
                _ => Done(Cmd { count, op: None, arg: Arg::Simple(first) }),
            },
        };
    };

    if visual {
        return Done(Cmd { count, op: Some(op), arg: Arg::Selection });
    }
    let op_keys = &keys[i..i + len];
    i += len;
    if let Some(n) = number(&mut i) {
        count = Some(count.unwrap_or(1) * n);
    }
    let rest = &keys[i..];
    let Some(&k) = rest.first() else { return Incomplete };
    // dd, yy, >>, gcc, guu
    if rest == op_keys || Some(&k) == op_keys.last() {
        return Done(Cmd { count, op: Some(op), arg: Arg::Line });
    }
    if let Key::Char(c @ ('i' | 'a')) = k {
        return match rest.get(1) {
            None => Incomplete,
            Some(Key::Char(kind)) => {
                Done(Cmd { count, op: Some(op), arg: Arg::Object { around: c == 'a', kind: *kind } })
            }
            _ => Invalid,
        };
    }
    match motion(rest) {
        Ok(Some(m)) => Done(Cmd { count, op: Some(op), arg: Arg::Motion(m) }),
        Ok(None) => Incomplete,
        Err(()) => Invalid,
    }
}

fn motion(keys: &[Key]) -> Result<Option<Motion>, ()> {
    use Motion::*;
    Ok(Some(match keys[0] {
        Key::Char('h') | Key::Left | Key::Backspace => Left,
        Key::Char('l') | Key::Right => Right,
        Key::Char('k') | Key::Up => Up,
        Key::Char('j') | Key::Down | Key::Enter => Down,
        Key::Char('w') => Word(false),
        Key::Char('W') => Word(true),
        Key::Char('b') => Back(false),
        Key::Char('B') => Back(true),
        Key::Char('e') => End(false),
        Key::Char('E') => End(true),
        Key::Char('0') | Key::Home => LineStart,
        Key::Char('^') | Key::Char('_') => FirstNonBlank,
        Key::Char('$') | Key::End => LineEnd,
        Key::Char('G') => DocEnd,
        Key::Char('%') => Match,
        Key::Char('{') => Para(false),
        Key::Char('}') => Para(true),
        Key::Char('n') => Search(true),
        Key::Char('N') => Search(false),
        Key::Char('*') => Star,
        Key::Char(';') => RepeatFind(true),
        Key::Char(',') => RepeatFind(false),
        Key::Ctrl('d') => HalfPage(true),
        Key::Ctrl('u') => HalfPage(false),
        Key::Ctrl('f') | Key::PageDown => Page(true),
        Key::Ctrl('b') | Key::PageUp => Page(false),
        Key::Char(k @ ('f' | 'F' | 't' | 'T')) => match keys.get(1) {
            None => return Ok(None),
            Some(Key::Char(c)) => Find(k, *c),
            _ => return Err(()),
        },
        Key::Char('g') => match keys.get(1) {
            None => return Ok(None),
            Some(Key::Char('g')) => DocStart,
            _ => return Err(()),
        },
        _ => return Err(()),
    }))
}

struct Target {
    to: usize,
    linewise: bool,
    inclusive: bool,
}

impl Vim {
    /// Teclas já digitadas de um comando incompleto, para a barra de status.
    pub fn pending(&self) -> String {
        self.pending
            .iter()
            .map(|k| match k {
                Key::Char(c) => c.to_string(),
                Key::Ctrl(c) => format!("^{c}"),
                _ => String::new(),
            })
            .collect()
    }

    pub fn search_pattern(&self) -> Option<&str> {
        self.search.as_ref().map(|s| s.0.as_str())
    }

    /// `true` quando nenhum comando está em andamento (o leader pode abrir).
    pub fn is_idle(&self) -> bool {
        self.pending.is_empty() && self.cmdline.is_none()
    }

    pub fn set_register(&mut self, text: String) {
        if text != self.register {
            self.register_linewise = text.ends_with('\n');
            self.register = text;
        }
    }

    pub fn reset(&mut self) {
        self.mode = Mode::Normal;
        self.pending.clear();
        self.cmdline = None;
    }

    pub fn key(&mut self, key: Key, v: &View) -> Output {
        let mut fx = vec![];
        self.sync(v);
        if self.cmdline.is_some() {
            self.cmdline_key(key, v, &mut fx);
            return Output { handled: true, effects: fx };
        }
        if self.mode == Mode::Insert {
            if matches!(key, Key::Esc | Key::Ctrl('[') | Key::Ctrl('c')) {
                self.leave_insert(v, &mut fx);
                return Output { handled: true, effects: fx };
            }
            return Output { handled: false, effects: fx };
        }
        if matches!(key, Key::Esc | Key::Ctrl('[') | Key::Ctrl('c')) {
            self.pending.clear();
            if self.mode.is_visual() {
                self.mode = Mode::Normal;
            }
            fx.push(Effect::Move(clamp(v.text, self.head)));
            return Output { handled: true, effects: fx };
        }
        if self.pending.is_empty()
            && let Key::Char(c @ (':' | '/' | '?')) = key
        {
            self.cmdline = Some((c, String::new()));
            return Output { handled: true, effects: fx };
        }
        if let Key::Ctrl(c) = key
            && !"dufbr".contains(c)
        {
            return Output { handled: false, effects: fx };
        }
        self.pending.push(key);
        match parse(&self.pending, self.mode.is_visual()) {
            Parsed::Incomplete => {}
            Parsed::Invalid => self.pending.clear(),
            Parsed::Done(cmd) => {
                let keys = std::mem::take(&mut self.pending);
                self.run(cmd, keys, v, &mut fx);
            }
        }
        Output { handled: true, effects: fx }
    }

    /// Alinha o estado interno à seleção real (o mouse pode tê-la mudado).
    fn sync(&mut self, v: &View) {
        let sel = &v.selection;
        match self.mode {
            Mode::Insert => self.head = if v.reversed { sel.start } else { sel.end },
            Mode::Normal if sel.is_empty() => {
                let h = clamp(v.text, sel.start);
                if h != self.head {
                    self.want_col = None;
                }
                self.head = h;
            }
            _ => {
                if self.mode.is_visual() && self.visual_range(v.text) == *sel {
                    return;
                }
                if sel.is_empty() {
                    self.mode = Mode::Normal;
                    self.head = clamp(v.text, sel.start);
                } else {
                    self.mode = Mode::Visual;
                    let last = prev(v.text, sel.end);
                    (self.anchor, self.head) =
                        if v.reversed { (last, sel.start) } else { (sel.start, last) };
                }
            }
        }
    }

    fn visual_range(&self, t: &str) -> Range<usize> {
        let (a, b) = (self.anchor.min(self.head).min(t.len()), self.anchor.max(self.head).min(t.len()));
        if self.mode == Mode::VisualLine {
            line_start(t, a)..line_end(t, b)
        } else {
            a..next(t, b)
        }
    }

    fn show_visual(&self, t: &str, fx: &mut Vec<Effect>) {
        fx.push(Effect::Select { range: self.visual_range(t), reversed: self.head < self.anchor });
    }

    fn leave_insert(&mut self, v: &View, fx: &mut Vec<Effect>) {
        self.mode = Mode::Normal;
        if self.recording {
            self.recording = false;
            self.last_insert = v
                .text
                .get(self.insert_start..self.head.max(self.insert_start))
                .unwrap_or_default()
                .to_string();
        }
        let to = if self.head > line_start(v.text, self.head) { prev(v.text, self.head) } else { self.head };
        self.head = to;
        self.want_col = None;
        fx.push(Effect::Move(to));
    }

    fn enter_insert(&mut self, at: usize) {
        self.mode = Mode::Insert;
        self.insert_start = at;
        self.head = at;
        self.recording = true;
    }

    fn target(&mut self, m: Motion, count: Option<usize>, op: bool, v: &View) -> Option<Target> {
        let t = v.text;
        let n = count.unwrap_or(1);
        let h = self.head;
        let mut to = h;
        let (mut linewise, mut inclusive) = (false, false);
        let vertical = matches!(m, Motion::Up | Motion::Down | Motion::HalfPage(_) | Motion::Page(_));
        if !vertical {
            self.want_col = None;
        }
        match m {
            Motion::Left => {
                for _ in 0..n {
                    if to > line_start(t, to) {
                        to = prev(t, to);
                    }
                }
            }
            Motion::Right => {
                for _ in 0..n {
                    if to < line_end(t, to) {
                        to = next(t, to);
                    }
                }
            }
            Motion::Up | Motion::Down | Motion::HalfPage(_) | Motion::Page(_) => {
                linewise = true;
                let (down, n) = match m {
                    Motion::Down => (true, n),
                    Motion::HalfPage(d) => (d, count.unwrap_or((v.page / 2).max(1))),
                    Motion::Page(d) => (d, n * v.page.max(1)),
                    _ => (false, n),
                };
                let col = *self
                    .want_col
                    .get_or_insert_with(|| t[line_start(t, h)..h].chars().count());
                let mut s = line_start(t, h);
                let mut moved = 0;
                for _ in 0..n {
                    if down {
                        let e = line_end(t, s);
                        if e == t.len() {
                            break;
                        }
                        s = e + 1;
                    } else {
                        if s == 0 {
                            break;
                        }
                        s = line_start(t, s - 1);
                    }
                    moved += 1;
                }
                if op && moved == 0 {
                    return None;
                }
                to = t[s..line_end(t, s)].char_indices().nth(col).map_or(line_end(t, s), |(p, _)| s + p);
            }
            Motion::Word(big) => {
                for i in 0..n {
                    let from = to;
                    to = word_forward(t, to, big);
                    // `dw` na última palavra não engole a quebra de linha
                    if op && i + 1 == n && to > line_end(t, from) {
                        to = line_end(t, from);
                    }
                }
            }
            Motion::Back(big) => (0..n).for_each(|_| to = word_back(t, to, big)),
            Motion::End(big) => {
                (0..n).for_each(|_| to = word_end(t, to, big));
                inclusive = true;
            }
            Motion::LineStart => to = line_start(t, h),
            Motion::FirstNonBlank => to = first_non_blank(t, h),
            Motion::LineEnd => {
                for _ in 1..n {
                    to = (line_end(t, to) + 1).min(t.len());
                }
                to = line_end(t, to);
                if !op {
                    self.want_col = Some(usize::MAX);
                }
            }
            Motion::DocStart | Motion::DocEnd => {
                linewise = true;
                let line = match (m, count) {
                    (_, Some(n)) => t.split('\n').take(n.saturating_sub(1)).map(|l| l.len() + 1).sum(),
                    (Motion::DocStart, None) => 0,
                    _ => t.len(),
                };
                to = first_non_blank(t, line.min(t.len()));
            }
            Motion::Find(k, c) => {
                self.last_find = Some((k, c));
                to = find_char(t, h, k, c, n, false)?;
                inclusive = matches!(k, 'f' | 't');
            }
            Motion::RepeatFind(same) => {
                let (k, c) = self.last_find?;
                let k = if same { k } else { flip(k) };
                to = find_char(t, h, k, c, n, true)?;
                inclusive = matches!(k, 'f' | 't');
            }
            Motion::Match => {
                to = match_bracket(t, h)?;
                inclusive = true;
            }
            Motion::Para(fwd) => {
                for _ in 0..n {
                    to = paragraph(t, to, fwd);
                }
            }
            Motion::Star => {
                let (r, _) = object(t, h, false, 'w')?;
                self.search = Some((format!(r"\b{}\b", regex::escape(&t[r.clone()])), true));
                self.head = r.start;
                to = self.find_search(t, r.start, true)?;
            }
            Motion::Search(same) => {
                for _ in 0..n {
                    to = self.find_search(t, to, same)?;
                }
            }
        }
        Some(Target { to, linewise, inclusive })
    }

    fn find_search(&self, t: &str, from: usize, same: bool) -> Option<usize> {
        let (pattern, forward) = self.search.as_ref()?;
        let re = smart_regex(pattern)?;
        if *forward == same {
            let start = next(t, from);
            re.find_at(t, start).or_else(|| re.find(t)).map(|m| m.start())
        } else {
            let all: Vec<usize> = re.find_iter(t).map(|m| m.start()).collect();
            all.iter().rev().find(|p| **p < from).or(all.last()).copied()
        }
    }

    fn run(&mut self, cmd: Cmd, keys: Vec<Key>, v: &View, fx: &mut Vec<Effect>) {
        let t = v.text;
        let n = cmd.count.unwrap_or(1);
        if let Some(op) = cmd.op {
            if op != Op::Yank && !self.replaying && !self.mode.is_visual() {
                self.last_change = keys;
            }
            let range = match cmd.arg {
                Arg::Selection => {
                    let r = self.visual_range(t);
                    Some((r, self.mode == Mode::VisualLine))
                }
                Arg::Line => {
                    let s = line_start(t, self.head);
                    let mut e = line_end(t, s);
                    for _ in 1..n {
                        if e < t.len() {
                            e = line_end(t, e + 1);
                        }
                    }
                    Some((s..e, true))
                }
                Arg::Object { around, kind } => object(t, self.head, around, kind),
                Arg::Motion(m) => {
                    // `cw` se comporta como `ce`
                    let m = match m {
                        Motion::Word(b)
                            if op == Op::Change && at(t, self.head).is_some_and(|c| !c.is_whitespace()) =>
                        {
                            Motion::End(b)
                        }
                        m => m,
                    };
                    let from = self.head;
                    // `ce` no fim da palavra não deve avançar para a próxima
                    let single = matches!(m, Motion::End(b) if op == Op::Change && n == 1
                        && at(t, next(t, from)).is_none_or(|c| class(c, b) != class(at(t, from).unwrap_or(' '), b)));
                    let target = if single {
                        Some(Target { to: from, linewise: false, inclusive: true })
                    } else {
                        self.target(m, cmd.count, true, v)
                    };
                    target.map(|g| {
                        let (a, b) = (from.min(g.to), from.max(g.to));
                        if g.linewise {
                            (line_start(t, a)..line_end(t, b), true)
                        } else if g.inclusive {
                            (a..next(t, b), false)
                        } else {
                            (a..b, false)
                        }
                    })
                }
                _ => None,
            };
            if let Some((range, linewise)) = range {
                self.operate(op, range, linewise, v, fx);
            }
            return;
        }

        match cmd.arg {
            Arg::Motion(m) => {
                if let Some(g) = self.target(m, cmd.count, false, v) {
                    if self.mode.is_visual() {
                        self.head = g.to;
                        self.show_visual(t, fx);
                    } else {
                        self.head = clamp(t, g.to);
                        fx.push(Effect::Move(self.head));
                    }
                }
            }
            Arg::Object { around, kind } => {
                if let Some((r, linewise)) = object(t, self.head, around, kind)
                    && !r.is_empty()
                {
                    self.mode = if linewise { Mode::VisualLine } else { Mode::Visual };
                    self.anchor = r.start;
                    self.head = prev(t, r.end);
                    self.show_visual(t, fx);
                }
            }
            Arg::Replace(c) => {
                if self.mode.is_visual() {
                    let r = self.visual_range(t);
                    let text = t[r.clone()].chars().map(|x| if x == '\n' { x } else { c }).collect();
                    self.mode = Mode::Normal;
                    self.head = r.start;
                    fx.push(Effect::Replace { cursor: r.start, range: r, text });
                    return;
                }
                let mut e = self.head;
                for _ in 0..n {
                    if e >= line_end(t, self.head) {
                        return;
                    }
                    e = next(t, e);
                }
                self.remember(keys);
                let cursor = self.head + c.len_utf8() * (n - 1);
                fx.push(Effect::Replace { range: self.head..e, text: c.to_string().repeat(n), cursor });
                self.head = cursor;
            }
            Arg::G(c) => match c {
                'd' => fx.push(Effect::Definition),
                'h' => fx.push(Effect::Hover),
                't' => fx.push(Effect::NextTab),
                'T' => fx.push(Effect::PrevTab),
                _ => {}
            },
            Arg::Simple(Key::Ctrl('r')) => fx.push(Effect::Redo),
            Arg::Simple(Key::Char(c)) => self.simple(c, n, cmd.count, keys, v, fx),
            _ => {}
        }
    }

    fn remember(&mut self, keys: Vec<Key>) {
        if !self.replaying {
            self.last_change = keys;
        }
    }

    fn simple(&mut self, c: char, n: usize, count: Option<usize>, keys: Vec<Key>, v: &View, fx: &mut Vec<Effect>) {
        let t = v.text;
        let h = self.head;
        if self.mode.is_visual() {
            match c {
                'v' | 'V' => {
                    let m = if c == 'v' { Mode::Visual } else { Mode::VisualLine };
                    if self.mode == m {
                        self.mode = Mode::Normal;
                        fx.push(Effect::Move(clamp(t, h)));
                    } else {
                        self.mode = m;
                        self.show_visual(t, fx);
                    }
                }
                'o' => {
                    std::mem::swap(&mut self.anchor, &mut self.head);
                    self.show_visual(t, fx);
                }
                'p' | 'P' => {
                    let r = self.visual_range(t);
                    let text = if self.mode == Mode::VisualLine {
                        self.register.trim_end_matches('\n').to_string()
                    } else {
                        self.register.clone()
                    };
                    self.mode = Mode::Normal;
                    self.head = r.start;
                    fx.push(Effect::Replace { cursor: r.start, range: r, text });
                }
                'J' => {
                    let r = self.visual_range(t);
                    self.mode = Mode::Normal;
                    let lines = t[r.clone()].matches('\n').count().max(1);
                    self.join(r.start, lines, t, fx);
                }
                _ => {}
            }
            return;
        }
        match c {
            'i' | 'a' | 'I' | 'A' => {
                let to = match c {
                    'a' if h < line_end(t, h) => next(t, h),
                    'I' => first_non_blank(t, h),
                    'A' => line_end(t, h),
                    _ => h,
                };
                self.remember(keys);
                self.enter_insert(to);
                fx.push(Effect::Move(to));
            }
            'o' | 'O' => {
                self.remember(keys);
                let s = line_start(t, h);
                let mut indent = t[s..first_non_blank(t, h)].to_string();
                let cursor;
                if c == 'o' {
                    let e = line_end(t, h);
                    if t[s..e].trim_end().ends_with(['{', '(', '[', ':']) {
                        indent.push_str(&" ".repeat(v.tab));
                    }
                    cursor = e + 1 + indent.len();
                    fx.push(Effect::Replace { range: e..e, text: format!("\n{indent}"), cursor });
                } else {
                    cursor = s + indent.len();
                    fx.push(Effect::Replace { range: s..s, text: format!("{indent}\n"), cursor });
                }
                self.enter_insert(cursor);
            }
            'x' | 'X' | 's' | 'D' | 'C' | 'S' | 'Y' => {
                let (ls, le) = (line_start(t, h), line_end(t, h));
                let walk = |f: fn(&str, usize) -> usize| (0..n).fold(h, |i, _| f(t, i));
                let (op, range, linewise) = match c {
                    'x' => (Op::Delete, h..walk(next).min(le), false),
                    'X' => (Op::Delete, walk(prev).max(ls)..h, false),
                    's' => (Op::Change, h..walk(next).min(le), false),
                    'D' => (Op::Delete, h..le, false),
                    'C' => (Op::Change, h..le, false),
                    'S' => (Op::Change, ls..le, true),
                    _ => (Op::Yank, ls..le, true),
                };
                if op != Op::Yank {
                    self.remember(keys);
                }
                if !range.is_empty() || op == Op::Change || linewise {
                    self.operate(op, range, linewise, v, fx);
                }
            }
            'v' | 'V' => {
                self.mode = if c == 'v' { Mode::Visual } else { Mode::VisualLine };
                self.anchor = h;
                self.show_visual(t, fx);
            }
            'p' | 'P' => {
                if self.register.is_empty() {
                    return;
                }
                self.remember(keys);
                if self.register_linewise {
                    let body = format!("{}\n", self.register.trim_end_matches('\n')).repeat(n);
                    let blank = body.len() - body.trim_start_matches([' ', '\t']).len();
                    let (pos, text, cursor) = if c == 'P' {
                        let s = line_start(t, h);
                        (s, body, s + blank)
                    } else {
                        let e = line_end(t, h);
                        (e, format!("\n{}", body.trim_end_matches('\n')), e + 1 + blank)
                    };
                    self.head = cursor;
                    fx.push(Effect::Replace { range: pos..pos, text, cursor });
                } else {
                    let pos = if c == 'p' && h < line_end(t, h) { next(t, h) } else { h };
                    let text = self.register.repeat(n);
                    let cursor = pos + prev(&text, text.len());
                    self.head = cursor;
                    fx.push(Effect::Replace { range: pos..pos, text, cursor });
                }
            }
            'J' => {
                self.remember(keys);
                self.join(h, n.saturating_sub(1).max(1), t, fx);
            }
            '~' => {
                self.remember(keys);
                let e = (0..n).fold(h, |i, _| next(t, i)).min(line_end(t, h));
                let text = toggle_case(&t[h..e]);
                let cursor = h + text.len();
                fx.push(Effect::Replace { range: h..e, text, cursor });
                self.head = cursor;
            }
            'u' => (0..n).for_each(|_| fx.push(Effect::Undo)),
            'K' => fx.push(Effect::Hover),
            'H' => fx.push(Effect::PrevTab),
            'L' => fx.push(Effect::NextTab),
            '.' => self.repeat(count, v, fx),
            _ => {}
        }
    }

    fn join(&mut self, from: usize, lines: usize, t: &str, fx: &mut Vec<Effect>) {
        let start = line_end(t, from);
        let (mut e, mut text, mut cursor) = (start, String::new(), start);
        for _ in 0..lines {
            if e >= t.len() {
                break;
            }
            let le = line_end(t, e + 1);
            let part = t[e + 1..le].trim_start();
            cursor = start + text.len();
            if !part.is_empty() && !part.starts_with(')') {
                text.push(' ');
            }
            text.push_str(part);
            e = le;
        }
        if e > start {
            self.head = cursor;
            fx.push(Effect::Replace { range: start..e, text, cursor });
        }
    }

    /// `.`: refaz o último comando e o texto digitado em seguida, como uma só edição.
    fn repeat(&mut self, count: Option<usize>, v: &View, fx: &mut Vec<Effect>) {
        let mut keys = self.last_change.clone();
        if keys.is_empty() {
            return;
        }
        if let Some(n) = count {
            let digits = keys.iter().take_while(|k| matches!(k, Key::Char('1'..='9'))).count();
            keys.drain(..digits);
            keys = n.to_string().chars().map(Key::Char).chain(keys).collect();
        }
        let Parsed::Done(cmd) = parse(&keys, false) else { return };
        self.replaying = true;
        self.run(cmd, keys, v, fx);
        self.replaying = false;
        if self.mode == Mode::Insert {
            let ins = self.last_insert.clone();
            let end = |at: usize| if ins.is_empty() { at } else { at + prev(&ins, ins.len()) };
            match fx.last_mut() {
                Some(Effect::Replace { range, text, cursor }) => {
                    let local = *cursor - range.start;
                    text.insert_str(local, &ins);
                    *cursor = end(*cursor);
                    self.head = *cursor;
                }
                Some(Effect::Move(p)) => {
                    let p = *p;
                    self.head = end(p);
                    fx.pop();
                    fx.push(Effect::Replace { range: p..p, text: ins.clone(), cursor: self.head });
                }
                _ => {}
            }
            self.mode = Mode::Normal;
            self.recording = false;
        }
    }

    fn operate(&mut self, op: Op, r: Range<usize>, linewise: bool, v: &View, fx: &mut Vec<Effect>) {
        let t = v.text;
        self.want_col = None;
        self.mode = Mode::Normal;
        if matches!(op, Op::Delete | Op::Change | Op::Yank) {
            self.register = t[r.clone()].to_string();
            self.register_linewise = linewise;
            if linewise {
                self.register.push('\n');
            }
            fx.push(Effect::Yank(self.register.clone()));
        }
        match op {
            Op::Yank => {
                self.head = clamp(t, if linewise { self.head.min(r.end).max(r.start) } else { r.start });
                fx.push(Effect::Move(self.head));
            }
            Op::Delete if linewise => {
                // remove também uma quebra: a seguinte ou, na última linha, a anterior
                let range = if r.end < t.len() {
                    r.start..r.end + 1
                } else {
                    r.start.saturating_sub(1)..r.end
                };
                let after = format!("{}{}", &t[..range.start], &t[range.end..]);
                let cursor = first_non_blank(&after, range.start.min(after.len()));
                let cursor = if r.end < t.len() { cursor } else { first_non_blank(&after, after.len()) };
                self.head = cursor;
                fx.push(Effect::Replace { range, text: String::new(), cursor });
            }
            Op::Delete => {
                let at_end = r.end == line_end(t, r.end) && r.start > line_start(t, r.start);
                let cursor = if at_end { prev(t, r.start) } else { r.start };
                self.head = cursor;
                fx.push(Effect::Replace { range: r, text: String::new(), cursor });
            }
            Op::Change => {
                let start = if linewise { first_non_blank(t, r.start).min(r.end) } else { r.start };
                fx.push(Effect::Replace { range: start..r.end, text: String::new(), cursor: start });
                self.enter_insert(start);
            }
            Op::Lower | Op::Upper | Op::Toggle => {
                let s = &t[r.clone()];
                let text = match op {
                    Op::Lower => s.to_lowercase(),
                    Op::Upper => s.to_uppercase(),
                    _ => toggle_case(s),
                };
                self.head = r.start;
                fx.push(Effect::Replace { cursor: r.start, range: r, text });
            }
            Op::Indent | Op::Outdent | Op::Comment => {
                let end = if r.end > r.start && t[..r.end].ends_with('\n') { r.end - 1 } else { r.end };
                let range = line_start(t, r.start)..line_end(t, end);
                let lines: Vec<&str> = t[range.clone()].split('\n').collect();
                let text = match op {
                    Op::Indent => map_lines(&lines, |l| format!("{}{l}", " ".repeat(v.tab))),
                    Op::Outdent => map_lines(&lines, |l| {
                        let cut = if l.starts_with('\t') {
                            1
                        } else {
                            l.len().min(v.tab).min(l.len() - l.trim_start_matches(' ').len())
                        };
                        l[cut..].to_string()
                    }),
                    _ => {
                        let Some(mark) = v.comment else {
                            fx.push(Effect::Message("linguagem sem comentário de linha".into()));
                            return;
                        };
                        let full = lines.iter().filter(|l| !l.trim().is_empty());
                        if full.clone().all(|l| l.trim_start().starts_with(mark)) {
                            map_lines(&lines, |l| {
                                let (a, b) = l.split_once(mark).unwrap_or((l, ""));
                                format!("{a}{}", b.strip_prefix(' ').unwrap_or(b))
                            })
                        } else {
                            let col = full.map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
                            map_lines(&lines, |l| format!("{}{mark} {}", &l[..col], &l[col..]))
                        }
                    }
                };
                let first = text.split('\n').next().unwrap_or_default();
                let cursor = range.start + first.len() - first.trim_start().len();
                self.head = cursor;
                fx.push(Effect::Replace { range, text, cursor });
            }
        }
    }

    fn cmdline_key(&mut self, key: Key, v: &View, fx: &mut Vec<Effect>) {
        let Some((prefix, line)) = &mut self.cmdline else { return };
        match key {
            Key::Esc | Key::Ctrl('c') | Key::Ctrl('[') => self.cmdline = None,
            Key::Backspace => {
                if line.pop().is_none() {
                    self.cmdline = None;
                }
            }
            Key::Char(c) => line.push(c),
            Key::Enter => {
                let (prefix, line) = (*prefix, std::mem::take(line));
                self.cmdline = None;
                if prefix == ':' {
                    self.ex(line.trim(), v, fx);
                } else {
                    if !line.is_empty() {
                        self.search = Some((line, prefix == '/'));
                    }
                    match self.find_search(v.text, self.head, true) {
                        Some(p) if self.mode.is_visual() => {
                            self.head = p;
                            self.show_visual(v.text, fx);
                        }
                        Some(p) => {
                            self.head = p;
                            fx.push(Effect::Move(p));
                        }
                        None => fx.push(Effect::Message("padrão não encontrado".into())),
                    }
                }
            }
            _ => {}
        }
    }

    fn ex(&mut self, line: &str, v: &View, fx: &mut Vec<Effect>) {
        let t = v.text;
        if let Ok(n) = line.parse::<usize>() {
            let g = self.target(Motion::DocStart, Some(n.max(1)), false, v);
            if let Some(g) = g {
                self.head = clamp(t, g.to);
                fx.push(Effect::Move(self.head));
            }
            return;
        }
        match line {
            "" | "noh" | "nohlsearch" => {}
            "w" | "w!" => fx.push(Effect::Save),
            "q" | "bd" => fx.push(Effect::Close { force: false }),
            "q!" | "bd!" => fx.push(Effect::Close { force: true }),
            "wq" | "x" => fx.extend([Effect::Save, Effect::Close { force: false }]),
            "bn" => fx.push(Effect::NextTab),
            "bp" => fx.push(Effect::PrevTab),
            _ if line.starts_with("e ") => fx.push(Effect::Open(line[2..].trim().into())),
            _ if line.starts_with("s/") || line.starts_with("%s/") => self.substitute(line, v, fx),
            _ => fx.push(Effect::Message(format!("comando desconhecido: {line}"))),
        }
    }

    fn substitute(&mut self, line: &str, v: &View, fx: &mut Vec<Effect>) {
        let t = v.text;
        let (whole, body) = match line.strip_prefix('%') {
            Some(b) => (true, &b[2..]),
            None => (false, &line[2..]),
        };
        let mut parts = vec![String::new()];
        let mut chars = body.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some('/') => parts.last_mut().unwrap().push('/'),
                    Some(x) => parts.last_mut().unwrap().extend(['\\', x]),
                    None => {}
                },
                '/' => parts.push(String::new()),
                c => parts.last_mut().unwrap().push(c),
            }
        }
        let (from, to) = (&parts[0], parts.get(1).cloned().unwrap_or_default());
        let flags = parts.get(2).map_or("", |s| s.as_str());
        let Ok(re) = RegexBuilder::new(from).case_insensitive(flags.contains('i')).build() else {
            fx.push(Effect::Message("expressão inválida".into()));
            return;
        };
        // `\1` do Vim vira `${1}` da regex; `$` literal é preservado
        let to = to.replace('$', "$$");
        let to = Regex::new(r"\\(\d)").unwrap().replace_all(&to, "$${$1}").into_owned();
        let range = if whole { 0..t.len() } else { line_start(t, self.head)..line_end(t, self.head) };
        let limit = usize::from(!flags.contains('g'));
        let mut hits = 0;
        let text = t[range.clone()]
            .split('\n')
            .map(|l| {
                let found = re.find_iter(l).count();
                hits += if limit == 1 { found.min(1) } else { found };
                re.replacen(l, limit, to.as_str()).into_owned()
            })
            .collect::<Vec<_>>()
            .join("\n");
        if hits == 0 {
            fx.push(Effect::Message("padrão não encontrado".into()));
            return;
        }
        self.head = range.start;
        fx.push(Effect::Replace { cursor: range.start, range, text });
        fx.push(Effect::Message(format!("{hits} substituições")));
    }
}

fn map_lines(lines: &[&str], f: impl Fn(&str) -> String) -> String {
    let out: Vec<String> =
        lines.iter().map(|l| if l.trim().is_empty() { l.to_string() } else { f(l) }).collect();
    out.join("\n")
}

fn flip(k: char) -> char {
    match k {
        'f' => 'F',
        'F' => 'f',
        't' => 'T',
        _ => 't',
    }
}

fn find_char(t: &str, h: usize, k: char, c: char, n: usize, repeat: bool) -> Option<usize> {
    let (ls, le) = (line_start(t, h), line_end(t, h));
    if matches!(k, 'f' | 't') {
        let mut from = next(t, h);
        // `;` após `t` não deve ficar preso no mesmo caractere
        if repeat && k == 't' && at(t, from) == Some(c) && n == 1 {
            from = next(t, from);
        }
        let p = t.get(from..le)?.match_indices(c).nth(n - 1)?.0 + from;
        Some(if k == 't' { prev(t, p) } else { p })
    } else {
        let mut to = h;
        if repeat && k == 'T' && to > ls && at(t, prev(t, to)) == Some(c) && n == 1 {
            to = prev(t, to);
        }
        let p = t[ls..to].rmatch_indices(c).nth(n - 1)?.0 + ls;
        Some(if k == 'T' { next(t, p) } else { p })
    }
}

fn paragraph(t: &str, i: usize, fwd: bool) -> usize {
    let blank = |s: usize| t[s..line_end(t, s)].trim().is_empty();
    let mut s = line_start(t, i);
    let mut seen = !blank(s);
    loop {
        if fwd {
            let e = line_end(t, s);
            if e >= t.len() {
                return t.len();
            }
            s = e + 1;
        } else {
            if s == 0 {
                return 0;
            }
            s = line_start(t, s - 1);
        }
        if blank(s) && seen {
            return s;
        }
        seen |= !blank(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Editor mínimo: `|` marca o cursor.
    struct Ed {
        vim: Vim,
        text: String,
        sel: Range<usize>,
        rev: bool,
        fx: Vec<Effect>,
    }

    impl Ed {
        fn new(s: &str) -> Self {
            let p = s.find('|').unwrap();
            Ed { vim: Vim::default(), text: s.replacen('|', "", 1), sel: p..p, rev: false, fx: vec![] }
        }
        fn press(&mut self, k: Key) {
            let text = self.text.clone();
            let out = self.vim.key(k, &View {
                text: &text,
                selection: self.sel.clone(),
                reversed: self.rev,
                page: 10,
                tab: 2,
                comment: Some("//"),
            });
            if !out.handled {
                let c = match k {
                    Key::Char(c) => c,
                    Key::Enter => '\n',
                    _ => return,
                };
                self.text.insert(self.sel.end, c);
                let p = self.sel.end + c.len_utf8();
                self.sel = p..p;
            }
            for e in &out.effects {
                match e {
                    Effect::Move(p) => self.sel = *p..*p,
                    Effect::Select { range, reversed } => {
                        self.sel = range.clone();
                        self.rev = *reversed;
                    }
                    Effect::Replace { range, text, cursor } => {
                        self.text.replace_range(range.clone(), text);
                        self.sel = *cursor..*cursor;
                    }
                    _ => {}
                }
            }
            self.fx.extend(out.effects);
        }
        fn keys(mut self, s: &str) -> Self {
            for c in s.chars() {
                self.press(match c {
                    '⎋' => Key::Esc,
                    '⏎' => Key::Enter,
                    c => Key::Char(c),
                });
            }
            self
        }
        fn show(&self) -> String {
            let mut s = self.text.clone();
            s.insert(self.sel.end, '|');
            s
        }
    }

    #[track_caller]
    fn check(before: &str, keys: &str, after: &str) {
        assert_eq!(Ed::new(before).keys(keys).show(), after, "teclas: {keys}");
    }

    #[test]
    fn motions() {
        check("|foo bar.baz", "w", "foo |bar.baz");
        check("|foo bar.baz", "wwl", "foo bar.|baz");
        check("|foo bar.baz", "2W", "foo bar.ba|z");
        check("foo ba|r", "b", "foo |bar");
        check("|foo bar", "ee", "foo ba|r");
        check("|abc\nd\nefg", "$jj", "abc\nd\nef|g");
        check("ab|c\nd\nefg", "jj", "abc\nd\nef|g");
        check("|a\nb\nc", "G", "a\nb\n|c");
        check("a\nb\n|c", "gg", "|a\nb\nc");
        check("a\nb\n|c", "2G", "a\n|b\nc");
        check("|a(b(c))d", "%", "a(b(c)|)d");
        check("|a,b,c", "f,;", "a,b|,c");
        check("|a,b,c", "t,;", "a,|b,c");
        check("|a\n\nb\n\nc", "}}", "a\n\nb\n|\nc");
    }

    #[test]
    fn operators() {
        check("|foo bar", "dw", "|bar");
        check("foo |bar\nx", "dw", "foo| \nx");
        check("a\n|b\nc", "dd", "a\n|c");
        check("a\n|b", "dd", "|a");
        check("|a", "dd", "|");
        check("|a\nb\nc\nd", "2dd", "|c\nd");
        check("|a\nb\nc", "dj", "|c");
        check("|foo bar", "cwxy⎋", "x|y bar");
        check("x |a b", "cwz⎋", "x |z b");
        check("f(a, |b)", "ci(x⎋", "f(|x)");
        check("f(|a, b)", "da(", "|f");
        check("s = \"a|b\"", "ci\"z⎋", "s = \"|z\"");
        check("|foo bar", "gUiw", "|FOO bar");
        check("  |a\nb", ">>", "    |a\nb");
        check("    |a", "<<", "  |a");
        check("<a><b>x|y</b></a>", "dit", "<a><b>|</b></a>");
        check("|foo bar baz", "d2w", "|baz");
        check("ab|c def", "D", "a|b");
    }

    #[test]
    fn insert_paste_and_repeat() {
        check("|ab", "ax⎋", "a|xb");
        check("fn {|}", "oa⎋", "fn {}\n|a");
        check("  |a", "Ob⎋", "  |b\n  a");
        check("|a\nb", "yyjp", "a\nb\n|a");
        check("|a\nb", "ddp", "b\n|a");
        check("|ab", "xp", "b|a");
        check("|a a a", "cwxy⎋w.w.", "xy xy x|y");
        check("|a\nb\nc\nd", "dd.", "|c\nd");
        check("|a b", "A;⎋", "a b|;");
        check("|a\nb", "A;⎋j.", "a;\nb|;");
        check("|a\n  b", "J", "a| b");
        check("|aé", "~l~", "AÉ|");
    }

    #[test]
    fn visual() {
        check("|foo bar", "ved", "| bar");
        check("|a\nb\nc", "Vjd", "|c");
        check("|foo bar", "viwcx⎋", "|x bar");
        check("a|bc", "vhd", "|c");
        assert_eq!(Ed::new("|abc").keys("vl").sel, 0..2);
        assert_eq!(Ed::new("|foo").keys("v⎋").vim.mode, Mode::Normal);
    }

    #[test]
    fn comment_toggle() {
        check("  |a\n\n    b", "gcG", "  |// a\n\n  //   b");
        check("  // |a", "gcc", "  |a");
    }

    #[test]
    fn search_and_ex() {
        check("|a foo b foo", "/foo⏎", "a |foo b foo");
        check("|a foo b foo", "/foo⏎n", "a foo b |foo");
        check("|a foo b foo", "/foo⏎N", "a foo b |foo");
        check("|foo b foo", "*", "foo b |foo");
        check("|a a\na", ":%s/a/b/g⏎", "|b b\nb");
        check("|a a\na", ":s/a/b/⏎", "|b a\na");
        check("|a1", r":s/(\w)(\d)/\2\1/⏎", "|1a");
        check("|a\nb\nc", ":3⏎", "a\nb\n|c");
        assert_eq!(Ed::new("|").keys(":wq⏎").fx, [Effect::Save, Effect::Close { force: false }]);
    }

    /// Nenhuma sequência pode quebrar limite de caractere UTF-8 ou sair do texto.
    #[test]
    fn never_panics() {
        let alphabet: Vec<char> = "hjklwbeWBE0^$GgfFtT;,%{}nN*dcyxXsSDCYpPoOaAiIJr~uvV.><'\"()[]123é⎋⎋⎋⏎/".chars().collect();
        let mut seed = 42u64;
        for _ in 0..4000 {
            let mut ed = Ed::new("olá |mundo\n\n  fn é(a, \"ção\") {\n\t}\n<a>ü</a>");
            for _ in 0..25 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let c = alphabet[(seed >> 33) as usize % alphabet.len()];
                ed = ed.keys(&c.to_string());
                assert!(ed.text.is_char_boundary(ed.sel.start) && ed.text.is_char_boundary(ed.sel.end));
            }
        }
    }
}
