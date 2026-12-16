//! Mostra o escritório: inteiro na janela própria, ou seguindo um agente no painel.

use super::canvas::Canvas;
use super::room::{DESKS, H, W};
use super::{Guest, Key, Office, Place};
use crate::studio::{Studio, StudioEvent, plural};
use crate::theme::{hex, palette};
use crate::ui::{glyph, icon, icon_button};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::Sizable as _;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use tupin_core::agent::{Activity, MAIN};
use tupin_core::theme::Palette;

/// Pedaço do quadro que aparece, em pixels do quadro.
#[derive(Clone, Copy, Default, PartialEq)]
struct Region {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

type Cache = Rc<RefCell<Option<(CacheKey, Arc<RenderImage>)>>>;
type CacheKey = (u64, [i32; 6], &'static str, Option<Key>);

/// Uma vista do escritório.
pub struct Scene {
    studio: Entity<Studio>,
    /// `true` segue a sessão atual; `false` mostra tudo.
    follow: bool,
    camera: Rc<Cell<Option<(f32, f32)>>>,
    cache: Cache,
    /// Onde e em que escala o quadro foi pintado, para traduzir cliques.
    placed: Rc<Cell<(Point<Pixels>, f32, Region)>>,
    _sub: Subscription,
}

impl Scene {
    pub fn new(studio: Entity<Studio>, office: Entity<Office>, follow: bool, cx: &mut Context<Self>) -> Self {
        Scene {
            _sub: cx.observe(&office, |_, _, cx| cx.notify()),
            studio,
            follow,
            camera: Rc::default(),
            cache: Rc::default(),
            placed: Rc::new(Cell::new((Point::default(), 1., Region::default()))),
        }
    }

    fn region(&self, b: Size<Pixels>, office: &Office, focus: Option<&Key>) -> (Region, f32) {
        let (bw, bh) = (b.width.as_f32().max(1.), b.height.as_f32().max(1.));
        if !self.follow {
            let scale = (bw / W as f32).min(bh / H as f32);
            return (Region { x: 0., y: 0., w: W as f32, h: H as f32 }, scale);
        }
        let scale = (bw / 190.).max(bh / H as f32).max(1.);
        let (w, h) = ((bw / scale).min(W as f32), (bh / scale).min(H as f32));
        let target = focus
            .and_then(|k| office.guest(k))
            .map_or((352., 160.), |g| (g.x + if g.seated_at().is_some() { 12. } else { 0. }, g.y - 12.));
        let (cx, cy) = match self.camera.get() {
            // a câmera alcança o agente sem trancos
            Some((x, y)) => (x + (target.0 - x) * 0.12, y + (target.1 - y) * 0.12),
            None => target,
        };
        self.camera.set(Some((cx, cy)));
        let x = (cx - w / 2.).clamp(0., W as f32 - w).round();
        let y = (cy - h / 2.).clamp(0., H as f32 - h).round();
        (Region { x, y, w, h }, scale)
    }
}

/// Amplia o recorte para pixels de tela, sem suavizar.
fn enlarge(c: &Canvas, r: Region, dw: u32, dh: u32) -> RenderImage {
    let lut = |n: u32, from: f32, len: f32, max: i32| -> Vec<usize> {
        (0..n).map(|i| ((from + (i as f32 + 0.5) * len / n as f32) as i32).clamp(0, max - 1) as usize).collect()
    };
    let (xs, ys) = (lut(dw, r.x, r.w, c.w), lut(dh, r.y, r.h, c.h));
    let stride = dw as usize * 4;
    let mut data = Vec::with_capacity(stride * dh as usize);
    let mut last = usize::MAX;
    for y in ys {
        if y == last {
            data.extend_from_within(data.len() - stride..);
            continue;
        }
        last = y;
        let row = &c.px[y * c.w as usize..];
        for x in &xs {
            // BGRA
            data.extend_from_slice(&(row[*x] | 0xff00_0000).to_le_bytes());
        }
    }
    let buffer = image::RgbaImage::from_raw(dw, dh, data).expect("tamanho calculado acima");
    RenderImage::new(vec![image::Frame::new(buffer)])
}

fn label(window: &Window, text: &str, size: f32, color: Hsla) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text.to_string().into(), px(size), &[run], None)
}

/// Pílula de texto centrada em `at`, sem sair de `area`.
fn pill(at: Point<Pixels>, area: Bounds<Pixels>, line: ShapedLine, bg: Hsla, border: Hsla, window: &mut Window, cx: &mut App) {
    let (pad, h) = (px(6.), px(17.));
    let w = line.width() + pad * 2.;
    let left = area.left() + px(2.);
    let x = (at.x - w / 2.).min(area.right() - w - px(2.)).max(left);
    let y = at.y.max(area.top() + px(2.));
    let b = Bounds::new(point(x, y), size(w, h));
    window.paint_quad(quad(b, px(5.), bg, px(1.), border, BorderStyle::Solid));
    let _ = line.paint(point(x + pad, y), h, TextAlign::Left, None, window, cx);
}

pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    // o fim do caminho diz mais que o começo
    let tail: Vec<char> = s.chars().rev().take(n - 1).collect();
    format!("…{}", tail.into_iter().rev().collect::<String>())
}

fn doing(g: &Guest) -> String {
    let d = g.detail.lines().next().unwrap_or_default();
    match g.activity {
        Activity::Idle | Activity::Done | Activity::Waiting | Activity::Thinking => g.activity.label().to_string(),
        _ if d.is_empty() => g.activity.label().to_string(),
        a => format!("{} {}", a.label(), short(d, 26)),
    }
}

#[allow(clippy::too_many_arguments)]
fn labels(o: &Office, r: Region, origin: Point<Pixels>, scale: f32, area: Bounds<Pixels>, selected: Option<&Key>, p: &Palette, window: &mut Window, cx: &mut App) {
    let at = |x: f32, y: f32| origin + point(px((x - r.x) * scale), px((y - r.y) * scale));
    let small = (scale * 3.6).clamp(9., 13.);
    // plaquinhas das mesas
    for g in &o.guests {
        let Some((x, y)) = g.desk.map(|d| DESKS[d]) else { continue };
        let line = label(window, g.name, small, hex(0x4a2c20));
        let (w, h) = ((line.width() + px(8.)).max(px(26. * scale)), px(7.5 * scale));
        let c = at(x as f32 + 28., y as f32 + 4.6);
        let b = Bounds::new(point(c.x - w / 2., c.y), size(w, h));
        if area.contains(&b.origin) && area.contains(&b.bottom_right()) {
            window.paint_quad(quad(b, px(2.), hex(0xf2d9a8), px(1.), hex(0x5e3a26), BorderStyle::Solid));
            let _ = line.paint(point(c.x - line.width() / 2., c.y), h, TextAlign::Left, None, window, cx);
        }
    }
    let mut order: Vec<_> = o.guests.iter().collect();
    order.sort_by(|a, b| a.y.total_cmp(&b.y));
    for g in order {
        let on = selected == Some(&g.key);
        let head = at(g.x, g.y - 27.);
        if !area.contains(&head) {
            continue;
        }
        let busy = !matches!(g.activity, Activity::Idle | Activity::Done);
        let bg = hex(p.panel).opacity(0.92);
        if g.seated_at().is_some() {
            if busy || on {
                // o balão de sinal ocupa o lugar logo acima da cabeça
                let lift = if matches!(g.activity, Activity::Writing | Activity::Running | Activity::Reading | Activity::Web) { 1. } else { 11. };
                let line = label(window, &doing(g), 11., hex(p.fg));
                let border = hex(if on { p.accent } else { p.border });
                pill(at(g.x + 8., g.y - 25. - lift) - point(px(0.), px(17.)), area, line, bg, border, window, cx);
            }
            continue;
        }
        let text = if on || g.activity == Activity::Waiting { format!("{} · {}", g.name, doing(g)) } else { g.name.to_string() };
        let line = label(window, &text, 11., hex(p.fg));
        let border = hex(if on || g.activity == Activity::Waiting { p.accent } else { p.border });
        pill(at(g.x, g.y + 2.), area, line, bg, border, window, cx);
    }
}

impl Render for Scene {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div()
            .id("scene")
            .size_full()
            .overflow_hidden()
            .bg(hex(0x2a1f30))
            .cursor_pointer()
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, cx| {
                        let p = palette(cx);
                        let (office, focus, selected) = {
                            let s = view.read(cx).studio.read(cx);
                            (s.office.clone(), s.focus_key(), s.selected_key())
                        };
                        let this = view.read(cx);
                        let (r, scale) = this.region(b.size, office.read(cx), selected.as_ref().or(focus.as_ref()));
                        let (cache, placed) = (this.cache.clone(), this.placed.clone());
                        let dpr = window.scale_factor();
                        let shown = size(px(r.w * scale), px(r.h * scale));
                        let snap = |v: Pixels| px((v.as_f32() * dpr).round() / dpr);
                        let origin = b.origin
                            + point(snap((b.size.width - shown.width) / 2.), snap((b.size.height - shown.height) / 2.));
                        placed.set((origin, scale, r));
                        let (dw, dh) = ((r.w * scale * dpr).round().max(1.), (r.h * scale * dpr).round().max(1.));
                        let key: CacheKey = (
                            office.read(cx).tick,
                            [r.x as i32, r.y as i32, r.w as i32, r.h as i32, dw as i32, dh as i32],
                            p.id,
                            selected.clone(),
                        );
                        let fresh = cache.borrow().as_ref().filter(|c| c.0 == key).map(|c| c.1.clone());
                        let image = fresh.unwrap_or_else(|| {
                            let image =
                                office.update(cx, |o, _| Arc::new(enlarge(o.compose(p, selected.as_ref()), r, dw as u32, dh as u32)));
                            if let Some((_, old)) = cache.borrow_mut().replace((key, image.clone())) {
                                let _ = window.drop_image(old);
                            }
                            image
                        });
                        let dest = Bounds::new(origin, size(px(dw / dpr), px(dh / dpr)));
                        let _ = window.paint_image(b, dest, Corners::default(), image, 0, false);
                        // o rótulo lê o escritório, mas pintar texto precisa do contexto inteiro
                        let area = dest.intersect(&b);
                        office.update(cx, |o, cx| {
                            labels(o, r, origin, scale, area, selected.as_ref(), p, window, cx);
                        });
                    },
                )
                .size_full(),
            )
            .on_click(cx.listener(|s, e: &ClickEvent, _, cx| {
                let (origin, scale, r) = s.placed.get();
                let d = e.position() - origin;
                let (x, y) = (d.x.as_f32() / scale + r.x, d.y.as_f32() / scale + r.y);
                s.studio.update(cx, |st, cx| {
                    let hit = st.office.update(cx, |o, _| o.hit(x, y));
                    st.pick_guest(hit, cx);
                });
            }))
    }
}

/// Conteúdo da janela própria.
pub struct OfficeWindow {
    studio: Entity<Studio>,
    scene: Entity<Scene>,
    focus: FocusHandle,
    _sub: Subscription,
}

impl OfficeWindow {
    pub fn new(studio: Entity<Studio>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        OfficeWindow {
            scene: {
                let office = studio.read(cx).office.clone();
                cx.new(|cx| Scene::new(studio.clone(), office, false, cx))
            },
            _sub: cx.observe(&studio, |_, _, cx| cx.notify()),
            studio,
            focus,
        }
    }
}

impl Render for OfficeWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let studio = self.studio.read(cx);
        let selected = studio.selected_key();
        let office = studio.office.read(cx);
        let count = |f: fn(&Guest) -> bool| office.guests.iter().filter(|g| f(g)).count();
        let waiting = count(|g| g.activity == Activity::Waiting);
        let busy = count(|g| !matches!(g.activity, Activity::Idle | Activity::Done | Activity::Waiting));
        let summary = if office.guests.is_empty() {
            "O escritório está vazio. Peça algo a um agente e ele entra pela porta.".to_string()
        } else {
            format!("{} no escritório · {busy} trabalhando · {waiting} à sua espera", plural(office.guests.len(), "agente"))
        };
        let chips: Vec<_> = office
            .guests
            .iter()
            .map(|g| {
                let key = g.key.clone();
                let on = selected.as_ref() == Some(&key);
                let wait = g.activity == Activity::Waiting;
                div()
                    .id(SharedString::from(format!("chip-{}-{}", key.0, key.1)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(36.))
                    .px_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(hex(if on || wait { p.accent } else { p.border }))
                    .bg(hex(if on { p.raised } else { p.bg }))
                    .cursor_pointer()
                    .hover(|s| s.bg(hex(p.raised)))
                    .child(div().size(px(10.)).rounded_full().bg(hex(g.color())))
                    .child(
                        div()
                            .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(g.name))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(hex(if wait { p.accent } else { p.muted }))
                                    .child(format!("{} · {}", g.project, g.activity.label())),
                            ),
                    )
                    .on_click(cx.listener(move |w, _, _, cx| {
                        let key = key.clone();
                        w.studio.update(cx, |s, cx| s.pick_guest(Some(key), cx));
                    }))
            })
            .collect();
        let card = selected.as_ref().and_then(|k| office.guest(k)).map(|g| {
            let key = g.key.clone();
            let role = if g.is_main() { g.role.clone() } else { format!("Subagente {}", g.role) };
            div()
                .id("card")
                .occlude()
                .absolute()
                .top(px(14.))
                .left(px(14.))
                .w(px(280.))
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .rounded(px(10.))
                .border_1()
                .border_color(hex(p.border))
                .bg(hex(p.panel).opacity(0.96))
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(12.)).rounded_full().bg(hex(g.color())))
                        .child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::BOLD).child(g.name))
                        .child(icon_button("close-card", icon::CLOSE, "Fechar", cx).on_click(cx.listener(|w, _, _, cx| {
                            w.studio.update(cx, |s, cx| s.pick_guest(None, cx));
                        }))),
                )
                .child(div().text_size(px(12.)).text_color(hex(p.muted)).child(format!("{role} · {}", g.project)))
                .child(div().text_size(px(13.)).child(g.activity.label()))
                .when(!g.detail.is_empty(), |s| {
                    s.child(
                        div()
                            .font_family(crate::theme::mono(cx))
                            .text_size(px(11.))
                            .text_color(hex(p.muted))
                            .line_clamp(4)
                            .child(g.detail.clone()),
                    )
                })
                .child(Button::new("talk").primary().small().label("Abrir a conversa").on_click(cx.listener(move |w, _, _, cx| {
                    let key = key.clone();
                    w.studio.update(cx, |s, cx| {
                        s.open_session(key.0, cx);
                        if key.1 != MAIN {
                            s.pick_guest(Some(key), cx);
                        }
                        cx.emit(StudioEvent::ShowConversation);
                    });
                })))
        });
        div()
            .id("office")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(hex(p.panel))
            .text_color(hex(p.fg))
            .on_key_down(cx.listener(|w, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    if w.studio.read(cx).selected_key().is_some() {
                        w.studio.update(cx, |s, cx| s.pick_guest(None, cx));
                    } else {
                        window.remove_window();
                    }
                }
            }))
            .child(div().relative().flex_1().min_h_0().child(self.scene.clone()).children(card))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .h(px(56.))
                    .px_3()
                    .border_t_1()
                    .border_color(hex(p.border))
                    .child(glyph(icon::ROBOT, hex(p.accent), cx).text_size(px(18.)))
                    .child(div().flex_none().text_size(px(12.)).text_color(hex(p.muted)).child(summary))
                    .child(div().id("chips").flex().flex_1().min_w_0().gap_2().overflow_x_scroll().children(chips)),
            )
    }
}

impl Guest {
    /// Descrição curta de onde está, para o painel lateral.
    pub fn whereabouts(&self) -> &'static str {
        match self.place {
            Place::Shelf => "na estante",
            Place::Front => "de pé",
            Place::Globe => "no globo",
            Place::Sofa(_) => "no sofá",
            Place::Coffee => "no café",
            Place::Dance(_) => "na pista",
            Place::Door => "na porta",
            _ => "na mesa",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FPS, Worker, tests};
    use super::*;
    use core::prelude::v1::test;

    /// Custo de um quadro da janela cheia: `cargo test --release frame_cost -- --ignored --nocapture`
    #[test]
    #[ignore = "medição"]
    fn frame_cost() {
        let list: Vec<_> = (0..8).map(|i| tests::actor(&format!("a{i}"), Activity::Writing, 5)).collect();
        let crew: Vec<Worker> = tests::crew(&list);
        let mut o = Office::default();
        o.step(&crew, 22.);
        o.compose(tupin_core::theme::get("tupi-noite"), None);
        let n = 200;
        let start = std::time::Instant::now();
        for _ in 0..n {
            o.step(&crew, 22.);
            let r = Region { x: 0., y: 0., w: W as f32, h: H as f32 };
            std::hint::black_box(enlarge(o.compose(tupin_core::theme::get("tupi-noite"), None), r, 1260, 708));
        }
        let ms = start.elapsed().as_secs_f64() * 1000. / n as f64;
        println!("{ms:.2} ms por quadro, {:.1}% de um núcleo a {FPS} fps", ms * FPS as f64 / 10.);
    }
}
