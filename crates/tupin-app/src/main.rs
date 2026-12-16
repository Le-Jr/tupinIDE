#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod commands;
mod diff;
mod editor;
mod fx;
mod office;
mod picker;
mod player;
mod studio;
mod terminal;
mod theme;
mod ui;
mod workspace;
#[cfg(test)]
mod e2e;

use gpui::*;
use std::borrow::Cow;
use std::path::PathBuf;
use tupin_core::config::Config;

const FONTS: [&[u8]; 3] = [
    include_bytes!("../assets/fonts/JetBrainsMonoNerdFont-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMonoNerdFont-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMonoNerdFont-Italic.ttf"),
];

static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Milissegundos do início do programa até o primeiro desenho da janela.
fn ready_in() -> Option<u128> {
    static MS: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    START.get().map(|t| *MS.get_or_init(|| t.elapsed().as_millis()))
}

const HELP: &str = "TupinIDE

Uso: tupin [pasta | arquivo]...

Sem argumentos, reabre os projetos da última vez.";

fn main() {
    START.get_or_init(std::time::Instant::now);
    let mut paths: Vec<PathBuf> = vec![];
    for a in std::env::args_os().skip(1) {
        match a.to_str() {
            Some("-h" | "--help") => return println!("{HELP}"),
            Some("-V" | "--version") => return println!("tupin {}", env!("CARGO_PKG_VERSION")),
            _ => match std::fs::canonicalize(&a) {
                Ok(p) => paths.push(p),
                Err(e) => {
                    eprintln!("tupin: {}: {e}", PathBuf::from(a).display());
                    std::process::exit(1);
                }
            },
        }
    }

    gpui_platform::application().with_assets(gpui_component_assets::Assets).run(move |cx| {
        if let Err(e) = cx.text_system().add_fonts(FONTS.into_iter().map(Cow::Borrowed).collect()) {
            eprintln!("tupin: fonte embutida: {e}");
        }
        gpui_component::init(cx);
        let (config, problem) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(format!("Configuração inválida, usando o padrão: {e:#}"))),
        };
        cx.set_global(theme::Settings(config));
        theme::apply(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)),
            window_min_size: Some(size(px(720.), px(420.))),
            titlebar: Some(TitlebarOptions { title: Some("TupinIDE".into()), ..Default::default() }),
            app_id: Some("tupinide".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| workspace::Workspace::new(paths, problem, window, cx));
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
