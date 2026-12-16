//! Pequenos elementos compartilhados.

use crate::theme::{hex, mono, palette};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use std::path::Path;

/// Ícones da Nerd Font embutida.
pub mod icon {
    pub const FILES: &str = "\u{eaf0}";
    pub const SEARCH: &str = "\u{ea6d}";
    pub const GIT: &str = "\u{ea68}";
    pub const BRANCH: &str = "\u{e0a0}";
    pub const TASKS: &str = "\u{eb2c}";
    pub const GEAR: &str = "\u{eb51}";
    pub const ROBOT: &str = "\u{f06a9}";
    pub const TERMINAL: &str = "\u{ea85}";
    pub const RIGHT: &str = "\u{eab6}";
    pub const DOWN: &str = "\u{eab4}";
    pub const CLOSE: &str = "\u{ea76}";
    pub const ADD: &str = "\u{ea60}";
    pub const MINUS: &str = "\u{eacc}";
    pub const CHECK: &str = "\u{eab2}";
    pub const ERROR: &str = "\u{ea87}";
    pub const WARNING: &str = "\u{ea6c}";
    pub const DOT: &str = "\u{ea71}";
    pub const STOP: &str = "\u{ead7}";
    pub const SEND: &str = "\u{ec0f}";
    pub const FOLDER: &str = "\u{f07b}";
    pub const FOLDER_OPEN: &str = "\u{f07c}";
    pub const PALETTE: &str = "\u{f03d8}";
    pub const COMMAND: &str = "\u{eb44}";
    pub const MUSIC: &str = "\u{f001}";
    pub const PLAY: &str = "\u{f04b}";
    pub const PAUSE: &str = "\u{f04c}";
    pub const NEXT: &str = "\u{f051}";
    pub const PREVIOUS: &str = "\u{f048}";
    pub const SHUFFLE: &str = "\u{f074}";
    pub const REPEAT: &str = "\u{f0456}";
    pub const REPEAT_ONE: &str = "\u{f0458}";
    pub const VOLUME: &str = "\u{f028}";
    pub const OFFICE: &str = "\u{f0c0}";
    pub const UP: &str = "\u{eaa1}";
    pub const ARROW_DOWN: &str = "\u{ea9a}";
    pub const OPEN: &str = "\u{ea94}";
    pub const UNFOLD: &str = "\u{eb73}";
    pub const BOLT: &str = "\u{f0e7}";
    pub const CODE: &str = "\u{f121}";
    pub const SIDEBAR: &str = "\u{ebf3}";
    pub const BOTTOM: &str = "\u{ebf2}";
    pub const RIGHTBAR: &str = "\u{ebf4}";
    pub const CLOUD: &str = "\u{f0c2}";
}

pub fn glyph(s: &'static str, color: Hsla, cx: &App) -> Div {
    div().font_family(mono(cx)).text_color(color).flex_none().child(s)
}

/// Botão só de ícone, com dica.
pub fn icon_button(id: impl Into<ElementId>, icon: &'static str, tip: &'static str, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(26.))
        .rounded(px(5.))
        .cursor_pointer()
        .font_family(mono(cx))
        .text_size(px(15.))
        .text_color(hex(p.muted))
        .hover(|s| s.bg(hex(p.raised)).text_color(hex(p.fg)))
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
        .child(icon)
}

/// Entrada suave: surge subindo alguns pixels. Respeita `ui.animations`.
pub fn appear(el: Div, id: impl Into<ElementId>, from: f32, cx: &App) -> AnyElement {
    if !crate::theme::config(cx).ui.animations {
        return el.into_any_element();
    }
    el.with_animation(id, Animation::new(std::time::Duration::from_millis(170)).with_easing(ease_out_quint()), move |el, k| {
        el.opacity(k).mt(px(from * (1. - k)))
    })
    .into_any_element()
}

/// Como `appear`, com atraso: itens de uma lista entram um depois do outro.
pub fn appear_late(el: Div, id: impl Into<ElementId>, delay: u64, cx: &App) -> AnyElement {
    if !crate::theme::config(cx).ui.animations {
        return el.into_any_element();
    }
    let total = (delay + 260) as f32;
    el.with_animation(id, Animation::new(std::time::Duration::from_millis(delay + 260)), move |el, k| {
        let k = ((k * total - delay as f32) / 260.).clamp(0., 1.);
        let k = 1. - (1. - k).powi(3);
        el.opacity(k).mt(px(10. * (1. - k)))
    })
    .into_any_element()
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let part = |s: u32| {
        let (x, y) = ((a >> s & 255) as f32, (b >> s & 255) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    part(16) | part(8) | part(0)
}

/// Fundo da janela, atrás das ilhas.
pub fn frame(p: &tupin_core::theme::Palette) -> u32 {
    if p.dark { mix(p.panel, 0x000000, 0.38) } else { mix(p.panel, p.border, 0.7) }
}

/// Painel arredondado que flutua sobre o fundo da janela. `lit` acende a borda de quem tem o foco.
pub fn island(bg: u32, lit: bool, child: impl IntoElement, cx: &App) -> Div {
    const R: f32 = 10.;
    let p = palette(cx);
    let (back, line) = (hex(frame(p)), if lit { hex(mix(p.border, p.accent, 0.55)) } else { hex(p.border) });
    div().relative().size_full().overflow_hidden().rounded(px(R)).bg(hex(bg)).child(child).child(
        // o recorte do gpui é reto: os cantos são cobertos com a cor do fundo
        canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let r = px(R);
                let corners = [(b.origin, 1., 1.), (b.top_right(), -1., 1.), (b.bottom_right(), -1., -1.), (b.bottom_left(), 1., -1.)];
                for (c, x, y) in corners {
                    let mut path = PathBuilder::fill();
                    path.move_to(c);
                    path.line_to(c + point(r * x, px(0.)));
                    path.curve_to(c + point(r * x * 0.293, r * y * 0.293), c + point(r * x * 0.586, px(0.)));
                    path.curve_to(c + point(px(0.), r * y), c + point(px(0.), r * y * 0.586));
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, back);
                    }
                }
                window.paint_quad(outline(b, line, BorderStyle::Solid).corner_radii(r));
            },
        )
        .absolute()
        .inset_0(),
    )
}

/// Emenda inclinada entre dois blocos da barra de status, como na lualine.
pub fn slant(left: Hsla, right: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            window.paint_quad(fill(b, right));
            let mut path = PathBuilder::fill();
            path.add_polygon(&[b.origin, b.top_right(), b.bottom_left()], true);
            if let Ok(path) = path.build() {
                window.paint_path(path, left);
            }
        },
    )
    .flex_none()
    .w(px(11.))
    .h_full()
}

/// Divisória entre ilhas: invisível, com um traço só quando o mouse passa.
pub fn gap() -> gpui_base::ResizeHandleRenderer {
    std::rc::Rc::new(|handle, _, cx| {
        let idle = handle.state() == gpui_base::ResizeHandleState::Idle;
        let wide = handle.axis() == Axis::Vertical;
        let c = hex(palette(cx).accent);
        let bar = div()
            .flex_none()
            .rounded_full()
            .when(wide, |s| s.h(px(3.)).w(px(46.)).mt(px(-1.)))
            .when(!wide, |s| s.w(px(3.)).h(px(46.)).ml(px(-1.)))
            .when(!idle, |s| s.bg(c));
        let line = div().flex_none().flex().justify_center().child(bar);
        Some(if wide { line.h(px(1.)).w_full() } else { line.w(px(1.)).h_full().items_center() }.into_any_element())
    })
}

/// Etiqueta pequena e tingida.
pub fn badge(text: impl Into<SharedString>, c: Hsla) -> Div {
    div().flex_none().px_1p5().rounded(px(4.)).bg(c.opacity(0.16)).text_color(c).text_size(px(11.)).child(text.into())
}

/// Título de painel, em caixa normal e discreto.
pub fn heading(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hex(palette(cx).muted))
        .child(text.into())
}

pub fn keycap(text: impl Into<SharedString>, cx: &App) -> Div {
    let p = palette(cx);
    div()
        .flex_none()
        .px_1p5()
        .rounded(px(4.))
        .bg(hex(p.raised))
        .text_size(px(11.))
        .font_family(mono(cx))
        .text_color(hex(p.muted))
        .child(text.into())
}

pub fn row(id: impl Into<ElementId>, active: bool, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    div()
        .id(id.into())
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .h(px(26.))
        .px_2()
        .rounded(px(6.))
        .cursor_pointer()
        .text_size(px(13.))
        .when(active, |s| s.bg(hex(p.accent).opacity(0.14)))
        .when(!active, |s| s.hover(|s| s.bg(hex(p.raised))))
}

/// Ícone e cor por tipo de arquivo, no estilo nvim-web-devicons.
pub fn file_icon(path: &Path, cx: &App) -> (&'static str, Hsla) {
    let p = palette(cx);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    if name.starts_with(".git") {
        return ("\u{e702}", hex(p.orange));
    }
    if name.contains("lock") {
        return ("\u{f023}", hex(p.muted));
    }
    let (icon, c) = match ext {
        "js" | "mjs" | "cjs" => ("\u{e74e}", p.yellow),
        "ts" | "mts" | "cts" => ("\u{e628}", p.blue),
        "jsx" | "tsx" => ("\u{e7ba}", p.cyan),
        "vue" | "svelte" | "astro" => ("\u{f121}", p.green),
        "php" => ("\u{e73d}", p.magenta),
        "html" | "htm" => ("\u{e736}", p.orange),
        "liquid" => ("\u{f043}", p.green),
        "css" => ("\u{e749}", p.blue),
        "scss" | "sass" | "less" => ("\u{e603}", p.magenta),
        "json" | "jsonc" => ("\u{e60b}", p.yellow),
        "md" | "mdx" => ("\u{e73e}", p.blue),
        "rs" => ("\u{e7a8}", p.orange),
        "py" => ("\u{e73c}", p.yellow),
        "cls" | "trigger" | "apex" | "soql" | "cmp" | "page" => ("\u{f0c2}", p.blue),
        "java" => ("\u{e738}", p.red),
        "go" => ("\u{e627}", p.cyan),
        "sql" => ("\u{e706}", p.cyan),
        "xml" | "svg" => ("\u{f121}", p.orange),
        "sh" | "bash" | "zsh" => ("\u{e795}", p.green),
        "toml" | "yml" | "yaml" | "ini" | "conf" => ("\u{e615}", p.muted),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "avif" => ("\u{f1c5}", p.magenta),
        "diff" | "patch" => ("\u{ea68}", p.orange),
        _ if name.starts_with(".env") => ("\u{e615}", p.yellow),
        _ => ("\u{f15b}", p.muted),
    };
    (icon, hex(c))
}
