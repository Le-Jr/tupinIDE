# TupinIDE

IDE nativa em Rust, desenhada pela GPU, para quem toca vários projetos ao mesmo tempo com
agentes de IA. Uma alternativa leve ao VS Code e aos CLIs `claude` e `codex` soltos no terminal.

![Editor, painel de agentes e barra de status](docs/imagens/editor.webp)

> Versão 0.1, em desenvolvimento. Roda no Linux; Windows e macOS estão no plano, ainda sem teste.

## O que ela faz

### Agentes de IA que você vê trabalhando

Descreva a tarefa, leia o plano, aprove e acompanhe a construção. Funciona com **Claude** e
**GPT (Codex)** pelos CLIs oficiais, usando o login que você já tem: a IDE não guarda chaves.
Dá para manter várias sessões abertas, em projetos diferentes, na mesma janela.

Cada agente e subagente vira uma pessoa num escritório em pixel art, com nome, roupa e mesa.
O que a pessoa faz vem de eventos reais: digita quando edita, vai à estante quando lê, acena
quando precisa de você e solta confete quando termina.

![Escritório dos agentes](docs/imagens/escritorio.webp)

### Editor com a pegada do LazyVim

- Modo **Vim** completo o bastante para o dia a dia, com leader no `Espaço` e painel which-key.
- **Movimento**: rolagem suave, rastro do cursor, bloco de código atual aceso.
- Realce com tree-sitter, dobras, **ligatures** e JetBrainsMono Nerd Font embutida.
- Autocomplete, hover, ir para definição e diagnósticos por **LSP**.
- Sugestão de código por IA (ghost text) com qualquer servidor compatível com a API da OpenAI.

### Git e diff

Diff lado a lado ou unificado, com sintaxe, palavras trocadas em destaque, trechos iguais
dobrados e uma régua com todas as mudanças. Prepare arquivos e faça commit sem sair da janela.

![Diff lado a lado](docs/imagens/diff.webp)

### Feita para Salesforce, Shopify, WordPress e web

O tipo do projeto é detectado pelos arquivos e traz as tarefas prontas:

| Projeto | Detectado por | Exemplos de tarefas |
| --- | --- | --- |
| Salesforce | `sfdx-project.json` | abrir org, baixar mudanças, testes Apex, logs, deploy |
| Tema Shopify | `layout/theme.liquid` | `theme dev`, `theme check`, pull, push |
| App Shopify | `shopify.app*.toml` | `app dev`, gerar extensão, deploy |
| WordPress | `wp-content`, cabeçalho de tema ou plugin | servidor local, plugins, cache, exportar banco |
| Web | `package.json` | os scripts do projeto |

Comandos que mexem em ambiente remoto ou em dados só são **digitados** no terminal. Quem aperta
Enter é você.

### Spotify numa aba

![Player do Spotify](docs/imagens/musica.webp)

Capa, vinil girando e controles do app do Spotify aberto no computador, sem login (só Linux).
A onda de progresso é um desenho decorativo, não uma análise do áudio.

### E mais

- Vários projetos na mesma janela, cada um com abas, terminais e agentes próprios.
- Terminal integrado.
- Nove temas: Tupi Noite, Tokyo Night, Catppuccin Mocha e Latte, Gruvbox, Kanagawa, Rosé Pine,
  Nord e Everforest.
- Quase tudo se desliga: Vim, autocomplete, IA, ligatures, LSP e cada animação.

## Instalação

Por enquanto, compilando do código.

**Você precisa de:**

- Linux com Wayland ou X11 e um driver **Vulkan** funcionando;
- [Rust via rustup](https://rustup.rs): a versão certa (1.100.1) é baixada sozinha, por causa do
  `rust-toolchain.toml`, sem mudar a sua versão padrão;
- um compilador C, `git`, `libxkbcommon`, `libxcb` e `fontconfig`.

**Opcionais**, usados só se estiverem instalados: os CLIs `claude` e `codex` para os agentes, e
os servidores de linguagem (veja [abaixo](#servidores-de-linguagem)).

```bash
gh repo clone Le-Jr/tupinIDE
cd tupinIDE
cargo build --release
./target/release/tupin ~/projeto-a ~/projeto-b
```

O primeiro build é demorado. Para chamar `tupin` de qualquer lugar:

```bash
install -Dm755 target/release/tupin ~/.local/bin/tupin
```

Sem argumentos, a IDE reabre os projetos e abas da última vez.

## Atalhos principais

| Ação | Atalho | Com Vim |
| --- | --- | --- |
| Abrir arquivo | `Ctrl+P` | `Espaço f f` |
| Paleta de comandos | `Ctrl+Shift+P` | `Espaço :` |
| Buscar no projeto | `Ctrl+Shift+F` | `Espaço s g` |
| Explorer | `Ctrl+B` | `Espaço e` |
| Controle de versão | `Ctrl+Shift+G` | `Espaço g g` |
| Terminal | `` Ctrl+` `` | `Espaço t p` |
| Novo agente | `Ctrl+Shift+N` | `Espaço a n` |
| Escritório dos agentes | `Ctrl+Shift+O` | `Espaço a o` |
| Música | `Ctrl+Shift+M` | `Espaço m` |
| Próximo projeto | `Ctrl+Alt+→` | `Espaço p n` |
| Ligar ou desligar o Vim | `Ctrl+Alt+V` | `Espaço u v` |
| Configurações | `Ctrl+,` | `Espaço u s` |

No diff: `n` e `Shift+N` pulam entre mudanças, `v` troca o modo, `s` prepara para o commit, `y`
copia e `Enter` abre o arquivo. A lista completa está em [docs/UX.md](docs/UX.md).

## Configuração

Pela tela de configurações ou em `~/.config/tupinide/config.toml`:

```toml
[ui]
theme = "tokyo-night"
animations = true

[editor]
font_size = 14.0
vim = true
smooth_scroll = true
diff_side_by_side = true

[ai]
default_provider = "claude"   # ou "codex"
```

Todas as opções: [docs/CONFIGURACAO.md](docs/CONFIGURACAO.md).

### Servidores de linguagem

A IDE usa o que encontrar no `PATH`, entre eles:

| Linguagem | Servidor |
| --- | --- |
| JavaScript e TypeScript | `vtsls` ou `typescript-language-server` |
| PHP | `intelephense` ou `phpactor` |
| Liquid | `shopify theme language-server` |
| CSS, HTML, JSON | `vscode-css-language-server` e os equivalentes |
| YAML, Bash | `yaml-language-server`, `bash-language-server` |

Para trocar ou acrescentar, use `[lsp.servers.<linguagem>]`.

## Privacidade e segurança

- As conversas com agentes passam só pelos CLIs `claude` e `codex`, com a sua conta.
- A sugestão de código por IA vem **desligada**: ela envia o trecho ao redor do cursor ao
  servidor configurado. A chave fica numa variável de ambiente, nunca no arquivo.
- Com o Claude, comandos que exigem autorização esperam por você. No Build, o Codex não oferece
  essa aprovação por comando; o limite é o sandbox dele, e a IDE avisa isso na sessão.
- Para a música, a única chamada de rede é baixar a capa do CDN do Spotify.

## Desenvolvimento

```
crates/
├── tupin-core   lógica sem interface: Vim, agentes, git, diff, LSP, projetos, temas
└── tupin-app    janela e componentes em GPUI; gera o binário `tupin`
```

```bash
cargo run -- ~/um-projeto              # roda em modo de desenvolvimento
cargo test                             # testes, incluindo a janela dirigida por teclado
cargo clippy --all-targets
```

As imagens deste README são geradas pela própria suíte, fora da tela (precisa de GPU):

```bash
mkdir -p /tmp/fotos
TUPIN_PREVIEW=/tmp/fotos cargo test -p tupin-app snapshots -- --ignored
```

| Documento | Conteúdo |
| --- | --- |
| [PRODUTO](docs/PRODUTO.md) | Problema, escopo, requisitos e metas |
| [ARQUITETURA](docs/ARQUITETURA.md) | Crates, threads e decisões técnicas |
| [UX](docs/UX.md) | Layout, atalhos, movimento, diff e temas |
| [AGENTES](docs/AGENTES.md) | Protocolos do Claude e do Codex, e o escritório |
| [CONFIGURACAO](docs/CONFIGURACAO.md) | Todas as opções |
| [ROADMAP](docs/ROADMAP.md) | O que está pronto, testado, medido e o que falta |

## Limitações de hoje

- Testada só em Linux.
- O explorer ainda não renomeia, apaga nem cria pastas. Para criar um arquivo, digite o nome
  novo no `Ctrl+P` e aperte Enter.
- Sessões de agentes não são restauradas ao reabrir.
- No diff não dá para selecionar texto com o mouse.
- A memória ainda está acima da meta: 633 MB medidos com três projetos abertos, quase metade em
  fontes do sistema mapeadas. Detalhes no [ROADMAP](docs/ROADMAP.md).

## Créditos

Feita com [GPUI](https://github.com/zed-industries/zed), gpui-component, alacritty_terminal e
tree-sitter. A fonte JetBrainsMono Nerd Font segue a
[SIL Open Font License](crates/tupin-app/assets/fonts/OFL.txt). Projeto independente, sem vínculo
com Anthropic, OpenAI ou Spotify.

## Licença

[MIT](LICENSE). A fonte embutida mantém a licença própria, citada acima.
