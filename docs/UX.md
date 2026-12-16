# UX e interface

## Direção

Três referências, uma identidade:

- **VS Code** na estrutura: barra de atividades, abas, trilha do arquivo, busca no topo.
- **JetBrains** na superfície: painéis arredondados que flutuam sobre um fundo mais escuro, e
  cada projeto com sua cor e sua inicial.
- **LazyVim** dentro do arquivo e na barra de status: movimento, dashboard, which-key e lualine.

Uma cor de destaque por tema, texto antes de ícone decorativo. O lugar lúdico é o escritório.

## Layout

```
┌─ projetos: [loja-shopify ●2] [org-salesforce] [+] ───────── abrir arquivo ┐
├──┬───────────┬───────────────────────────────────┬────────────────────────┤
│  │ Explorer  │ abas                              │ Agent Studio           │
│  │ Busca     │                                   │  cena em pixel art     │
│  │ Git       │ editor                            │  sessões               │
│  │ Tarefas   │                                   │  plano / conversa      │
│  │           ├───────────────────────────────────┤  aprovações            │
│  │           │ terminal                          │  prompt                │
├──┴───────────┴───────────────────────────────────┴────────────────────────┤
│ NORMAL  main ↑1             Ln 12, Col 4   TypeScript   Vim on  IA off  tema│
└────────────────────────────────────────────────────────────────────────────┘
```

A aba do projeto mostra quantos agentes estão ativos e avisa quando algum espera você,
mesmo que você esteja em outro projeto.

## Atalhos

| Ação | Atalho | Leader (Vim ligado) |
| --- | --- | --- |
| Abrir arquivo | `Ctrl+P` | `Espaço f f` |
| Paleta de comandos | `Ctrl+Shift+P` | `Espaço :` |
| Buscar no projeto | `Ctrl+Shift+F` | `Espaço s g` |
| Explorer | `Ctrl+B` | `Espaço e` |
| Terminal | `` Ctrl+` `` | `Espaço t p` |
| Controle de versão | `Ctrl+Shift+G` | `Espaço g g` |
| Tarefas do projeto | `Ctrl+Shift+T` | `Espaço t t` |
| Escritório dos agentes | `Ctrl+Shift+O` | `Espaço a o` |
| Música | `Ctrl+Shift+M` | `Espaço m` |
| Tocar/pausar, próxima, anterior | `Ctrl+Alt+P`, `Ctrl+Alt+.`, `Ctrl+Alt+,` | – |
| Configurações | `Ctrl+,` | `Espaço u s` |
| Agent Studio | `Ctrl+Shift+A` | `Espaço a a` |
| Novo agente | `Ctrl+Shift+N` | `Espaço a n` |
| Salvar | `Ctrl+S` | `Espaço w` |
| Fechar aba | `Ctrl+W` | `Espaço b d` |
| Próxima aba / anterior | `Ctrl+Tab` / `Ctrl+Shift+Tab` | `Shift+L` / `Shift+H` |
| Próximo projeto | `Ctrl+Alt+→` | `Espaço p n` |
| Trocar tema | – | `Espaço u c` |
| Liga/desliga Vim | `Ctrl+Alt+V` | `Espaço u v` |

No `Ctrl+P`, digitar um nome que não existe e apertar Enter cria o arquivo. Com o terminal em
foco, `Ctrl`+letra vai para o shell; os atalhos com `Ctrl+Shift` continuam valendo.

Ao apertar `Espaço` no modo normal, um painel no estilo which-key lista o que vem a seguir.

## Movimento no arquivo

| Efeito | Quando | Opção em `[editor]` |
| --- | --- | --- |
| Rolagem suave | o cursor salta para fora da tela, `Ctrl+D`, `G`, ir para definição | `smooth_scroll` |
| Rastro do cursor | o cursor pula mais de um caractere | `smear_cursor` |
| Bloco atual | a guia do trecho em volta do cursor acende e cresce | `indent_scope` |
| Clarão | o texto copiado com `y` pisca | – |

`ui.animations = false` desliga todo o movimento. Com quebra automática de linha ligada, a
rolagem suave só vale para `Ctrl+D`, `Ctrl+U`, `Ctrl+F` e `Ctrl+B`. Nada é redesenhado quando
tudo está parado.

## Diff

Clicar num arquivo do Controle de versão abre a comparação com o último commit: duas colunas ou
uma, realce de sintaxe, destaque das palavras trocadas, trechos iguais dobrados e uma régua à
direita com todas as mudanças. Em área estreita vira uma coluna sozinho.

| Tecla | Ação |
| --- | --- |
| `n` / `Shift+N` (ou `F7`) | próxima mudança / anterior |
| `v` | lado a lado ou unificado |
| `s` | preparar ou retirar do commit |
| `y` ou `Ctrl+C` | copiar a mudança atual |
| `Enter` ou duplo clique | abrir o arquivo naquela linha |

Não dá para selecionar texto com o mouse no diff; use `y` ou abra o arquivo.

## Temas

Tupi Noite (padrão), Tokyo Night, Catppuccin Mocha, Catppuccin Latte, Gruvbox,
Kanagawa, Rosé Pine, Nord e Everforest. A troca é imediata e vale para editor,
terminal, interface e personagens.

## Música

A aba de música controla o Spotify aberto no computador: capa, vinil girando, posição, volume,
aleatório e repetição. Na aba, `Espaço` toca ou pausa e `←` `→` andam 5 segundos. A barra de
status tem uma versão compacta.

A conexão é pelo D-Bus (MPRIS), sem login nem chave, e por isso só existe no Linux. A única
chamada de rede é para baixar a capa do CDN do Spotify, com a aba aberta. A onda de progresso é
um desenho fixo por faixa, não uma análise do áudio.

## Acessibilidade

`animations = false` congela a cena e desliga o movimento da interface. O estado de cada agente também aparece em texto,
nunca só por cor ou gesto.
