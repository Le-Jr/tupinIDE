# Produto

## Problema

O VS Code pesa, e pesa mais a cada projeto aberto: cada janela é outro Electron com
seu próprio host de extensões. Os agentes de IA vivem em terminais separados, onde é
difícil ver o código, o plano e o que cada subagente faz ao mesmo tempo.

## Para quem

Desenvolvedor que alterna entre Salesforce, WordPress, Shopify e web no mesmo dia,
gosta da velocidade do Neovim/LazyVim e usa Claude Code e Codex diariamente.

## Princípios

1. **Leveza é requisito.** Nada roda sem estar em uso: LSP, terminal e agentes só
   iniciam sob demanda. Sem animação visível, a janela não redesenha.
2. **O agente é cidadão de primeira classe**, não uma barra lateral de chat.
3. **Você decide.** Plano e comandos sensíveis passam por aprovação.
4. **Nada é obrigatório.** Todo recurso de assistência tem um interruptor.
5. **A animação diz a verdade.** Cada gesto do personagem vem de um evento real.

## Requisitos

| # | Requisito |
| --- | --- |
| R1 | Editor com syntax highlight, abas, busca, folding e ligatures |
| R2 | JetBrainsMono Nerd Font embutida e padrão |
| R3 | Vários projetos na mesma janela |
| R4 | Claude e GPT: planejar, aprovar, executar |
| R5 | Várias sessões de IA simultâneas, em projetos diferentes |
| R6 | Visualização animada em pixel art de agentes e subagentes |
| R7 | Vim desligável |
| R8 | Autocomplete desligável |
| R9 | Completion por IA (ghost text) desligável |
| R10 | Temas inspirados no ecossistema Neovim |
| R11 | Terminal integrado |
| R12 | Detecção e comandos de Salesforce, WordPress, Shopify e web |
| R13 | Linux primeiro; Windows e macOS depois, sem reescrever |

## Metas

São metas, a medir a cada versão; os valores medidos ficam no [ROADMAP](ROADMAP.md).

| Métrica | Meta |
| --- | --- |
| Memória com um projeto, sem LSP | < 250 MB |
| Abertura até a janela aparecer | < 500 ms |
| CPU parado | ~0% |

## Fora do escopo

Marketplace de extensões do VS Code, debugger próprio na v0.x, colaboração em tempo real.
