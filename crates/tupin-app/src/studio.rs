//! Agent Studio: salas em pixel art, conversa, plano e aprovações.

use crate::office::view::Scene;
use crate::office::{self, Office, Worker};
use crate::theme::{config, hex, mono, palette};
use crate::ui::{glyph, heading, icon, icon_button};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use gpui_component::text::TextView;
use gpui_component::{Disableable as _, Sizable as _};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tupin_core::agent::{Activity, Ask, Entry, Event, MAIN, Phase, Request, Session, Status};
use tupin_core::config::Provider;

const FRAME: Duration = Duration::from_millis(1000 / office::FPS);
/// Entradas mostradas na conversa; o começo de sessões longas fica recolhido.
const VISIBLE: usize = 150;

pub enum StudioEvent {
    /// O agente alterou arquivos do projeto.
    FilesChanged(PathBuf),
    NeedsYou { root: PathBuf, title: String, what: String },
    Finished { title: String, ok: bool },
    FocusProject(PathBuf),
    OpenFile(PathBuf),
    /// Pedido vindo da janela do escritório.
    ShowConversation,
    OpenOffice,
}

struct Item {
    id: u64,
    session: Session,
}

pub struct Studio {
    items: Vec<Item>,
    active: BTreeMap<PathBuf, u64>,
    root: PathBuf,
    next_id: u64,
    tx: UnboundedSender<(u64, Event)>,
    pub input: Entity<TextareaState>,
    provider: Provider,
    phase: Phase,
    pub office: Entity<Office>,
    scene: Entity<Scene>,
    /// A janela do escritório está aberta.
    pub office_open: bool,
    animating: bool,
    /// Agente escolhido no escritório ou na lista.
    selected: Option<office::Key>,
    /// Ator cujo histórico está em foco.
    actor: Option<String>,
    expanded: Option<String>,
    answers: BTreeMap<String, String>,
    scroll: ScrollHandle,
    follow: bool,
    pub visible: bool,
    /// Arquivo aberto no editor, oferecido como contexto.
    pub current_file: Option<PathBuf>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<StudioEvent> for Studio {}

impl Studio {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = unbounded::<(u64, Event)>();
        cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                // aplica de uma vez tudo o que já chegou
                let mut batch = vec![first];
                while let Ok(e) = rx.try_recv() {
                    batch.push(e);
                }
                if this.update(cx, |s, cx| s.on_events(batch, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                if this.update(cx, |s, cx| s.animate(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let office = cx.new(|_| Office::default());
        let input = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx).submit_on_enter(true);
            s.set_auto_grow(2, 8, cx);
            s
        });
        let sub = cx.subscribe_in(&input, window, |s, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { shift: false, .. }) {
                s.submit(window, cx);
            }
        });
        Studio {
            items: vec![],
            active: BTreeMap::new(),
            root: PathBuf::new(),
            next_id: 1,
            tx,
            input,
            provider: config(cx).ai.default_provider,
            phase: Phase::Plan,
            scene: {
                let me = cx.entity();
                cx.new(|cx| Scene::new(me, office.clone(), true, cx))
            },
            office,
            office_open: false,
            animating: true,
            selected: None,
            actor: None,
            expanded: None,
            answers: BTreeMap::new(),
            scroll: ScrollHandle::new(),
            follow: true,
            visible: true,
            current_file: None,
            _subs: vec![sub],
        }
    }

    // ---- consultas para o resto da IDE -----------------------------------------

    /// (trabalhando, esperando resposta) no projeto.
    pub fn counts(&self, root: &Path) -> (usize, usize) {
        let of = |s: Status| self.items.iter().filter(|i| i.session.root == root && i.session.status == s).count();
        (of(Status::Working), of(Status::Waiting))
    }

    pub fn busy(&self) -> bool {
        self.items.iter().any(|i| matches!(i.session.status, Status::Working | Status::Waiting))
    }

    // ---- ações ----------------------------------------------------------------

    pub fn set_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.root != root {
            self.root = root;
            self.reset_view();
            cx.notify();
        }
    }

    pub fn close_root(&mut self, root: &Path, cx: &mut Context<Self>) {
        self.items.retain(|i| i.session.root != root);
        self.active.remove(root);
        cx.notify();
    }

    /// Quem a câmera do painel segue quando ninguém foi escolhido.
    pub fn focus_key(&self) -> Option<office::Key> {
        let i = self.current()?;
        let busy = |a: &&tupin_core::agent::Actor| a.finished.is_none() && a.activity == Activity::Waiting;
        let who = i.session.actors.iter().find(busy).map_or(MAIN, |a| a.id.as_str());
        Some((i.id, who.to_string()))
    }

    pub fn selected_key(&self) -> Option<office::Key> {
        self.selected.clone()
    }

    /// Clique num personagem: destaca e filtra a conversa quando ela é a atual.
    pub fn pick_guest(&mut self, key: Option<office::Key>, cx: &mut Context<Self>) {
        self.selected = if key == self.selected { None } else { key };
        let current = self.active.get(&self.root).copied();
        self.actor = self.selected.as_ref().filter(|k| Some(k.0) == current).map(|k| k.1.clone());
        self.office.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    pub fn open_session(&mut self, id: u64, cx: &mut Context<Self>) {
        self.select(id, cx);
    }

    pub fn new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active.remove(&self.root);
        self.reset_view();
        self.focus_input(window, cx);
        cx.notify();
    }

    pub fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.focus(window, cx));
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.current_mut() {
            i.session.interrupt();
            cx.notify();
        }
    }

    fn reset_view(&mut self) {
        self.actor = None;
        self.selected = None;
        self.expanded = None;
        self.answers.clear();
        self.follow = true;
        self.scroll.scroll_to_bottom();
    }

    fn current(&self) -> Option<&Item> {
        let id = self.active.get(&self.root)?;
        self.items.iter().find(|i| i.id == *id)
    }

    fn current_mut(&mut self) -> Option<&mut Item> {
        let id = *self.active.get(&self.root)?;
        self.items.iter_mut().find(|i| i.id == id)
    }

    fn select(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(i) = self.items.iter().find(|i| i.id == id) else { return };
        let root = i.session.root.clone();
        self.active.insert(root.clone(), id);
        self.reset_view();
        if root != self.root {
            cx.emit(StudioEvent::FocusProject(root));
        }
        cx.notify();
    }

    fn close(&mut self, id: u64, cx: &mut Context<Self>) {
        self.items.retain(|i| i.id != id);
        self.active.retain(|_, v| *v != id);
        let last = self.items.iter().rev().find(|i| i.session.root == self.root).map(|i| i.id);
        if let Some(last) = last {
            self.active.entry(self.root.clone()).or_insert(last);
        }
        self.reset_view();
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() || self.root.as_os_str().is_empty() {
            return;
        }
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        if self.current().is_none() {
            let id = self.next_id;
            self.next_id += 1;
            let tx = self.tx.clone();
            let sink = Arc::new(move |e| drop(tx.unbounded_send((id, e))));
            let ai = config(cx).ai.clone();
            let session = Session::new(self.provider, self.root.clone(), self.phase, ai, sink);
            self.items.push(Item { id, session });
            self.active.insert(self.root.clone(), id);
        }
        self.reset_view();
        if let Some(i) = self.current_mut() {
            i.session.send(&text);
        }
        self.animating = true;
        cx.notify();
    }

    fn on_events(&mut self, batch: Vec<(u64, Event)>, cx: &mut Context<Self>) {
        for (id, e) in batch {
            let Some(i) = self.items.iter_mut().find(|i| i.id == id) else { continue };
            let before = i.session.status;
            // qualquer ferramenta pode ter mexido em arquivos
            let touched = matches!(e, Event::ToolEnd { .. } | Event::TurnEnd { .. });
            i.session.apply(e);
            self.animating = true;
            let s = &i.session;
            if touched {
                cx.emit(StudioEvent::FilesChanged(s.root.clone()));
            }
            if before != s.status {
                match s.status {
                    Status::Waiting => {
                        let what = match s.requests.first().map(|r| &r.ask) {
                            Some(Ask::Plan(_)) => "O plano está pronto para revisão",
                            Some(Ask::Questions(_)) => "O agente tem uma pergunta",
                            _ => "O agente pede autorização",
                        };
                        cx.emit(StudioEvent::NeedsYou {
                            root: s.root.clone(),
                            title: s.title.clone(),
                            what: what.into(),
                        });
                    }
                    Status::Idle | Status::Failed if before == Status::Working => {
                        cx.emit(StudioEvent::Finished { title: s.title.clone(), ok: s.status == Status::Idle });
                    }
                    _ => {}
                }
            }
        }
        if self.follow {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    /// A janela do escritório vive sempre; o painel, só enquanto algum agente se mexe.
    fn animate(&mut self, cx: &mut Context<Self>) {
        if !(self.office_open || self.visible && self.animating) {
            return;
        }
        let animated = config(cx).ui.animations;
        let names: Vec<String> = self.items.iter().map(|i| folder(&i.session.root)).collect();
        let workers: Vec<Worker> = self
            .items
            .iter()
            .zip(&names)
            .flat_map(|(i, project)| {
                i.session.actors.iter().map(move |actor| Worker {
                    session: i.id,
                    project,
                    actor,
                    building: i.session.phase == Phase::Build,
                })
            })
            .collect();
        use chrono::Timelike as _;
        let now = chrono::Local::now();
        let hour = now.hour() as f32 + now.minute() as f32 / 60.;
        self.animating = self.office.update(cx, |o, cx| {
            let moving = o.step(&workers, hour);
            // sem animação: anda tudo de uma vez e desenha só quando algo muda
            if animated || o.settle(&workers, hour) {
                cx.notify();
            }
            moving
        });
    }

    // ---- desenho --------------------------------------------------------------

    fn sessions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let current = self.active.get(&self.root).copied();
        let list: Vec<_> = self.items.iter().filter(|i| i.session.root == self.root).collect();
        div()
            .id("sessions")
            .flex()
            .flex_none()
            .gap_1()
            .px_2()
            .py_1()
            .overflow_x_scroll()
            .children(list.into_iter().map(|i| {
                let id = i.id;
                let on = Some(id) == current;
                div()
                    .id(("session", id))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1p5()
                    .h(px(24.))
                    .max_w(px(180.))
                    .px_2()
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(on, |s| s.bg(hex(p.raised)))
                    .when(!on, |s| s.text_color(hex(p.muted)).hover(|s| s.bg(hex(p.raised))))
                    .child(glyph(icon::DOT, status_color(i.session.status, p), cx).text_size(px(9.)))
                    .child(div().truncate().child(i.session.title.clone()))
                    .child(
                        div()
                            .id(("close-session", id))
                            .font_family(mono(cx))
                            .text_color(hex(p.comment))
                            .hover(|s| s.text_color(hex(p.red)))
                            .child(icon::CLOSE)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                s.close(id, cx);
                            })),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.select(id, cx)))
            }))
    }

    fn crew(&self, i: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        div()
            .id("crew")
            .flex()
            .flex_col()
            .flex_none()
            .max_h(px(112.))
            .overflow_y_scroll()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(hex(p.border))
            .children(i.session.actors.iter().map(|a| {
                let id = a.id.clone();
                let key = (i.id, a.id.clone());
                let guest = self.office.read(cx).guest(&key).map(|g| (g.name, g.color(), g.whereabouts()));
                let on = self.actor.as_ref() == Some(&a.id);
                let detail = if a.detail.is_empty() { a.task.clone() } else { a.detail.clone() };
                crate::ui::row(SharedString::from(format!("actor-{id}")), on, cx)
                    .h(px(22.))
                    .text_size(px(12.))
                    .child(glyph(icon::DOT, activity_color(a.activity, p), cx).text_size(px(9.)))
                    .when_some(guest, |s, (name, color, _)| {
                        s.child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(hex(color)).child(name))
                    })
                    .child(div().flex_none().child(a.name.clone()))
                    .child(div().flex_none().text_color(hex(p.muted)).child(a.activity.label()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono(cx))
                            .text_size(px(11.))
                            .text_color(hex(p.comment))
                            .child(detail),
                    )
                    .when_some(guest, |s, (.., place)| {
                        s.child(div().flex_none().text_size(px(11.)).text_color(hex(p.comment)).child(place))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.pick_guest(Some(key.clone()), cx)))
            }))
    }

    fn entry(&self, n: usize, e: &Entry, session: &Session, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let nested = |actor: &str| (actor != MAIN).then(|| session.actor(actor).map(|a| a.name.clone())).flatten();
        match e {
            Entry::User(t) => div()
                .px_3()
                .py_2()
                .rounded(px(6.))
                .bg(hex(p.raised))
                .text_size(px(13.))
                .child(t.clone())
                .into_any_element(),
            Entry::Assistant { actor, text, .. } => div()
                .flex()
                .flex_col()
                .text_size(px(13.))
                .when_some(nested(actor), |s, name| {
                    s.pl_3().border_l_2().border_color(hex(p.border)).child(heading(name, cx))
                })
                .child(TextView::markdown(("md", n), text.clone()).selectable(true))
                .into_any_element(),
            Entry::Plan(t) => div()
                .px_3()
                .py_2()
                .rounded(px(6.))
                .border_1()
                .border_color(hex(p.accent).opacity(0.5))
                .text_size(px(13.))
                .child(heading("Plano", cx).text_color(hex(p.accent)).mb_1())
                .child(TextView::markdown(("plan", n), t.clone()).selectable(true))
                .into_any_element(),
            Entry::Note { text, error } => div()
                .text_size(px(12.))
                .text_color(hex(if *error { p.red } else { p.muted }))
                .child(text.clone())
                .into_any_element(),
            Entry::Tool { actor, id, name, summary, output, ok } => {
                let open = self.expanded.as_ref() == Some(id);
                let (g, c) = match ok {
                    None => (icon::DOT, p.yellow),
                    Some(true) => (icon::CHECK, p.green),
                    Some(false) => (icon::ERROR, p.red),
                };
                let toggle = id.clone();
                let file = matches!(name.as_str(), "Edit" | "Write" | "Read" | "MultiEdit")
                    .then(|| session.root.join(summary))
                    .filter(|f| f.is_file());
                div()
                    .flex()
                    .flex_col()
                    .when(actor != MAIN, |s| s.pl_3().border_l_2().border_color(hex(p.border)))
                    .child(
                        div()
                            .id(("tool", n))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .child(glyph(g, hex(c), cx).text_size(px(11.)))
                            .child(div().flex_none().text_color(hex(p.muted)).child(name.clone()))
                            .child(
                                div()
                                    .id(("tool-arg", n))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono(cx))
                                    .when_some(file, |s, f| {
                                        s.hover(|s| s.text_color(hex(p.accent))).on_click(cx.listener(
                                            move |_, _, _, cx| {
                                                cx.stop_propagation();
                                                cx.emit(StudioEvent::OpenFile(f.clone()));
                                            },
                                        ))
                                    })
                                    .child(summary.clone()),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.expanded = if s.expanded.as_ref() == Some(&toggle) { None } else { Some(toggle.clone()) };
                                cx.notify();
                            })),
                    )
                    .when(open && !output.is_empty(), |s| {
                        s.child(code(("out", n), output.clone(), 260., cx).mt_1())
                    })
                    .into_any_element()
            }
        }
    }

    fn request(&self, r: &Request, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let card = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .m_2()
            .p_3()
            .rounded(px(6.))
            .border_1()
            .border_color(hex(p.accent))
            .bg(hex(p.bg));
        let (yes, no) = (r.id.clone(), r.id.clone());
        let approve = cx.listener(move |s: &mut Self, _: &ClickEvent, _, cx| {
            if let Some(i) = s.current_mut() {
                i.session.approve(&yes);
                s.phase = i_phase(s);
            }
            cx.notify();
        });
        let deny = cx.listener(move |s: &mut Self, _: &ClickEvent, _, cx| {
            if let Some(i) = s.current_mut() {
                i.session.deny(&no, "");
            }
            cx.notify();
        });
        match &r.ask {
            Ask::Plan(_) => card
                .child(div().text_size(px(13.)).child("O plano acima está pronto. Para mudar algo, escreva abaixo."))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Button::new("approve").primary().small().label("Aprovar e construir").on_click(approve)),
                )
                .into_any_element(),
            Ask::Tool { name, summary, detail } => card
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .text_size(px(13.))
                        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                        .child(div().min_w_0().truncate().text_color(hex(p.muted)).child(summary.clone())),
                )
                .child(code("ask", detail.clone(), 180., cx))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Button::new("approve").primary().small().label("Autorizar").on_click(approve))
                        .child(Button::new("deny").small().label("Negar").on_click(deny)),
                )
                .into_any_element(),
            Ask::Questions(qs) => {
                let ready = qs.iter().all(|q| self.answers.contains_key(&q.text));
                let id = r.id.clone();
                card.id("questions")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .children(qs.iter().enumerate().map(|(n, q)| {
                        let chosen = self.answers.get(&q.text).cloned().unwrap_or_default();
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .text_size(px(13.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(q.text.clone()))
                            .children(q.options.iter().enumerate().map(|(m, (label, about))| {
                                let on = chosen.split(", ").any(|c| c == label);
                                let (question, label2, multi) = (q.text.clone(), label.clone(), q.multi);
                                div()
                                    .id(("option", n * 100 + m))
                                    .px_2()
                                    .py_1()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(hex(if on { p.accent } else { p.border }))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hex(p.raised)))
                                    .child(label.clone())
                                    .child(div().text_size(px(12.)).text_color(hex(p.muted)).child(about.clone()))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        let a = s.answers.entry(question.clone()).or_default();
                                        if multi {
                                            let mut v: Vec<&str> = a.split(", ").filter(|x| !x.is_empty()).collect();
                                            match v.iter().position(|x| *x == label2) {
                                                Some(i) => drop(v.remove(i)),
                                                None => v.push(&label2),
                                            }
                                            *a = v.join(", ");
                                        } else {
                                            *a = label2.clone();
                                        }
                                        if a.is_empty() {
                                            s.answers.remove(&question);
                                        }
                                        cx.notify();
                                    }))
                            }))
                    }))
                    .child(Button::new("answer").primary().small().label("Responder").disabled(!ready).on_click(
                        cx.listener(move |s, _, _, cx| {
                            let answers = std::mem::take(&mut s.answers);
                            if let Some(i) = s.current_mut() {
                                i.session.answer(&id, answers);
                            }
                            cx.notify();
                        }),
                    ))
                    .into_any_element()
            }
        }
    }

    fn prompt(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let current = self.current();
        let provider = current.map_or(self.provider, |i| i.session.provider);
        let phase = current.map_or(self.phase, |i| i.session.phase);
        let working = current.is_some_and(|i| matches!(i.session.status, Status::Working | Status::Waiting));
        let new = current.is_none();
        let chip = |id: &'static str, label: &'static str, on: bool, enabled: bool| {
            div()
                .id(id)
                .px_2()
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .text_size(px(12.))
                .when(on, |s| s.bg(hex(p.raised)).text_color(hex(p.fg)))
                .when(!on, |s| s.text_color(hex(p.muted)))
                .when(enabled, |s| s.cursor_pointer().hover(|s| s.text_color(hex(p.fg))))
                .child(label)
        };
        let set_provider = |v: Provider| {
            cx.listener(move |s: &mut Self, _: &ClickEvent, _, cx| {
                if s.current().is_none() {
                    s.provider = v;
                    cx.notify();
                }
            })
        };
        let set_phase = |v: Phase| {
            cx.listener(move |s: &mut Self, _: &ClickEvent, _, cx| {
                s.phase = v;
                if let Some(i) = s.current_mut() {
                    i.session.set_phase(v);
                }
                cx.notify();
            })
        };
        let file = self.current_file.as_ref().and_then(|f| f.strip_prefix(&self.root).ok()).map(|f| f.display().to_string());
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .m_2()
            .p_2()
            .rounded(px(6.))
            .border_1()
            .border_color(hex(p.border))
            .bg(hex(p.bg))
            .child(Textarea::new(&self.input).appearance(false).bordered(false).text_size(px(13.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(new || provider == Provider::Claude, |s| {
                        s.child(chip("claude", "Claude", provider == Provider::Claude, new).on_click(set_provider(Provider::Claude)))
                    })
                    .when(new || provider == Provider::Codex, |s| {
                        s.child(chip("codex", "GPT", provider == Provider::Codex, new).on_click(set_provider(Provider::Codex)))
                    })
                    .child(div().w(px(1.)).h(px(14.)).mx_1().bg(hex(p.border)))
                    .child(chip("plan", "Plan", phase == Phase::Plan, !working).on_click(set_phase(Phase::Plan)))
                    .child(chip("build", "Build", phase == Phase::Build, !working).on_click(set_phase(Phase::Build)))
                    .child(div().flex_1())
                    .when_some(file, |s, f| {
                        s.child(icon_button("context", icon::ADD, "Citar o arquivo aberto", cx).on_click(cx.listener(
                            move |s, _, window, cx| {
                                let text = format!("`{f}` ");
                                s.input.update(cx, |i, cx| {
                                    i.insert(text, window, cx);
                                    i.focus(window, cx);
                                });
                            },
                        )))
                    })
                    .when(working, |s| {
                        s.child(
                            icon_button("stop", icon::STOP, "Interromper", cx)
                                .text_color(hex(p.red))
                                .on_click(cx.listener(|s, _, _, cx| s.stop(cx))),
                        )
                    })
                    .child(
                        icon_button("send", icon::SEND, "Enviar (Enter)", cx)
                            .text_color(hex(p.accent))
                            .on_click(cx.listener(|s, _, window, cx| s.submit(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
impl Studio {
    /// Sessão pronta para imagens, sem nenhum processo por trás.
    pub fn demo(&mut self, root: PathBuf, title: &str, actors: Vec<tupin_core::agent::Actor>, entries: Vec<Entry>) {
        let mut session = Session::new(Provider::Claude, root.clone(), Phase::Build, Default::default(), Arc::new(|_| ()));
        session.title = title.into();
        session.actors = actors;
        session.entries = entries;
        session.status = Status::Working;
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Item { id, session });
        self.active.insert(root, id);
        self.animating = true;
    }
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        self.animate(cx);
    }

    pub fn session(&self) -> Option<&Session> {
        self.current().map(|i| &i.session)
    }
    pub fn approve_first(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.current_mut() {
            let id = i.session.requests[0].id.clone();
            i.session.approve(&id);
        }
        cx.notify();
    }
}

/// Fase da sessão atual, para o seletor acompanhar a aprovação do plano.
fn i_phase(s: &Studio) -> Phase {
    s.current().map_or(s.phase, |i| i.session.phase)
}

pub fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

pub fn folder(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn code(id: impl Into<ElementId>, text: String, max: f32, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id.into())
        .max_h(px(max))
        .overflow_y_scroll()
        .p_2()
        .rounded(px(4.))
        .bg(hex(p.panel))
        .font_family(mono(cx))
        .text_size(px(12.))
        .child(text)
}

fn status_label(s: &Session) -> &'static str {
    match s.status {
        Status::Working if s.phase == Phase::Plan => "planejando",
        Status::Working => "construindo",
        Status::Waiting => "esperando você",
        Status::Idle => "pronto",
        Status::Failed => "falhou",
    }
}

fn status_color(s: Status, p: &tupin_core::theme::Palette) -> Hsla {
    hex(match s {
        Status::Working => p.yellow,
        Status::Waiting => p.accent,
        Status::Idle => p.comment,
        Status::Failed => p.red,
    })
}

fn activity_color(a: Activity, p: &tupin_core::theme::Palette) -> Hsla {
    hex(match a {
        Activity::Waiting => p.accent,
        Activity::Error => p.red,
        Activity::Done => p.green,
        Activity::Idle => p.comment,
        _ => p.yellow,
    })
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let hint = match self.current().map(|i| (&i.session, i.session.requests.first().map(|r| &r.ask))) {
            None => "Descreva a tarefa…",
            Some((_, Some(Ask::Plan(_)))) => "O que mudar no plano?",
            Some((_, Some(Ask::Tool { .. }))) => "Negar e explicar o que fazer…",
            Some((_, Some(Ask::Questions(_)))) => "Ou responda com suas palavras…",
            Some((s, None)) if s.status == Status::Working => "Acrescentar uma instrução…",
            _ => "Continuar a conversa…",
        };
        self.input.update(cx, |i, cx| {
            if i.presentation().placeholder().as_ref() != hint {
                i.set_placeholder(hint, window, cx);
            }
        });
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(40.))
            .pl_3()
            .pr_2()
            .child(heading("Agentes", cx).text_size(px(13.)).text_color(hex(p.fg)).flex_1())
            .child(
                icon_button("office", icon::OFFICE, "Abrir o escritório (Ctrl+Shift+O)", cx)
                    .when(self.office_open, |s| s.text_color(hex(p.accent)))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(StudioEvent::OpenOffice))),
            )
            .child(
                icon_button("new", icon::ADD, "Nova sessão", cx)
                    .on_click(cx.listener(|s, _, window, cx| s.new_session(window, cx))),
            );
        let base = div().flex().flex_col().size_full().child(header);
        let height = (window.viewport_size().height.as_f32() * 0.25).clamp(150., 300.);
        let base = base.child(div().h(px(height)).flex_none().child(self.scene.clone()));
        let has_sessions = self.items.iter().any(|i| i.session.root == self.root);
        let base = base.when(has_sessions, |s| s.child(self.sessions(cx)));
        let Some(i) = self.current() else {
            return base
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap_2()
                        .px_4()
                        .text_size(px(13.))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Planeje com um agente"))
                        .child(div().text_color(hex(p.muted)).child(
                            "Em Plan ele só lê o projeto e devolve um plano. Você revisa, aprova e acompanha a construção.",
                        )),
                )
                .child(self.prompt(cx))
                .into_any_element();
        };
        let s = &i.session;
        let shown: Vec<(usize, &Entry)> = s
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| match (&self.actor, e) {
                (None, _) => true,
                (Some(a), Entry::Assistant { actor, .. } | Entry::Tool { actor, .. }) => a == actor,
                (Some(a), _) => a == MAIN,
            })
            .collect();
        let skip = shown.len().saturating_sub(VISIBLE);
        let entries: Vec<AnyElement> = shown[skip..].iter().map(|(n, e)| self.entry(*n, e, s, cx)).collect();
        let info = [
            s.model.clone(),
            if s.cost > 0. { format!("US$ {:.2}", s.cost) } else { String::new() },
            match s.touched.len() {
                0 => String::new(),
                n => plural(n, "arquivo"),
            },
        ];
        let sandbox = s.provider == Provider::Codex && s.phase == Phase::Build;
        let info = info.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
        base.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .h(px(28.))
                    .text_size(px(12.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(status_label(s)))
                    .child(div().flex_1().min_w_0().truncate().text_color(hex(p.muted)).child(info)),
            )
            .when(sandbox, |b| {
                b.child(
                    div().flex_none().px_3().pb_1().text_size(px(12.)).text_color(hex(p.yellow)).child(
                        "No Build, o GPT roda comandos dentro do sandbox do projeto sem pedir autorização a cada um.",
                    ),
                )
            })
            .child(self.crew(i, cx))
            .child(
                div()
                    .id("transcript")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(cx.listener(|s, e: &ScrollEvent, _, _| {
                        let up = e.delta.pixel_delta(px(16.)).y > px(0.);
                        let left = s.scroll.max_offset().y + s.scroll.offset().y;
                        s.follow = !up && left < px(60.);
                    }))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(skip > 0, |s| {
                        s.child(div().text_size(px(12.)).text_color(hex(p.muted)).child(format!("{skip} itens anteriores")))
                    })
                    .children(entries.into_iter().map(|e| div().flex_none().child(e))),
            )
            .when_some(s.requests.first(), |b, r| b.child(self.request(r, cx)))
            .child(self.prompt(cx))
            .into_any_element()
    }
}
