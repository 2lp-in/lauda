# Navegação do cliente: casca de seções (lauda#229)

Spec permanente da arquitetura de navegação do cliente Lauda (web e Android),
a partir do desenho aprovado pela Lumen em 2026-12-17 (ticket #229,
comentário 17369). Este documento é a referência; o ticket guarda a conversa.

## O problema que isto resolve

Até aqui o cliente tinha **uma** variável global de tela (`Screen`): navegar
trocava a tela e desmontava a anterior, junto com o estado dela (posição da
lista, paginação, seleção, contexto). É a raiz da classe do bug #220 e o
contrário da regra nº 1 do desenho: **cada seção mantém sua própria pilha de
navegação e seu estado**.

## Arquitetura

### Seções

Cinco seções, nesta ordem, com a tela de abertura em Correio:

| Ordem | Seção | Tela raiz | Observação |
|---|---|---|---|
| 1 | Correio | `Inbox` | pilha: Inbox → MessageDetail / Compose / Rules |
| 2 | Chat | `Cochicho` | o componente real do #269, já na main quando o ciclo mergeou (a tela de espera `ChatHome` que o ciclo desenhou saiu na resolução do merge) |
| 3 | Agenda | `Calendar` | |
| 4 | Contatos | `Contacts` | |
| 5 | Configurações | `Settings` | conta/servidor, sincronização, sobre/versões |

Login fica **fora** da casca: sem sessão, o app mostra só o login; ao sair da
conta, a navegação volta ao estado inicial.

### Estado de navegação (domínio puro)

`domain/navigation.rs` guarda a máquina de estados, sem UI:

- `NavState`: seção ativa + uma pilha (`Vec<Screen>`) por seção. A pilha
  nunca está vazia: o fundo é sempre a tela raiz da seção.
- `switch_section(s)`: só muda a seção ativa; **nenhuma pilha é tocada**.
- `push(screen)`: empilha na seção ativa. Tela que não pertence à seção
  ativa é recusada (erro de programação, não de usuária).
- `pop()`: desempilha a seção ativa; na raiz, não faz nada (o "voltar" na
  raiz é do sistema, não do app).
- Tocar de novo na aba da seção já ativa desempilha até a raiz
  (padrão de mensageiros; é o gesto de "começa de novo nesta seção").
- `reset()`: volta tudo ao estado inicial (logout).

A usuária nunca perde trabalho por trocar de aba: rascunho de composição,
mensagem aberta, busca e página da lista vivem na pilha e no estado da seção,
não na tela montada.

### Estado de tela que sai das vistas

O que era estado local de componente e importa pra continuidade sai da vista
e mora na raiz, ao lado do `NavState`:

- Correio: página da lista, conjunto de seleção e posição de rolagem da
  lista de mensagens (`InboxUiState`). A rolagem é salva ao rolar e
  restaurada ao remontar a lista — é o conserto estrutural do #220.
- As coleções (caixas, mensagens, mensagem ativa, busca) já viviam na raiz e
  continuam lá.

### Barra de abas e selos

- Celular: barra inferior, zona do polegar. Desktop (≥820px): a mesma barra
  vira lateral esquerda. Um desenho só, duas posturas.
- Selo de não lidas **por seção**, sem soma global: neste ciclo só o Correio
  tem fonte (soma de `unread` das caixas); as demais seções carregam `None`
  até existir fonte própria (chat, agenda) — selo ausente, nunca zero falso.

### Voltar e atalhos

- O botão/gesto voltar do sistema e o `Esc` desempilham a seção ativa; na
  raiz da seção, o app declara que não pode voltar (o sistema decide).
- Atalhos existentes preservados: `c` empilha Compose na seção Correio
  (trazendo o Correio pra frente se outra seção estiver ativa), `/` foca a
  busca do Correio.

## Fora deste ciclo (continua no #229)

- Desktop em dois painéis (lista/detalhe lado a lado) dentro das seções.
- Gestos na lista (deslizar pra arquivar/lixeira).
- O Cochicho em si (componente e transporte): frente própria já em execução;
  aqui ele ganha a casa — a aba e a pilha da seção Chat, com a raiz sendo a
  tela dele.
- Edição do método de login pela aba Configurações: a leitura/escrita vive
  hoje na API com guarda de token de serviço (#219); a aba mostra conta,
  servidor, sincronização e versões. Gestão pelo app pede decisão de API
  própria.
- FAB de evento novo na Agenda (a Agenda já tem o Quick-Add; o FAB entra com
  o ciclo de gestos/dois painéis).
