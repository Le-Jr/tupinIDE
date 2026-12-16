# Agentes

## Ciclo

1. **Plan** – você descreve a tarefa; o agente só lê o projeto.
2. **Revisão** – o plano aparece na IDE. Você aprova ou pede mudanças em texto.
3. **Build** – o agente edita arquivos; comandos pedem autorização.
4. **Pronto** – a sessão segue aberta para novas mensagens.

Também é possível começar direto em Build.

## Claude

Processo persistente, um por sessão:

```
claude -p --input-format stream-json --output-format stream-json --verbose
       --include-partial-messages --forward-subagent-text
       --permission-prompt-tool stdio --permission-mode plan|acceptEdits
```

Verificado com a versão 2.1.348:

- O plano chega como `control_request` / `can_use_tool` da ferramenta `ExitPlanMode`,
  com o texto em `input.plan`.
- Aprovar é responder `behavior: allow` com `updatedPermissions: setMode acceptEdits`;
  a mesma sessão passa para build sem perder contexto.
- Pedir mudanças é responder `behavior: deny` com o texto em `message`.
- Comandos chegam pelo mesmo canal e aparecem como pedido de autorização.
- Eventos de subagentes trazem `parent_tool_use_id`, que liga cada evento ao seu ator.

## GPT (Codex)

Um processo por turno: `codex exec --json`, continuado com `codex exec resume <id>`.

- Plan usa `sandbox_mode = read-only`; Build usa `workspace-write`.
- `codex exec` não oferece canal de aprovação: no Build, o limite é o sandbox, e não há
  pedido de autorização por comando. A IDE deixa isso visível na sessão.

## O escritório

Um só escritório em pixel art reúne os agentes de todos os projetos. Ele aparece de dois jeitos:

- **Janela própria** (`Ctrl+Shift+O`): tudo à vista, com a lista de quem está lá embaixo.
- **Topo do painel Agentes**: a câmera segue a sessão atual e quem estiver pedindo você.

Cada agente ganha nome, rosto, roupa e acessórios a partir do seu id, e uma mesa com plaquinha.
Subagentes entram pela porta e vão embora quando terminam.

| Evento real | Personagem |
| --- | --- |
| pensando | à mesa, mão no queixo, balão de reticências |
| Edit / Write | digita; o monitor mostra código |
| Bash / comando | digita; o monitor vira terminal e os servidores aceleram |
| Read / Grep / Glob | lê à mesa; se demorar, vai à estante |
| WebSearch / WebFetch | página no monitor; se demorar, vai ao globo |
| delegou para subagente | acena, com balão de pessoas |
| precisa de aprovação | levanta, fica ao lado da mesa e acena com `!` |
| erro | mãos na cabeça, nuvem de chuva e tela vermelha |
| terminou | confete; depois sofá ou café |
| música tocando no Spotify | quem está de folga dança perto da vitrola |

A hora, o céu e a luz seguem o relógio do computador. Capivara, gato, fogo e vapor são só
decoração. Clicar num personagem mostra o que ele faz e filtra a conversa; clicar na capivara
faz carinho.

O quadro é composto em 420×236 pixels, a 16 quadros por segundo, e custa cerca de 0,8 ms.
A janela própria anima enquanto estiver aberta; o painel, só quando algum agente se mexe.

## Segurança

- A IDE nunca usa `bypassPermissions` nem `danger-full-access`.
- Nenhuma aprovação é automática.
- Deploys nunca são disparados sozinhos: o comando é colocado no terminal, e quem
  aperta Enter é você.
