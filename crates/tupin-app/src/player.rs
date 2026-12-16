//! Aba de música: o que toca no Spotify, com capa, vinil e controles.

use crate::theme::{config, hex, mono, palette};
use crate::ui::{glyph, icon};
use futures::StreamExt;
use futures::channel::mpsc::unbounded;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tupin_core::music::{self, Cmd, Music, Repeat, State};

const DISC: u32 = 300;
const TURN: usize = 48;
const FRAME: Duration = Duration::from_millis(45);

/// Capa já processada: imagem, fundo desfocado, vinil girando e cor dominante.
#[derive(Clone)]
struct Art {
    cover: Arc<RenderImage>,
    blur: Arc<RenderImage>,
    disc: Arc<RenderImage>,
    color: u32,
}

pub struct Player {
    music: Music,
    pub state: Option<State>,
    art: Option<(String, Art)>,
    /// Imagens trocadas, a liberar no próximo desenho.
    stale: Vec<Arc<RenderImage>>,
    /// A aba está na tela.
    pub visible: bool,
    angle: f32,
    /// 0 com o vinil guardado, 1 para fora da capa.
    out: f32,
    tick: u64,
    bar: Rc<Cell<Bounds<Pixels>>>,
    volume: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
}

/// O play mudou: o escritório dança junto.
pub struct PlayingChanged(pub bool);
impl EventEmitter<PlayingChanged> for Player {}

fn bgra(img: image::RgbaImage) -> image::Frame {
    let mut img = img;
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
    }
    image::Frame::new(img)
}

/// A cor mais viva e frequente da capa.
fn dominant(img: &image::RgbaImage) -> u32 {
    let mut bins = std::collections::HashMap::<u32, (f32, [f32; 3])>::new();
    for p in img.pixels() {
        let [r, g, b, _] = p.0;
        let (hi, lo) = (r.max(g).max(b) as f32, r.min(g).min(b) as f32);
        let weight = 0.05 + (hi - lo) / 255. * (hi / 255.);
        let e = bins.entry((r as u32 >> 5) << 10 | (g as u32 >> 5) << 5 | b as u32 >> 5).or_default();
        e.0 += weight;
        for (s, v) in e.1.iter_mut().zip([r, g, b]) {
            *s += v as f32 * weight;
        }
    }
    let Some((w, sum)) = bins.into_values().max_by(|a, b| a.0.total_cmp(&b.0)) else { return 0x8888aa };
    let [r, g, b] = sum.map(|s| s / w);
    // garante contraste como cor de destaque
    let k = (170. / r.max(g).max(b).max(1.)).max(1.);
    let c = |v: f32| (v * k).min(255.) as u32;
    c(r) << 16 | c(g) << 8 | c(b)
}

fn make_art(bytes: &[u8]) -> anyhow::Result<Art> {
    use image::imageops::{FilterType, blur, resize};
    let img = image::load_from_memory(bytes)?.to_rgba8();
    let cover = resize(&img, 560, 560, FilterType::CatmullRom);
    let color = dominant(&resize(&img, 64, 64, FilterType::Triangle));
    let soft = blur(&resize(&img, 48, 48, FilterType::Triangle), 5.);
    let label = resize(&img, 124, 124, FilterType::Triangle);
    let r = DISC as f32 / 2.;
    let frames: Vec<image::Frame> = (0..TURN)
        .map(|f| {
            let (sin, cos) = (f as f32 / TURN as f32 * std::f32::consts::TAU).sin_cos();
            bgra(image::RgbaImage::from_fn(DISC, DISC, |x, y| {
                let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
                let d = dx.hypot(dy);
                let alpha = ((r - d).clamp(0., 1.) * 255.) as u8;
                let [cr, cg, cb] = if d < 5. {
                    [18, 16, 22]
                } else if d < 62. {
                    let (u, v) = (dx * cos + dy * sin + 62., -dx * sin + dy * cos + 62.);
                    let p = label.get_pixel(u.clamp(0., 123.) as u32, v.clamp(0., 123.) as u32).0;
                    [p[0], p[1], p[2]]
                } else {
                    // sulcos fixos e um reflexo que acompanha a luz, não o giro
                    let groove = if (d * 0.9) as i32 % 3 == 0 { 8. } else { 0. };
                    let a = dy.atan2(dx);
                    let shine = ((a * 2. + 0.9).cos().max(0.)).powi(6) * 46.;
                    let mark = if ((a - f as f32 / TURN as f32 * std::f32::consts::TAU).cos() > 0.995) && d > 70. { 9. } else { 0. };
                    let v = (20. + groove + shine + mark) as u8;
                    [v, v, v.saturating_add(4)]
                };
                image::Rgba([cr, cg, cb, alpha])
            }))
        })
        .collect();
    let one = |i| Arc::new(RenderImage::new(vec![bgra(i)]));
    Ok(Art { cover: one(cover), blur: one(soft), disc: Arc::new(RenderImage::new(frames)), color })
}

fn clock(d: Duration) -> String {
    format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60)
}

/// Onda decorativa, sempre igual para a mesma faixa. Não é análise do áudio.
fn wave(id: &str, n: usize) -> Vec<f32> {
    let s = id.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let (a, b) = ((s % 97) as f32, (s / 97 % 89) as f32);
    (0..n)
        .map(|i| {
            let x = i as f32;
            let v = (x * 0.31 + a).sin() * 0.3 + (x * 0.83 + b).sin() * 0.25 + (x * 2.1 + a * b).sin() * 0.2;
            let edge = (x.min((n - i) as f32) / 8.).min(1.);
            (0.5 + v * 0.7).clamp(0.14, 1.) * (0.4 + 0.6 * edge)
        })
        .collect()
}

impl Player {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = unbounded::<Option<State>>();
        // testes não falam com o Spotify de quem os roda
        let music = if cfg!(test) { None } else { Some(Music::start(move |s| drop(tx.unbounded_send(s)))) };
        cx.spawn(async move |this, cx| {
            while let Some(s) = rx.next().await {
                if this.update(cx, |p, cx| p.set_state(s, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                if this.update(cx, |p, cx| p.animate(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Player {
            music: music.unwrap_or_else(Music::start_detached),
            state: None,
            art: None,
            stale: vec![],
            visible: false,
            angle: 0.,
            out: 0.,
            tick: 0,
            bar: Rc::default(),
            volume: Rc::default(),
            dragging: false,
        }
    }

    pub fn playing(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.playing)
    }

    pub fn set_state(&mut self, s: Option<State>, cx: &mut Context<Self>) {
        let before = self.playing();
        let url = s.as_ref().map(|s| s.track.art.clone()).filter(|u| music::is_art(u));
        self.state = s;
        if before != self.playing() {
            cx.emit(PlayingChanged(self.playing()));
        }
        self.load_art(url, cx);
        cx.notify();
    }

    /// Só processa a capa com a aba aberta: são alguns megabytes por faixa.
    fn load_art(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        let Some(url) = url.filter(|_| self.visible) else { return };
        if self.art.as_ref().is_some_and(|a| a.0 == url) {
            return;
        }
        let wanted = url.clone();
        let work = cx.background_spawn(async move { make_art(&music::fetch_art(&url)?) });
        cx.spawn(async move |this, cx| {
            let art = work.await;
            let _ = this.update(cx, |p, cx| {
                let still = p.state.as_ref().is_some_and(|s| s.track.art == wanted);
                match art {
                    Ok(a) if still => p.set_art(wanted, a),
                    Ok(_) => {}
                    Err(e) => eprintln!("tupin: capa: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_art(&mut self, url: String, a: Art) {
        if let Some((_, old)) = self.art.replace((url, a)) {
            self.stale.extend([old.cover, old.blur, old.disc]);
        }
        self.out = 0.;
    }

    pub fn show(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            let url = self.state.as_ref().map(|s| s.track.art.clone()).filter(|u| music::is_art(u));
            self.load_art(url, cx);
        }
        cx.notify();
    }

    pub fn send(&self, c: Cmd) {
        self.music.send(c);
    }

    /// Avança ou volta alguns segundos.
    pub fn nudge(&self, secs: i64) {
        if let Some(s) = &self.state {
            let to = (s.now().as_secs() as i64 + secs).max(0) as u64;
            self.send(Cmd::Seek(Duration::from_secs(to)));
        }
    }

    fn animate(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.state.is_none() {
            return;
        }
        let goal = if self.playing() { 1. } else { 0. };
        let moving = (self.out - goal).abs() > 0.004;
        if !config(cx).ui.animations {
            self.out = goal;
            self.tick += 1;
            // sem animação, só o relógio anda
            if self.playing() && self.tick.is_multiple_of(20) || moving {
                cx.notify();
            }
            return;
        }
        if self.playing() || moving {
            self.tick += 1;
            self.out += (goal - self.out) * 0.14;
            self.angle += self.out;
            cx.notify();
        }
    }

    fn slide(&mut self, x: Pixels, volume: bool) {
        let b = if volume { self.volume.get() } else { self.bar.get() };
        let k = ((x - b.left()) / b.size.width.max(px(1.))).clamp(0., 1.);
        let Some(s) = &mut self.state else { return };
        if volume {
            s.volume = k;
            self.music.send(Cmd::Volume(k));
        } else {
            let to = s.track.length.mul_f32(k);
            s.position = to;
            s.at = std::time::Instant::now();
            self.music.send(Cmd::Seek(to));
        }
    }

    fn control(&self, id: &'static str, g: &'static str, on: bool, color: u32, cmd: impl Fn(&State) -> Cmd + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .size(px(40.))
            .rounded_full()
            .cursor_pointer()
            .font_family(mono(cx))
            .text_size(px(18.))
            .text_color(if on { hex(color) } else { hex(0xffffff).opacity(0.75) })
            .hover(move |s| {
                // o play é um botão cheio; os outros só acendem
                if id == "play" { s.bg(hex(color)) } else { s.bg(hex(0xffffff).opacity(0.12)).text_color(hex(0xffffff)) }
            })
            .child(g)
            .on_click(cx.listener(move |p, _, _, _| {
                if let Some(s) = &p.state {
                    p.send(cmd(s));
                }
            }))
    }

    /// Versão compacta da barra de status.
    pub fn mini(&self, cx: &mut Context<Self>) -> Option<Div> {
        let s = self.state.as_ref()?;
        let p = palette(cx);
        let small = |id: &'static str, g: &'static str, c: Cmd| {
            div()
                .id(id)
                .font_family(mono(cx))
                .cursor_pointer()
                .px_1()
                .hover(|s| s.text_color(hex(p.fg)))
                .child(g)
                .on_click(cx.listener(move |p, _, _, _| p.send(c.clone())))
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(small("mini-prev", icon::PREVIOUS, Cmd::Previous))
                .child(small("mini-play", if s.playing { icon::PAUSE } else { icon::PLAY }, Cmd::PlayPause))
                .child(small("mini-next", icon::NEXT, Cmd::Next)),
        )
    }
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for old in self.stale.drain(..) {
            let _ = window.drop_image(old);
        }
        let p = palette(cx);
        let Some(s) = self.state.clone() else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .bg(hex(p.bg))
                .child(glyph(icon::MUSIC, hex(p.accent), cx).text_size(px(48.)))
                .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("Nada tocando"))
                .child(div().text_size(px(13.)).text_color(hex(p.muted)).child(if cfg!(target_os = "linux") {
                    "Abra o Spotify neste computador e a música aparece aqui."
                } else {
                    "A integração com o Spotify funciona só no Linux por enquanto."
                }))
                .into_any_element();
        };
        let art = self.art.as_ref().filter(|a| a.0 == s.track.art).map(|a| a.1.clone());
        let color = art.as_ref().map_or(p.accent, |a| a.color);
        let white = hex(0xffffff);
        let (out, angle) = (self.out, self.angle);
        let wide = window.viewport_size().width > px(1250.);
        let side = if wide { 280. } else { 220. };

        let sleeve = {
            let art = art.clone();
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    let Some(a) = &art else { return };
                    let sq = Bounds::new(b.origin, size(px(side), px(side)));
                    let d = side * 0.96;
                    let disc = Bounds::new(b.origin + point(px(side * 0.04 + out * side * 0.48), px(side * 0.02)), size(px(d), px(d)));
                    let glow = BoxShadow::new(px(0.), px(18.), hex(a.color).opacity(0.25 + 0.25 * out)).blur_radius(px(50.));
                    window.paint_drop_shadows(sq, Corners::all(px(12.)), &[glow]);
                    let frame = (angle as usize) % TURN;
                    let _ = window.paint_image(disc, disc, Corners::default(), a.disc.clone(), frame, false);
                    let _ = window.paint_image(sq, sq, Corners::all(px(10.)), a.cover.clone(), 0, false);
                },
            )
            .w(px(side * 1.52))
            .h(px(side))
        };

        let played = if s.track.length.is_zero() { 0. } else { s.now().as_secs_f32() / s.track.length.as_secs_f32() };
        let (tick, playing) = (self.tick as f32, s.playing);
        let heights = wave(&s.track.id, 84);
        let bar = self.bar.clone();
        let seek = div()
            .id("seek")
            .w_full()
            .h(px(54.))
            .cursor_pointer()
            .child(
                canvas(
                    move |b, _, _| bar.set(b),
                    move |b, _, window, _| {
                        let n = heights.len() as f32;
                        let step = b.size.width.as_f32() / n;
                        for (i, h) in heights.iter().enumerate() {
                            let x = (i as f32 + 0.5) / n;
                            // perto da agulha as barras pulsam
                            let near = (1. - (x - played).abs() * 14.).max(0.);
                            let pulse = if playing { ((tick * 0.35 + i as f32 * 1.7).sin() * 0.5 + 0.5) * near * 0.5 } else { 0. };
                            let h = (h * 0.72 + pulse).min(1.) * b.size.height.as_f32();
                            let y = b.top() + (b.size.height - px(h)) / 2.;
                            let r = Bounds::new(point(b.left() + px(i as f32 * step), y), size(px(step * 0.58), px(h)));
                            let c = if x <= played { hex(color) } else { white.opacity(0.22) };
                            window.paint_quad(fill(r, c).corner_radii(px(step * 0.29)));
                        }
                    },
                )
                .size_full(),
            )
            .on_click(cx.listener(|p, e: &ClickEvent, _, cx| {
                p.slide(e.position().x, false);
                cx.notify();
            }));

        let vol = s.volume;
        let track = self.volume.clone();
        let volume = div()
            .id("volume")
            .w(px(110.))
            .h(px(24.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                canvas(
                    move |b, _, _| track.set(b),
                    move |b, _, window, _| {
                        let mid = b.top() + b.size.height / 2.;
                        let line = |w: Pixels| Bounds::new(point(b.left(), mid - px(2.)), size(w, px(4.)));
                        window.paint_quad(fill(line(b.size.width), white.opacity(0.22)).corner_radii(px(2.)));
                        window.paint_quad(fill(line(b.size.width * vol), white).corner_radii(px(2.)));
                        let knob = Bounds::new(point(b.left() + b.size.width * vol - px(5.), mid - px(5.)), size(px(10.), px(10.)));
                        window.paint_quad(fill(knob, white).corner_radii(px(5.)));
                    },
                )
                .size_full(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(|p, e: &MouseDownEvent, _, cx| {
                p.dragging = true;
                p.slide(e.position.x, true);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|p, e: &MouseMoveEvent, _, cx| {
                p.dragging &= e.pressed_button == Some(MouseButton::Left);
                if p.dragging {
                    p.slide(e.position.x, true);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|p, _, _, _| p.dragging = false));

        let repeat = if s.repeat == Repeat::Track { icon::REPEAT_ONE } else { icon::REPEAT };
        let controls = div()
            .flex()
            .items_center()
            .gap_3()
            .child(self.control("shuffle", icon::SHUFFLE, s.shuffle, color, |s| Cmd::Shuffle(!s.shuffle), cx))
            .child(self.control("prev", icon::PREVIOUS, false, color, |_| Cmd::Previous, cx).text_size(px(22.)))
            .child(
                self.control("play", if s.playing { icon::PAUSE } else { icon::PLAY }, false, color, |_| Cmd::PlayPause, cx)
                    .size(px(60.))
                    .text_size(px(26.))
                    .bg(white)
                    .text_color(hex(0x14121a))
                    .shadow_lg(),
            )
            .child(self.control("next", icon::NEXT, false, color, |_| Cmd::Next, cx).text_size(px(22.)))
            .child(self.control("repeat", repeat, s.repeat != Repeat::Off, color, |s| Cmd::Repeat(s.repeat.next()), cx));

        let backdrop = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                if let Some(a) = &art {
                    // a capa desfocada respira devagar atrás de tudo
                    let k = 1.25 + 0.06 * (tick * 0.012).sin();
                    let w = b.size.width.max(b.size.height) * k;
                    let c = b.center();
                    let area = Bounds::new(c - point(w / 2., w / 2.), size(w, w));
                    let _ = window.paint_image(b, area, Corners::default(), a.blur.clone(), 0, false);
                }
                let shade = linear_gradient(
                    180.,
                    linear_color_stop(hex(0x0d0b12).opacity(0.45), 0.),
                    linear_color_stop(hex(0x0d0b12).opacity(0.86), 1.),
                );
                window.paint_quad(fill(b, shade));
            },
        )
        .absolute()
        .inset_0()
        .size_full();

        div()
            .id("player")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(hex(0x1a1622))
            .text_color(white)
            .child(backdrop)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_5()
                    .px_8()
                    .child(sleeve)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .max_w(px(620.))
                            .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).text_center().line_clamp(2).child(s.track.title.clone()))
                            .child(div().text_size(px(16.)).text_color(hex(color)).child(s.track.artist.clone()))
                            .child(div().text_size(px(13.)).text_color(white.opacity(0.6)).child(s.track.album.clone())),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(620.))
                            .child(seek)
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .font_family(mono(cx))
                                    .text_size(px(11.))
                                    .text_color(white.opacity(0.65))
                                    .child(clock(s.now()))
                                    .child(clock(s.track.length)),
                            ),
                    )
                    .child(controls)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_color(white.opacity(0.75))
                            .child(glyph(icon::VOLUME, white.opacity(0.75), cx))
                            .child(volume),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
impl Player {
    /// Estado de exemplo para testes e imagens, com uma capa gerada aqui.
    pub fn demo(&mut self, cx: &mut Context<Self>) {
        let img = image::RgbImage::from_fn(300, 300, |x, y| {
            let d = ((x as f32 - 150.).hypot(y as f32 - 170.) / 60.) as u32;
            image::Rgb([[238, 108, 77], [244, 162, 97], [61, 90, 128], [41, 50, 65]][d.min(3) as usize])
        });
        let mut png = std::io::Cursor::new(vec![]);
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        self.visible = true;
        self.state = Some(State {
            track: music::Track {
                id: "demo".into(),
                title: "Canção de Exemplo".into(),
                artist: "Banda Fictícia".into(),
                album: "Disco de Teste".into(),
                art: "demo".into(),
                length: Duration::from_secs(240),
            },
            playing: true,
            volume: 0.6,
            shuffle: true,
            repeat: Repeat::All,
            position: Duration::from_secs(95),
            at: std::time::Instant::now(),
        });
        self.set_art("demo".into(), make_art(png.get_ref()).unwrap());
        self.out = 1.;
        self.tick = 40;
        cx.emit(PlayingChanged(true));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn wave_is_stable_and_visible() {
        assert_eq!(wave("a", 84), wave("a", 84));
        assert_ne!(wave("a", 84), wave("b", 84));
        assert!(wave("a", 84).iter().all(|h| (0.05..=1.).contains(h)));
    }

    #[test]
    fn formats_time() {
        assert_eq!(clock(Duration::from_secs(366)), "6:06");
    }
}
