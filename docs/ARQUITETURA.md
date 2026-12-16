# Arquitetura

## Crates

```
crates/
├── tupin-core   lógica sem interface: config, temas, Vim, agentes, git, LSP, projetos
└── tupin-app    janela e componentes (GPUI); binário `tupin`
```

`tupin-core` não conhece a interface. É o que permite testar Vim e protocolos de
agentes em milissegundos, sem abrir janela.

## Decisões

**GPUI + gpui-component** (o framework do Zed). Foi escolhido porque:

| Opção | Por que não |
| --- | --- |
| Tauri / Electron | webview: é o peso que queremos evitar |
| egui | sem shaping de texto completo, logo sem ligatures |
| iced | tem shaping, mas o editor de código teria que ser escrito do zero |
| **GPUI** | GPU, ligatures, Linux/Windows/macOS, editor com tree-sitter e ganchos de LSP |

Custo aceito: exige Rust ≥ 1.95 e o primeiro build é demorado.

**CLIs oficiais em vez de API direta.** A IDE conversa com `claude` e `codex` por
stdio/JSON. Assim reaproveita login, assinatura, MCP, skills e `CLAUDE.md`/`AGENTS.md`
do usuário, e não guarda credenciais.

**alacritty_terminal** para o terminal: emulação completa e já testada, com PTY em
Linux, macOS e Windows.

## Concorrência

- A thread de UI nunca espera I/O.
- Cada agente, terminal e servidor LSP tem uma thread de leitura que envia eventos por
  canal; uma task da UI consome e atualiza a entidade correspondente.
- Busca, git e leitura de diretórios rodam no executor de background.
- Fechar a sessão ou a IDE encerra o processo filho.

## Fluxo de um evento de agente

```
claude (stdout JSONL) → parser → AgentEvent → Session::apply → estado dos atores
                                                              ├→ conversa
                                                              └→ Agent Studio (pixels)
```

`AgentEvent` é comum a todos os provedores. Um novo provedor é um novo parser.

## Portabilidade

Nada específico de Linux fica fora de `cfg`. Caminhos usam `dirs`, e o atalho
primário é `secondary-` (Ctrl no Linux/Windows, Cmd no macOS).
