# Configuração

Arquivo: `~/.config/tupinide/config.toml` (no macOS e no Windows, o diretório de
configuração do sistema). Criado na primeira alteração e recarregado ao salvar pela IDE.
Opções ausentes usam o padrão.

```toml
[ui]
theme = "tupi-noite"      # tupi-noite, tokyo-night, catppuccin-mocha, catppuccin-latte,
                          # gruvbox, kanagawa, rose-pine, nord, everforest
font_size = 14.0
animations = true

[editor]
font_family = "JetBrainsMono Nerd Font"
font_size = 14.0
ligatures = true
vim = true
autocomplete = true       # sugestões do LSP
line_numbers = true
soft_wrap = false
tab_size = 2
format_on_save = false
smooth_scroll = true       # a tela desliza quando o cursor salta
smear_cursor = true        # rastro do cursor
indent_scope = true        # acende a guia do bloco atual
diff_side_by_side = true   # false = uma coluna só

[ai]
default_provider = "claude"   # claude | codex
claude_command = "claude"
codex_command = "codex"
claude_model = ""             # vazio = padrão do CLI
codex_model = ""

[ai.completion]               # ghost text estilo Copilot
enabled = false
base_url = "https://api.openai.com/v1"
model = ""
api_key_env = "OPENAI_API_KEY"   # nome da variável; a chave não fica no arquivo
debounce_ms = 400

[terminal]
shell = ""                    # vazio = $SHELL
font_size = 13.0

[lsp]
enabled = true

[lsp.servers.typescript]      # troque ou acrescente servidores por linguagem
command = ["typescript-language-server", "--stdio"]
```

O completion por IA envia o trecho ao redor do cursor para `base_url`. Por isso vem
desligado. Qualquer servidor compatível com `/chat/completions` serve, inclusive local.
