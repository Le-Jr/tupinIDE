//! Todos os comandos da IDE: paleta, atalhos e leader usam a mesma lista.

use gpui::Keystroke;

macro_rules! commands {
    ($($name:ident $label:literal $key:literal $leader:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Command { $($name),* }
        /// (comando, rótulo, atalho, sequência do leader)
        pub const ALL: &[(Command, &str, &str, &str)] = &[$((Command::$name, $label, $key, $leader)),*];
    };
}

commands! {
    FindFile "Abrir arquivo" "ctrl-p" "ff";
    Palette "Paleta de comandos" "ctrl-shift-p" ":";
    Buffers "Abas abertas" "" "fb";
    SearchProject "Buscar no projeto" "ctrl-shift-f" "sg";
    Explorer "Mostrar ou ocultar explorer" "ctrl-b" "e";
    Music "Música" "ctrl-shift-m" "m";
    PlayPause "Tocar ou pausar" "ctrl-alt-p" "";
    NextTrack "Próxima música" "ctrl-alt-." "";
    PrevTrack "Música anterior" "ctrl-alt-," "";
    Git "Controle de versão" "ctrl-shift-g" "gg";
    Tasks "Tarefas do projeto" "ctrl-shift-t" "tt";
    Terminal "Mostrar ou ocultar terminal" "ctrl-`" "tp";
    NewTerminal "Novo terminal" "ctrl-shift-`" "tn";
    Studio "Mostrar ou ocultar agentes" "ctrl-shift-a" "aa";
    NewAgent "Nova sessão de agente" "ctrl-shift-n" "an";
    Office "Abrir o escritório dos agentes" "ctrl-shift-o" "ao";
    StopAgent "Interromper agente" "" "as";
    Save "Salvar" "ctrl-s" "w";
    CloseTab "Fechar aba" "ctrl-w" "bd";
    NextTab "Próxima aba" "ctrl-tab" "bn";
    PrevTab "Aba anterior" "ctrl-shift-tab" "bp";
    Format "Formatar arquivo" "ctrl-alt-f" "cf";
    AddProject "Adicionar projeto à janela" "ctrl-o" "pa";
    NextProject "Próximo projeto" "ctrl-alt-right" "pn";
    PrevProject "Projeto anterior" "ctrl-alt-left" "pp";
    CloseProject "Fechar projeto" "" "pd";
    Theme "Trocar tema" "" "uc";
    ToggleVim "Ligar ou desligar Vim" "ctrl-alt-v" "uv";
    ToggleAutocomplete "Ligar ou desligar autocomplete" "" "ua";
    ToggleAi "Ligar ou desligar completion por IA" "" "ui";
    ToggleLigatures "Ligar ou desligar ligatures" "" "ul";
    ToggleWrap "Ligar ou desligar quebra de linha" "" "uw";
    FontUp "Aumentar fonte" "ctrl-=" "";
    FontDown "Diminuir fonte" "ctrl--" "";
    Settings "Configurações" "ctrl-," "us";
    OpenConfig "Abrir config.toml" "" "uo";
}

impl Command {
    pub fn info(self) -> &'static (Command, &'static str, &'static str, &'static str) {
        ALL.iter().find(|c| c.0 == self).unwrap()
    }
    /// Atalho legível: `Ctrl+Shift+P`.
    pub fn shortcut(self) -> String {
        pretty(self.info().2)
    }
}

pub fn pretty(key: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    let (mods, last) = match key.strip_suffix("--") {
        Some(m) => (m, "-"),
        None => key.rsplit_once('-').unwrap_or(("", key)),
    };
    let mut parts: Vec<String> = mods.split('-').filter(|s| !s.is_empty()).map(title).collect();
    parts.push(match last {
        "right" => "→".into(),
        "left" => "←".into(),
        k => title(k),
    });
    parts.join("+")
}

fn title(s: &str) -> String {
    let s = if cfg!(target_os = "macos") && s == "ctrl" { "cmd" } else { s };
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Encontra o comando do atalho. `in_terminal` deixa Ctrl+letra para o shell.
pub fn from_key(k: &Keystroke, in_terminal: bool) -> Option<Command> {
    let m = k.modifiers;
    let primary = if cfg!(target_os = "macos") { m.platform } else { m.control };
    if !primary {
        return None;
    }
    let mut s = String::from("ctrl-");
    if m.alt {
        s.push_str("alt-");
    }
    if m.shift {
        s.push_str("shift-");
    }
    let key = match k.key.to_lowercase().as_str() {
        "~" => "`".to_string(),
        "+" => "=".to_string(),
        other => other.to_string(),
    };
    // Ctrl++ precisa de Shift em alguns teclados
    if key == "=" {
        s = s.replace("shift-", "");
    }
    s.push_str(&key);
    let plain = !m.shift && !m.alt;
    if in_terminal && plain && cfg!(not(target_os = "macos")) && !matches!(key.as_str(), "`" | "tab" | "," | "=" | "-")
    {
        return None;
    }
    ALL.iter().find(|c| c.2 == s).map(|c| c.0)
}

/// Resultado de digitar `keys` depois do leader.
pub enum Leader {
    Run(Command),
    /// Continuações possíveis: próxima tecla e descrição.
    More(Vec<(char, String)>),
    None,
}

fn group(prefix: &str) -> &'static str {
    match prefix {
        "a" => "Agentes",
        "b" => "Abas",
        "c" => "Código",
        "f" => "Arquivos",
        "g" => "Git",
        "p" => "Projetos",
        "s" => "Busca",
        "t" => "Terminal e tarefas",
        "u" => "Interface",
        _ => "…",
    }
}

pub fn leader(keys: &str) -> Leader {
    if let Some(c) = ALL.iter().find(|c| !c.3.is_empty() && c.3 == keys) {
        return Leader::Run(c.0);
    }
    let mut next: Vec<(char, String)> = vec![];
    for c in ALL.iter().filter(|c| c.3.starts_with(keys) && c.3.len() > keys.len()) {
        let ch = c.3[keys.len()..].chars().next().unwrap();
        if next.iter().any(|n| n.0 == ch) {
            continue;
        }
        let full = format!("{keys}{ch}");
        let label = if c.3 == full { c.1.to_string() } else { format!("+{}", group(&full)) };
        next.push((ch, label));
    }
    next.sort_by_key(|n| (n.1.starts_with('+'), n.0));
    if next.is_empty() { Leader::None } else { Leader::More(next) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_and_leaders_are_unique_and_unambiguous() {
        for (i, a) in ALL.iter().enumerate() {
            for b in &ALL[i + 1..] {
                assert!(a.2.is_empty() || a.2 != b.2, "atalho repetido {}", a.2);
                if !a.3.is_empty() && !b.3.is_empty() {
                    assert!(!a.3.starts_with(b.3) && !b.3.starts_with(a.3), "{} x {}", a.3, b.3);
                }
            }
        }
    }

    #[test]
    fn resolves_keys() {
        let k = |s: &'static str| Keystroke::parse(s).unwrap();
        if cfg!(not(target_os = "macos")) {
            assert_eq!(from_key(&k("ctrl-p"), false), Some(Command::FindFile));
            assert_eq!(from_key(&k("ctrl-p"), true), None);
            assert_eq!(from_key(&k("ctrl-shift-p"), true), Some(Command::Palette));
            assert_eq!(from_key(&k("ctrl--"), false), Some(Command::FontDown));
            assert_eq!(Command::FontDown.shortcut(), "Ctrl+-");
            assert_eq!(Command::NextProject.shortcut(), "Ctrl+Alt+→");
        }
        assert!(matches!(leader("ff"), Leader::Run(Command::FindFile)));
        assert!(matches!(leader("f"), Leader::More(n) if n.len() == 2));
        assert!(matches!(leader("zz"), Leader::None));
    }
}
