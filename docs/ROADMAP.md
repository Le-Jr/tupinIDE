# Roadmap

Situação da versão 0.1. "Testado" quer dizer coberto por teste automatizado.

## Pronto e testado

- Vim: motions, operadores, visual, registros, busca, `:w :q :e`, desfazer.
- Janela dirigida por teclado: abrir, criar, editar, salvar, fechar com alteração pendente,
  trocar de projeto, pré-visualizar tema, desenhar todos os painéis nos 9 temas.
- Arquivos: CRLF preservado, recusa de binários, aviso quando o arquivo mudou no disco.
- Agentes: planejar, aprovar e construir, com Claude e Codex reais e com um CLI simulado.
- Detecção de projeto e tarefas de Salesforce, WordPress, Shopify e Node.
- Escritório: ninguém atravessa mesas, subagentes saem ao terminar, janela abre uma só vez.
- Spotify: leitura do estado e da capa, com o app real.
- Diff: blocos, palavras, dobras, uma e duas colunas, preparar para o commit.
- Rolagem suave: termina sempre com o cursor à vista.
- Git: estado, preparar, commit e marcas por linha.

## Implementado, sem teste automatizado

- Controles do Spotify (tocar, trocar, volume, posição): escritos, não acionados nos testes.
- Terminal integrado (só a codificação de teclas tem teste).
- LSP com servidores reais: autocomplete, hover, definição, diagnósticos e formatação.
- Completion por IA contra um servidor real.
- Subagentes do Codex: o formato dos eventos não foi confirmado com uma execução real.
- Seletor nativo de pastas e restauração da sessão anterior.

## Limitações conhecidas

- No Vim, uma mudança seguida de digitação (`cw`, por exemplo) desfaz em dois passos.
- O Codex não pede autorização por comando no Build; o limite é o sandbox.
- Conversas de agentes não são restauradas ao reabrir a IDE.
- O explorer não renomeia nem apaga arquivos.
- O git não faz push, pull nem troca de branch pela interface; use o terminal.
- O binário tem cerca de 110 MB, em boa parte pelas gramáticas de syntax highlight.

## Métricas

| Métrica | Meta | Medido |
| --- | --- | --- |
| Memória com um projeto, sem LSP | < 250 MB | não medido nessa condição |
| Abertura até a janela aparecer | < 500 ms | não medido |
| CPU parado | ~0% | ~0,1% de um núcleo, em 10 s |

Memória em 2026-12-16, Arch Linux, NVIDIA, três projetos e terminal abertos: 633 MB de RSS,
fora os 207 MB do servidor de Apex (processo separado).

| Origem | MB |
| --- | --- |
| Fontes do sistema mapeadas (2.388 arquivos) | 301 |
| Driver de vídeo | 147 |
| Memória própria (heap e anônima) | 123 |
| Binário e outras bibliotecas | 42 |

As fontes são cache de disco, que o sistema pode recuperar, mas contam no RSS.

O escritório em janela cheia custa 0,8 ms de CPU por quadro, cerca de 1,2% de um núcleo, fora
o desenho da janela pela GPU.

## Próximos passos

1. Não mapear todas as fontes do sistema ao abrir; medir a abertura e revisar a aparência.
2. Renomear, apagar e criar pastas no explorer.
3. Restaurar sessões de agentes.
4. Split de editor e busca com substituição no projeto.
5. Compilar e testar no Windows e no macOS.
