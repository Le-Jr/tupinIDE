//! Liga configuração e paletas ao tema do gpui-component.

use gpui::{App, BorrowAppContext, Font, FontFeatures, Global, Hsla, SharedString, px, rgb};
use gpui_component::highlighter::HighlightTheme;
use gpui_component::{Theme, ThemeMode};
use serde_json::{Value, json};
use std::sync::Arc;
use tupin_core::config::Config;
use tupin_core::theme::{Palette, get};

pub struct Settings(pub Config);
impl Global for Settings {}

pub fn config(cx: &App) -> &Config {
    &cx.global::<Settings>().0
}

pub fn palette(cx: &App) -> &'static Palette {
    get(&config(cx).ui.theme)
}

pub fn hex(c: u32) -> Hsla {
    rgb(c).into()
}

pub fn mono(cx: &App) -> SharedString {
    config(cx).editor.font_family.clone().into()
}

pub fn features(ligatures: bool) -> FontFeatures {
    if ligatures { FontFeatures::default() } else { FontFeatures::disable_ligatures() }
}

pub fn mono_font(cx: &App) -> Font {
    Font { features: features(false), ..gpui::font(mono(cx)) }
}

/// Altera a configuração, grava e aplica.
pub fn change(cx: &mut App, f: impl FnOnce(&mut Config)) -> anyhow::Result<()> {
    cx.update_global::<Settings, _>(|s, _| f(&mut s.0));
    apply(cx);
    config(cx).save()
}

pub fn apply(cx: &mut App) {
    let cfg = config(cx).clone();
    let p = get(&cfg.ui.theme);
    let names = cx.text_system().all_font_names();
    let ui_font = ["Inter", "Adwaita Sans", "Segoe UI Variable", "Segoe UI", "Noto Sans"]
        .into_iter()
        .find(|f| names.iter().any(|n| n == f));
    Theme::change(if p.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        if let Some(f) = ui_font {
            t.font_family = f.into();
        }
        t.mono_font_family = cfg.editor.font_family.clone().into();
        t.mono_font_size = px(cfg.editor.font_size);
        t.font_size = px(cfg.ui.font_size);
        t.radius = px(5.);
        t.radius_lg = px(8.);
        t.shadow = false;
        t.highlight_theme = Arc::new(highlight(p));

        let (bg, panel, raised, border) = (hex(p.bg), hex(p.panel), hex(p.raised), hex(p.border));
        let (fg, muted, accent) = (hex(p.fg), hex(p.muted), hex(p.accent));
        let c = &mut t.colors;
        c.background = bg;
        c.foreground = fg;
        c.border = border;
        c.input = border;
        c.ring = accent;
        c.caret = accent;
        c.selection = hex(p.selection);
        c.muted = raised;
        c.muted_foreground = muted;
        c.accent = raised;
        c.accent_foreground = fg;
        c.popover = panel;
        c.popover_foreground = fg;
        c.primary = accent;
        c.primary_hover = accent.opacity(0.88);
        c.primary_active = accent.opacity(0.76);
        c.primary_foreground = if p.dark { panel } else { hex(0xffffff) };
        c.button_primary = c.primary;
        c.button_primary_hover = c.primary_hover;
        c.button_primary_active = c.primary_active;
        c.button_primary_foreground = c.primary_foreground;
        c.secondary = raised;
        c.secondary_hover = border;
        c.secondary_active = border;
        c.secondary_foreground = fg;
        c.button = raised;
        c.button_hover = border;
        c.button_active = border;
        c.button_foreground = fg;
        c.button_secondary = raised;
        c.button_secondary_hover = border;
        c.button_secondary_active = border;
        c.button_secondary_foreground = fg;
        c.danger = hex(p.red);
        c.success = hex(p.green);
        c.warning = hex(p.yellow);
        c.info = hex(p.blue);
        c.link = hex(p.blue);
        c.list = panel;
        c.list_hover = raised;
        c.list_active = raised;
        c.list_active_border = accent;
        c.sidebar = panel;
        c.sidebar_foreground = fg;
        c.sidebar_border = border;
        c.title_bar = panel;
        c.title_bar_border = border;
        c.scrollbar = gpui::transparent_black();
        c.scrollbar_thumb = muted.opacity(0.3);
        c.scrollbar_thumb_hover = muted.opacity(0.5);
        c.switch = border;
        c.drag_border = accent;
        c.red = hex(p.red);
        c.green = hex(p.green);
        c.yellow = hex(p.yellow);
        c.blue = hex(p.blue);
        c.magenta = hex(p.magenta);
        c.cyan = hex(p.cyan);
    });
}

fn highlight(p: &Palette) -> HighlightTheme {
    let css = |c: u32| format!("#{c:06x}");
    let color = |c: u32| json!({"color": css(c)});
    let italic = |c: u32| json!({"color": css(c), "font_style": "italic"});
    let bold = |c: u32| json!({"color": css(c), "font_weight": 700});
    let mut syntax = serde_json::Map::new();
    let groups: [(Value, &[&str]); 15] = [
        (italic(p.comment), &["comment", "comment_doc"]),
        (color(p.magenta), &["keyword", "preproc", "tag.doctype"]),
        (color(p.blue), &["function", "title", "link_text"]),
        (color(p.green), &["string", "text.literal", "text.code.span"]),
        (color(p.cyan), &["string.escape", "string.regex", "string.special", "operator", "link_uri"]),
        (color(p.orange), &["number", "boolean", "constant", "string.special.symbol"]),
        (color(p.yellow), &["type", "constructor", "enum", "variant", "attribute"]),
        (color(p.red), &["tag", "variable.special", "label"]),
        (color(p.cyan), &["property"]),
        (color(p.fg), &["variable", "primary", "embedded"]),
        (color(p.muted), &["punctuation", "punctuation.bracket", "punctuation.delimiter"]),
        (color(p.accent), &["punctuation.special", "punctuation.list_marker"]),
        (italic(p.comment), &["hint", "predictive"]),
        (italic(p.fg), &["emphasis"]),
        (bold(p.fg), &["emphasis.strong"]),
    ];
    for (style, names) in groups {
        for n in names {
            syntax.insert(n.to_string(), style.clone());
        }
    }
    let theme = json!({
        "name": p.name,
        "appearance": if p.dark { "dark" } else { "light" },
        "style": {
            "editor.background": css(p.bg),
            "editor.foreground": css(p.fg),
            "editor.active_line.background": format!("{}80", css(p.raised)),
            "editor.line_number": css(p.comment),
            "editor.active_line_number": css(p.accent),
            "error": css(p.red),
            "warning": css(p.yellow),
            "info": css(p.blue),
            "success": css(p.green),
            "hint": css(p.cyan),
            "syntax": syntax,
        },
    });
    serde_json::from_value(theme).expect("tema de sintaxe válido")
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_palette_builds_a_syntax_theme() {
        for p in tupin_core::theme::THEMES {
            let t = super::highlight(p);
            for name in ["keyword", "string", "comment", "comment.doc", "type", "tag", "variable.special"] {
                assert!(t.style.syntax.style(name).is_some(), "{} {name}", p.id);
            }
        }
    }
}
