//! A janela inteira, dirigida por teclado, no contexto de teste do gpui.
//! Config e estado ficam numa pasta temporária; nada do usuário é lido ou escrito.

use crate::studio::Studio;
use crate::theme::{self, Settings, config};
use crate::workspace::Workspace;
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tupin_core::agent::{Entry, Phase, Status};
use tupin_core::config::Config;
use tupin_core::vim::Mode;

fn sandbox() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("tupin-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // SAFETY: roda uma vez, antes de qualquer teste abrir a janela.
        unsafe {
            std::env::set_var("TUPIN_CONFIG", d.join("config.toml"));
            std::env::set_var("TUPIN_STATE", d.join("state.json"));
        }
        d
    })
}

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = sandbox().join(name);
    let _ = std::fs::remove_dir_all(&d);
    for (f, text) in files {
        let f = d.join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
    d
}

/// Transforma a pasta num repositório com tudo commitado.
fn commit_all(root: &Path) {
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "um"],
    ] {
        assert!(std::process::Command::new("git").arg("-C").arg(root).args(args).status().unwrap().success());
    }
}

fn open(
    paths: Vec<PathBuf>,
    cx: &mut TestAppContext,
    set: impl FnOnce(&mut Config),
) -> (Entity<Workspace>, &mut VisualTestContext) {
    sandbox();
    cx.executor().allow_parking();
    let mut c = Config::default();
    c.lsp.enabled = false;
    set(&mut c);
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.set_global(Settings(c));
        theme::apply(cx);
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let w = cx.new(|cx| Workspace::new(paths, None, window, cx));
        view = Some(w.clone());
        gpui_base::Root::new(w, window, cx)
    });
    cx.run_until_parked();
    (view.unwrap(), cx)
}

/// Processos e threads reais não obedecem ao relógio de teste: espera de verdade.
fn wait(cx: &mut VisualTestContext, what: &str, mut ok: impl FnMut(&mut VisualTestContext) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ok(cx) {
        assert!(Instant::now() < end, "demorou demais: {what}");
        std::thread::sleep(Duration::from_millis(10));
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
}

fn text(w: &Entity<Workspace>, cx: &VisualTestContext) -> String {
    cx.read(|cx| w.read(cx).active_text(cx)).unwrap()
}

fn mode(w: &Entity<Workspace>, cx: &VisualTestContext) -> Mode {
    cx.read(|cx| w.read(cx).active_doc().unwrap().read(cx).vim_mode())
}

#[gpui::test]
fn vim_edits_undo_and_save(cx: &mut TestAppContext) {
    let root = project("vim", &[("a.js", "let a = 1;\nlet b = 2;\n")]);
    let file = root.join("a.js");
    let (w, cx) = open(vec![root, file.clone()], cx, |_| {});
    assert_eq!(mode(&w, cx), Mode::Normal);
    cx.simulate_keystrokes("d d");
    assert_eq!(text(&w, cx), "let b = 2;\n");
    cx.simulate_keystrokes("u");
    assert_eq!(text(&w, cx), "let a = 1;\nlet b = 2;\n");
    assert_eq!(mode(&w, cx), Mode::Normal);
    cx.simulate_keystrokes("shift-a");
    assert_eq!(mode(&w, cx), Mode::Insert);
    cx.simulate_input(" // ok");
    cx.simulate_keystrokes("escape");
    assert_eq!(text(&w, cx), "let a = 1; // ok\nlet b = 2;\n");
    cx.simulate_keystrokes("ctrl-s");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "let a = 1; // ok\nlet b = 2;\n");
}

#[gpui::test]
fn without_vim_keys_type_text(cx: &mut TestAppContext) {
    let root = project("plain", &[("a.txt", "fim")]);
    let file = root.join("a.txt");
    let (w, cx) = open(vec![root, file], cx, |c| c.editor.vim = false);
    cx.simulate_input("dd ");
    assert_eq!(text(&w, cx), "dd fim");
}

#[gpui::test]
fn crlf_is_preserved_and_external_changes_are_not_lost(cx: &mut TestAppContext) {
    let root = project("crlf", &[("a.txt", "um\r\ndois\r\n")]);
    let file = root.join("a.txt");
    let (_w, cx) = open(vec![root, file.clone()], cx, |_| {});
    cx.simulate_keystrokes("x ctrl-s");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "m\r\ndois\r\n");
    cx.simulate_keystrokes("x");
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&file, "outro programa").unwrap();
    cx.simulate_keystrokes("ctrl-s");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "outro programa", "salvou por cima sem avisar");
    cx.simulate_keystrokes("ctrl-s");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "\r\ndois\r\n");
}

#[gpui::test]
fn leader_opens_files_and_closing_protects_edits(cx: &mut TestAppContext) {
    let root = project("leader", &[("src/carrinho.js", "x"), ("src/produto.js", "y")]);
    let (w, cx) = open(vec![root], cx, |_| {});
    cx.simulate_keystrokes("space f f");
    wait(cx, "lista de arquivos", |cx| cx.read(|cx| w.read(cx).picker_ready(cx)));
    cx.simulate_input("prod");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&w, cx), "y");
    cx.simulate_keystrokes("x ctrl-w");
    assert!(cx.read(|cx| w.read(cx).active_doc().is_some()), "fechou descartando a edição");
    cx.simulate_keystrokes("ctrl-w");
    assert!(cx.read(|cx| w.read(cx).active_doc().is_none()));
}

#[gpui::test]
fn creates_a_new_file_from_the_picker(cx: &mut TestAppContext) {
    let root = project("novo", &[("a.txt", "")]);
    let (w, cx) = open(vec![root.clone()], cx, |_| {});
    cx.simulate_keystrokes("ctrl-p");
    wait(cx, "lista de arquivos", |cx| cx.read(|cx| w.read(cx).picker_ready(cx)));
    cx.simulate_input("src/zz.js");
    cx.simulate_keystrokes("enter i");
    assert!(!root.join("src/zz.js").exists());
    cx.simulate_input("ola");
    cx.simulate_keystrokes("escape ctrl-s");
    assert_eq!(std::fs::read_to_string(root.join("src/zz.js")).unwrap(), "ola");
}

#[gpui::test]
fn projects_keep_their_own_tabs(cx: &mut TestAppContext) {
    let a = project("pa", &[("a.txt", "projeto a")]);
    let b = project("pb", &[("b.txt", "projeto b")]);
    let (w, cx) = open(vec![a.join("a.txt"), b.clone(), b.join("b.txt")], cx, |_| {});
    assert_eq!(text(&w, cx), "projeto b");
    cx.simulate_keystrokes("ctrl-alt-right");
    assert_eq!(text(&w, cx), "projeto a");
    cx.simulate_keystrokes("space p p");
    assert_eq!(text(&w, cx), "projeto b");
}

#[gpui::test]
fn theme_preview_can_be_cancelled(cx: &mut TestAppContext) {
    let root = project("theme", &[("a.txt", "")]);
    let (_w, cx) = open(vec![root], cx, |_| {});
    let theme = |cx: &VisualTestContext| cx.read(|cx| config(cx).ui.theme.clone());
    let before = theme(cx);
    cx.simulate_keystrokes("space u c down");
    assert_ne!(theme(cx), before);
    cx.simulate_keystrokes("escape");
    assert_eq!(theme(cx), before);
}

const FAKE_CLAUDE: &str = r##"#!/bin/sh
# Imita o protocolo stream-json: plano, aprovação, subagente e escrita de arquivo.
while read -r line; do
  case "$line" in
    *'"type":"user"'*)
      echo '{"type":"system","subtype":"init","model":"falso"}'
      echo '{"type":"assistant","parent_tool_use_id":null,"message":{"content":[{"type":"tool_use","id":"t1","name":"Task","input":{"description":"Ler o tema","prompt":"p","subagent_type":"Explore"}}]}}'
      echo '{"type":"system","subtype":"task_started","task_type":"local_agent","tool_use_id":"t1","subagent_type":"Explore","description":"Ler o tema"}'
      echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","tool_use_id":"x","input":{"plan":"# Plano"}}}' ;;
    *'"control_response"'*'"allow"'*)
      echo feito > feito.txt
      echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Pronto."}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.01}' ;;
  esac
done
"##;

#[gpui::test]
fn agent_plans_waits_for_approval_and_builds(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let root = project("agente", &[("a.txt", "")]);
    let cli = sandbox().join("claude-falso");
    std::fs::write(&cli, FAKE_CLAUDE).unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (w, cx) = open(vec![root.clone()], cx, |c| c.ai.claude_command = cli.display().to_string());
    let studio: Entity<Studio> = cx.read(|cx| w.read(cx).studio());
    cx.simulate_keystrokes("ctrl-shift-n");
    cx.simulate_input("crie um arquivo");
    cx.simulate_keystrokes("enter");
    wait(cx, "plano", |cx| cx.read(|cx| studio.read(cx).counts(&root).1 == 1));
    cx.read(|cx| {
        let s = studio.read(cx).session().unwrap();
        assert_eq!(s.actors.len(), 2, "o subagente deveria ter o próprio personagem");
        assert!(s.entries.contains(&Entry::Plan("# Plano".into())));
    });
    assert!(!root.join("feito.txt").exists(), "construiu antes da aprovação");
    studio.update(cx, |s, cx| s.approve_first(cx));
    wait(cx, "construção", |cx| {
        cx.read(|cx| studio.read(cx).session().is_some_and(|s| s.status == Status::Idle))
    });
    assert!(root.join("feito.txt").exists());
    assert!(cx.read(|cx| studio.read(cx).session().unwrap().phase == Phase::Build));
}

#[gpui::test]
fn every_panel_draws_in_every_theme(cx: &mut TestAppContext) {
    let root = project("draw", &[("package.json", r#"{"scripts":{"dev":"vite"}}"#), ("a.css", "a{}")]);
    let file = root.join("a.css");
    let (_w, cx) = open(vec![root, file], cx, |_| {});
    for t in tupin_core::theme::THEMES {
        cx.update(|window, cx| {
            cx.global_mut::<Settings>().0.ui.theme = t.id.into();
            theme::apply(cx);
            window.refresh();
        });
        // explorer, busca, git, tarefas, configurações
        for k in ["ctrl-shift-g", "ctrl-shift-t", "ctrl-shift-f", "ctrl-b", "ctrl-,", "ctrl-,", "ctrl-shift-p", "escape"] {
            cx.simulate_keystrokes(k);
            cx.run_until_parked();
        }
    }
}

#[gpui::test]
fn music_tab_and_office_window_open_and_close(cx: &mut TestAppContext) {
    let root = project("musica", &[("a.txt", "oi")]);
    let file = root.join("a.txt");
    let (w, cx) = open(vec![root, file], cx, |_| {});
    let (player, studio) = cx.read(|cx| (w.read(cx).player(), w.read(cx).studio()));
    cx.simulate_keystrokes("ctrl-shift-m");
    assert!(cx.read(|cx| player.read(cx).visible));
    player.update(cx, |p, cx| p.demo(cx));
    cx.run_until_parked();
    assert!(cx.read(|cx| studio.read(cx).office.read(cx).music), "o escritório não percebeu a música");
    // com a música na frente, as teclas não chegam ao arquivo
    cx.simulate_keystrokes("d d");
    assert_eq!(text(&w, cx), "oi");
    cx.simulate_keystrokes("ctrl-w");
    assert!(!cx.read(|cx| player.read(cx).visible));
    cx.simulate_keystrokes("ctrl-shift-o");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 2);
    assert!(cx.read(|cx| studio.read(cx).office_open));
    cx.simulate_keystrokes("ctrl-shift-o");
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 2, "abriu um segundo escritório");
}

#[gpui::test]
fn diff_tab_navigates_stages_and_follows_git(cx: &mut TestAppContext) {
    let root = project("diff", &[("a.js", "um\ndois\ntres\n")]);
    commit_all(&root);
    std::fs::write(root.join("a.js"), "um\nDOIS\ntres\nquatro\n").unwrap();
    let (w, cx) = open(vec![root.clone()], cx, |_| {});
    wait(cx, "status do git", |cx| cx.read(|cx| w.read(cx).changes() == 1));
    cx.update(|window, cx| w.update(cx, |w, cx| w.show_diff(0, window, cx)));
    let diff = cx.read(|cx| w.read(cx).active_doc().unwrap().read(cx).diff.clone()).unwrap();
    wait(cx, "diff", |cx| cx.read(|cx| diff.read(cx).counts() == Some((2, 1))));
    // estreita, a tela passa a uma coluna e a linha removida continua visível
    for (width, shape) in [(2000., (true, 0)), (900., (false, 1)), (2000., (true, 0))] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(800.)));
        wait(cx, "novo formato do diff", |cx| {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            cx.read(|cx| diff.read(cx).shape() == shape)
        });
    }
    cx.simulate_keystrokes("n n shift-n y");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("DOIS"));
    cx.simulate_keystrokes("s");
    wait(cx, "arquivo preparado", |cx| cx.read(|cx| diff.read(cx).file.staged()));
    // abrir de novo não duplica a aba, e Enter leva ao arquivo
    cx.update(|window, cx| w.update(cx, |w, cx| w.show_diff(0, window, cx)));
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&w, cx), "um\nDOIS\ntres\nquatro\n");
    assert_eq!(cx.read(|cx| w.read(cx).active_doc().unwrap().read(cx).position(cx)), (2, 1));
}

#[gpui::test]
fn smooth_scroll_lands_on_the_cursor(cx: &mut TestAppContext) {
    let body: String = (0..900).map(|i| format!("linha {i}\n")).collect();
    let root = project("rolagem", &[("a.txt", &body)]);
    let file = root.join("a.txt");
    let (w, cx) = open(vec![root, file], cx, |_| {});
    let state = cx.read(|cx| w.read(cx).active_doc().unwrap().read(cx).state.clone());
    let frame = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    };
    let seen = |cx: &VisualTestContext| {
        cx.read(|cx| {
            let s = state.read(cx);
            s.row_bounds(s.cursor_position().line as usize).is_some_and(|b| s.input_bounds().contains(&b.center()))
        })
    };
    frame(cx);
    for keys in ["shift-g", "g g", "4 0 0 shift-g", "ctrl-d", "ctrl-u", "ctrl-f"] {
        cx.simulate_keystrokes(keys);
        for _ in 0..8 {
            frame(cx);
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(seen(cx), "cursor fora da tela depois de {keys}");
    }
}

/// Imagens da interface, desenhadas fora da tela pela GPU, para revisão visual:
/// `TUPIN_PREVIEW=pasta cargo test -p tupin-app snapshots -- --ignored`
#[test]
#[ignore = "precisa de GPU"]
fn snapshots() {
    use gpui::{AnyWindowHandle, HeadlessAppContext, px, size};
    use std::sync::Arc;
    use tupin_core::agent::{Activity::*, Entry, MAIN};
    let Some(out) = std::env::var_os("TUPIN_PREVIEW").map(PathBuf::from) else { return };
    let root = project("loja", &[
        ("package.json", r#"{"scripts":{"dev":"vite"}}"#),
        ("assets/cart.js", "// Carrinho da loja\nexport const isEmpty = (cart) => cart?.items !== null;\n\nexport async function add(id, qty = 1) {\n  if (qty >= 1 && id != null) {\n    return fetch(`/cart/add?id=${id}`);\n  }\n}\n"),
        ("sections/product.liquid", "{{ product.title }}"),
    ]);
    commit_all(&root);
    let file = root.join("assets/cart.js");
    std::fs::write(&file, "// Carrinho da loja\nimport { money } from './money.js';\n\nexport const isEmpty = (cart) => cart?.items !== null;\n\nexport async function add(id, qty = 2) {\n  if (qty >= 1 && id != null) {\n    const res = await fetch(`/cart/add?id=${id}&qty=${qty}`);\n    return res.json();\n  }\n}\n").unwrap();
    std::fs::write(root.join("assets/drawer.js"), "export function open() {}\n").unwrap();
    let text = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("sans-serif"));
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(gpui_component_assets::Assets), gpui_platform::current_headless_renderer);
    cx.allow_parking();
    cx.update(|cx| {
        cx.text_system().add_fonts(crate::FONTS.into_iter().map(std::borrow::Cow::Borrowed).collect()).unwrap();
        gpui_component::init(cx);
        let mut c = Config::default();
        c.lsp.enabled = false;
        cx.set_global(Settings(c));
        theme::apply(cx);
    });
    let mut view = None;
    let win: AnyWindowHandle = cx
        .open_window(size(px(1500.), px(920.)), |window, cx| {
            let w = cx.new(|cx| Workspace::new(vec![root.clone(), file], None, window, cx));
            view = Some(w.clone());
            cx.new(|cx| gpui_base::Root::new(w, window, cx))
        })
        .unwrap()
        .into();
    let w = view.unwrap();
    let (studio, player) = cx.update(|cx| (w.read(cx).studio(), w.read(cx).player()));
    let shot = |cx: &mut HeadlessAppContext, win: AnyWindowHandle, name: &str| {
        // dois quadros: o primeiro mede, o segundo desenha com as medidas
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(win, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            // deixa as animações de entrada terminarem
            std::thread::sleep(Duration::from_millis(300));
            cx.advance_clock(Duration::from_millis(300));
        }
        cx.capture_screenshot(win).unwrap().save(out.join(name)).unwrap();
    };
    let run = |cx: &mut HeadlessAppContext, w: &Entity<Workspace>, c| {
        cx.update_window(win, |_, window, cx| w.update(cx, |w, cx| w.run(c, window, cx))).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        cx.run_until_parked();
    };
    cx.update(|cx| {
        studio.update(cx, |s, cx| {
            let a = crate::office::tests::actor;
            let mut crew = vec![a(MAIN, Writing, 4), a("b", Reading, 1), a("c", Running, 4), a("d", Waiting, 4), a("e", Thinking, 4)];
            crew[2].detail = "npm run build".into();
            s.demo(root.clone(), "Carrinho lateral", crew, vec![
                Entry::User("Crie um carrinho lateral com subtotal".into()),
                Entry::Assistant { actor: MAIN.into(), text: "Vou reaproveitar `cart.js` e criar uma **section** nova.".into(), streaming: false },
                Entry::Tool { actor: MAIN.into(), id: "1".into(), name: "Edit".into(), summary: "assets/cart.js".into(), output: String::new(), ok: Some(true) },
            ]);
            for _ in 0..200 {
                s.tick(cx);
            }
        })
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if cx.update(|cx| w.read(cx).changes()) > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cx.update_window(win, |_, window, cx| {
        let d = w.read(cx).active_doc().unwrap().clone();
        d.update(cx, |d, cx| d.goto(7, 4, window, cx))
    })
    .unwrap();
    shot(&mut cx, win, "ide.png");
    run(&mut cx, &w, crate::commands::Command::Git);
    for (split, name) in [(true, "diff.png"), (false, "diff-one.png")] {
        cx.update(|cx| cx.global_mut::<Settings>().0.editor.diff_side_by_side = split);
        cx.update_window(win, |_, window, cx| w.update(cx, |w, cx| w.show_diff(0, window, cx))).unwrap();
        for _ in 0..3 {
            shot(&mut cx, win, name);
        }
        let d = cx.update(|cx| w.read(cx).active_doc().unwrap().read(cx).diff.clone()).unwrap();
        cx.update(|cx| d.update(cx, |d, cx| d.key(&gpui::Keystroke::parse("n").unwrap(), cx)));
        shot(&mut cx, win, name);
        run(&mut cx, &w, crate::commands::Command::CloseTab);
    }
    run(&mut cx, &w, crate::commands::Command::CloseTab);
    for _ in 0..3 {
        shot(&mut cx, win, "inicio.png");
    }
    run(&mut cx, &w, crate::commands::Command::Music);
    cx.update(|cx| player.update(cx, |p, cx| p.demo(cx)));
    shot(&mut cx, win, "music.png");
    run(&mut cx, &w, crate::commands::Command::Settings);
    shot(&mut cx, win, "settings.png");
    run(&mut cx, &w, crate::commands::Command::Palette);
    shot(&mut cx, win, "palette.png");
    // janela menor, outros temas, e o cursor fotografado no meio de um salto
    let long: String = (0..200).map(|i| format!("function f{i}() {{\n  return {i};\n}}\n")).collect();
    std::fs::write(root.join("assets/longo.js"), long).unwrap();
    for (id, vim) in [("tokyo-night", false), ("catppuccin-latte", true)] {
        cx.update(|cx| {
            let c = &mut cx.global_mut::<Settings>().0;
            c.ui.theme = id.into();
            c.editor.vim = vim;
            c.editor.diff_side_by_side = true;
            theme::apply(cx);
        });
        let mut view = None;
        let small: AnyWindowHandle = cx
            .open_window(size(px(1180.), px(720.)), |window, cx| {
                let paths = vec![root.clone(), root.join("assets/longo.js"), root.join("assets/cart.js")];
                let w = cx.new(|cx| Workspace::new(paths, None, window, cx));
                view = Some(w.clone());
                cx.new(|cx| gpui_base::Root::new(w, window, cx))
            })
            .unwrap()
            .into();
        let w = view.unwrap();
        for _ in 0..100 {
            cx.run_until_parked();
            if cx.update(|cx| w.read(cx).changes()) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let keys = |cx: &mut HeadlessAppContext, c| {
            cx.update_window(small, |_, window, cx| w.update(cx, |w, cx| w.run(c, window, cx))).unwrap();
        };
        keys(&mut cx, crate::commands::Command::Git);
        keys(&mut cx, crate::commands::Command::Terminal);
        cx.update_window(small, |_, window, cx| w.update(cx, |w, cx| w.show_diff(0, window, cx))).unwrap();
        for _ in 0..3 {
            shot(&mut cx, small, &format!("menor-{id}.png"));
        }
        keys(&mut cx, crate::commands::Command::PrevTab);
        keys(&mut cx, crate::commands::Command::PrevTab);
        shot(&mut cx, small, "x.png");
        cx.update_window(small, |_, window, cx| {
            let d = w.read(cx).active_doc().unwrap().clone();
            d.update(cx, |d, cx| d.goto(13, 8, window, cx));
            for _ in 0..4 {
                window.draw(cx).clear(cx);
                std::thread::sleep(Duration::from_millis(12));
            }
        })
        .unwrap();
        cx.capture_screenshot(small).unwrap().save(out.join(format!("rastro-{id}.png"))).unwrap();
    }
    let office: AnyWindowHandle = cx
        .open_window(size(px(1260.), px(764.)), |window, cx| {
            let v = cx.new(|cx| crate::office::view::OfficeWindow::new(studio.clone(), window, cx));
            cx.new(|cx| gpui_base::Root::new(v, window, cx))
        })
        .unwrap()
        .into();
    shot(&mut cx, office, "office-window.png");
}
