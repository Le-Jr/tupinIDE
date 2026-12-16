use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub ui: Ui,
    pub editor: Editor,
    pub ai: Ai,
    pub terminal: Terminal,
    pub lsp: Lsp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ui {
    pub theme: String,
    pub font_size: f32,
    pub animations: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Editor {
    pub font_family: String,
    pub font_size: f32,
    pub ligatures: bool,
    pub vim: bool,
    pub autocomplete: bool,
    pub line_numbers: bool,
    pub soft_wrap: bool,
    pub tab_size: usize,
    pub format_on_save: bool,
    /// Rolagem suave nos saltos do cursor.
    pub smooth_scroll: bool,
    /// Rastro que o cursor deixa ao pular.
    pub smear_cursor: bool,
    /// Realça o bloco de código em volta do cursor.
    pub indent_scope: bool,
    /// Diff em duas colunas; senão, numa só.
    pub diff_side_by_side: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Claude,
    Codex,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Codex => "GPT",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ai {
    pub default_provider: Provider,
    pub claude_command: String,
    pub codex_command: String,
    pub claude_model: String,
    pub codex_model: String,
    pub completion: Completion,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Completion {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    /// Nome da variável de ambiente; a chave em si nunca é gravada.
    pub api_key_env: String,
    pub debounce_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminal {
    pub shell: String,
    pub font_size: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lsp {
    pub enabled: bool,
    pub servers: BTreeMap<String, Server>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub command: Vec<String>,
}

impl Default for Ui {
    fn default() -> Self {
        Ui { theme: "tupi-noite".into(), font_size: 14., animations: true }
    }
}
impl Default for Editor {
    fn default() -> Self {
        Editor {
            font_family: "JetBrainsMono Nerd Font".into(),
            font_size: 14.,
            ligatures: true,
            vim: true,
            autocomplete: true,
            line_numbers: true,
            soft_wrap: false,
            tab_size: 2,
            format_on_save: false,
            smooth_scroll: true,
            smear_cursor: true,
            indent_scope: true,
            diff_side_by_side: true,
        }
    }
}
impl Default for Ai {
    fn default() -> Self {
        Ai {
            default_provider: Provider::Claude,
            claude_command: "claude".into(),
            codex_command: "codex".into(),
            claude_model: String::new(),
            codex_model: String::new(),
            completion: Completion::default(),
        }
    }
}
impl Default for Completion {
    fn default() -> Self {
        Completion {
            enabled: false,
            base_url: "https://api.openai.com/v1".into(),
            model: String::new(),
            api_key_env: "OPENAI_API_KEY".into(),
            debounce_ms: 400,
        }
    }
}
impl Default for Terminal {
    fn default() -> Self {
        Terminal { shell: String::new(), font_size: 13. }
    }
}
impl Default for Lsp {
    fn default() -> Self {
        Lsp { enabled: true, servers: BTreeMap::new() }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        std::env::var_os("TUPIN_CONFIG").map(PathBuf::from).unwrap_or_else(|| {
            dirs::config_dir().unwrap_or_else(|| ".".into()).join("tupinide/config.toml")
        })
    }

    /// Lê a configuração. Arquivo ausente não é erro; arquivo inválido é, para que
    /// ninguém o sobrescreva com os padrões sem perceber.
    pub fn load() -> Result<Config> {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(s) => Self::parse(&s).with_context(|| path.display().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| path.display().to_string()),
        }
    }

    pub fn parse(s: &str) -> Result<Config> {
        let mut c: Config = toml::from_str(s)?;
        c.ui.font_size = c.ui.font_size.clamp(9., 32.);
        c.editor.font_size = c.editor.font_size.clamp(8., 48.);
        c.terminal.font_size = c.terminal.font_size.clamp(8., 48.);
        c.editor.tab_size = c.editor.tab_size.clamp(1, 16);
        Ok(c)
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, toml::to_string_pretty(self)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_file_keeps_defaults_and_round_trips() {
        let c = Config::parse("[editor]\nvim = false\ntab_size = 0\n[ai]\ndefault_provider='codex'").unwrap();
        assert!(!c.editor.vim && c.editor.ligatures);
        assert_eq!((c.editor.tab_size, c.ai.default_provider), (1, Provider::Codex));
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()).unwrap(), c);
        assert!(Config::parse("editor = 3").is_err());
    }
}
