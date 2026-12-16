//! Seletor com busca fuzzy: arquivos, comandos, abas e temas.

use crate::commands::{self, Command};
use crate::theme::{hex, mono, palette};
use crate::ui::{file_icon, glyph, icon, keycap};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};
use std::path::{Path, PathBuf};
use tupin_core::project::fuzzy;
use tupin_core::theme::THEMES;

const ROW: f32 = 30.;

#[derive(Clone)]
pub enum Pick {
    File(PathBuf),
    /// Arquivo que ainda não existe, relativo ao projeto.
    New(String),
    Command(Command),
    Tab(usize),
    Theme(&'static str),
}

struct Item {
    label: String,
    detail: String,
    key: String,
    pick: Pick,
}

pub enum PickerEvent {
    Picked(Pick),
    /// Pré-visualização enquanto navega (temas).
    Preview(Pick),
    Dismissed,
}

pub struct Picker {
    input: Entity<InputState>,
    items: Vec<Item>,
    matches: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    loading: bool,
    /// Sem resultado, Enter cria o arquivo digitado.
    creates: bool,
    _sub: Subscription,
}

impl EventEmitter<PickerEvent> for Picker {}

impl Picker {
    fn new(hint: &str, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hint = hint.to_string();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        input.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe(&input, |s, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                s.filter(cx);
            }
        });
        let matches = (0..items.len()).collect();
        Picker {
            input,
            items,
            matches,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            loading: false,
            creates: false,
            _sub: sub,
        }
    }

    pub fn files(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut s = Self::new("Abrir arquivo…", vec![], window, cx);
        s.loading = true;
        s.creates = true;
        let task = cx.background_spawn(async move {
            let mut files = tupin_core::project::files(&root, 100_000);
            files.sort_by_cached_key(|p| (p.components().count(), p.clone()));
            files
                .into_iter()
                .map(|p| Item {
                    label: name(&p),
                    detail: p.parent().map(|d| d.display().to_string()).unwrap_or_default(),
                    key: p.display().to_string(),
                    pick: Pick::File(root.join(p)),
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let items = task.await;
            let _ = this.update(cx, |s, cx| {
                s.items = items;
                s.loading = false;
                s.filter(cx);
            });
        })
        .detach();
        s
    }

    pub fn commands(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let items = commands::ALL
            .iter()
            .filter(|c| c.0 != Command::Palette)
            .map(|c| Item {
                label: c.1.into(),
                detail: c.0.shortcut(),
                key: c.1.into(),
                pick: Pick::Command(c.0),
            })
            .collect();
        Self::new("Executar comando…", items, window, cx)
    }

    pub fn tabs(list: Vec<(String, String)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let items = list
            .into_iter()
            .enumerate()
            .map(|(i, (label, detail))| Item {
                key: format!("{detail}/{label}"),
                label,
                detail,
                pick: Pick::Tab(i),
            })
            .collect();
        Self::new("Ir para aba…", items, window, cx)
    }

    pub fn themes(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current = palette(cx).id;
        let items = THEMES
            .iter()
            .map(|t| Item {
                label: t.name.into(),
                detail: if t.dark { "escuro" } else { "claro" }.into(),
                key: t.name.into(),
                pick: Pick::Theme(t.id),
            })
            .collect();
        let mut s = Self::new("Escolher tema…", items, window, cx);
        s.selected = THEMES.iter().position(|t| t.id == current).unwrap_or(0);
        s
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let q = self.input.read(cx).value().to_string();
        if q.trim().is_empty() {
            self.matches = (0..self.items.len()).collect();
        } else {
            let mut scored: Vec<(i32, usize)> =
                self.items.iter().enumerate().filter_map(|(i, x)| Some((fuzzy(&q, &x.key)?, i))).collect();
            scored.sort_by_key(|(s, i)| (-s, *i));
            self.matches = scored.into_iter().map(|(_, i)| i).collect();
        }
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// Teclas de navegação; `true` se consumiu.
    pub fn key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let ctrl = k.modifiers.control;
        match k.key.as_str() {
            "escape" => cx.emit(PickerEvent::Dismissed),
            "enter" => self.confirm(self.selected, cx),
            "down" => self.step(1, cx),
            "up" => self.step(-1, cx),
            "n" | "j" if ctrl => self.step(1, cx),
            "p" | "k" if ctrl => self.step(-1, cx),
            "pagedown" => self.step(10, cx),
            "pageup" => self.step(-10, cx),
            _ => return false,
        }
        true
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.matches.len() as isize;
        if n == 0 {
            return;
        }
        let to = self.selected as isize + by;
        self.selected = if by.abs() > 1 { to.clamp(0, n - 1) } else { to.rem_euclid(n) } as usize;
        self.scroll.scroll_to_item(self.selected, ScrollStrategy::Center);
        if let Some(&i) = self.matches.get(self.selected) {
            cx.emit(PickerEvent::Preview(self.items[i].pick.clone()));
        }
        cx.notify();
    }

    fn confirm(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(&i) = self.matches.get(n) {
            cx.emit(PickerEvent::Picked(self.items[i].pick.clone()));
        } else if let Some(name) = self.new_file(cx) {
            cx.emit(PickerEvent::Picked(Pick::New(name)));
        }
    }

    /// Nome digitado, quando nenhum arquivo do projeto corresponde.
    fn new_file(&self, cx: &App) -> Option<String> {
        let q = self.input.read(cx).value().trim().to_string();
        (self.creates && !self.loading && self.matches.is_empty() && !q.is_empty() && !q.ends_with('/')).then_some(q)
    }
}

#[cfg(test)]
impl Picker {
    pub fn ready(&self) -> bool {
        !self.loading
    }
}

fn name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let n = self.matches.len();
        let empty = match self.new_file(cx) {
            _ if self.loading => "Lendo o projeto…".to_string(),
            Some(name) => format!("Enter cria {name}"),
            None => "Nada encontrado.".to_string(),
        };
        div()
            .id("picker")
            .occlude()
            .w(px(620.))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(hex(p.border))
            .bg(hex(p.panel))
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Dismissed)))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(hex(p.border))
                    .child(Input::new(&self.input).appearance(false).bordered(false)),
            )
            .when(n == 0, |s| s.child(div().p_4().text_size(px(13.)).text_color(hex(p.muted)).child(empty)))
            .when(n > 0, |s| {
                s.child(
                    uniform_list(
                        "picker-items",
                        n,
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|r| {
                                    let item = &s.items[s.matches[r]];
                                    let on = r == s.selected;
                                    let (g, c) = match &item.pick {
                                        Pick::File(f) => file_icon(f, cx),
                                        Pick::New(f) => file_icon(Path::new(f), cx),
                                        Pick::Tab(_) => file_icon(Path::new(&item.label), cx),
                                        Pick::Theme(id) => (icon::PALETTE, hex(tupin_core::theme::get(id).accent)),
                                        Pick::Command(_) => (icon::COMMAND, hex(p.muted)),
                                    };
                                    let command = matches!(item.pick, Pick::Command(_));
                                    div()
                                        .id(r)
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .h(px(ROW))
                                        .px_3()
                                        .text_size(px(13.))
                                        .cursor_pointer()
                                        .when(on, |s| s.bg(hex(p.raised)))
                                        .hover(|s| s.bg(hex(p.raised)))
                                        .child(glyph(g, c, cx))
                                        .child(div().flex_none().child(item.label.clone()))
                                        .when(command, |s| {
                                            s.child(div().flex_1())
                                                .when(!item.detail.is_empty(), |s| s.child(keycap(item.detail.clone(), cx)))
                                        })
                                        .when(!command, |s| {
                                            s.child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(mono(cx))
                                                    .text_size(px(11.))
                                                    .text_color(hex(p.muted))
                                                    .child(item.detail.clone()),
                                            )
                                        })
                                        .on_click(cx.listener(move |s, _, _, cx| s.confirm(r, cx)))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .h(px(ROW * n.min(12) as f32)),
                )
            })
    }
}
