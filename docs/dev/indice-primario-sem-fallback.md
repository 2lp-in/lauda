# Busca sem fallback: índice ausente é erro alto (lauda#322)

Instância da regra do #315 (índice primário), guarda 2: **sem fallback
silencioso**. Fecha o último caminho de leitura que degradava pra
varredura de disco.

## O defeito

`search_messages_single_box`, quando o backend está sem o store SQLite
(`sqlite_index: None` — a abertura do `.lauda_index.db` falhou na
construção), cai num ramo de reserva que:

1. lista as mensagens varrendo o Maildir (`list_messages`),
2. lê cada mensagem do disco e monta um índice em memória na hora,
3. responde a busca como se nada estivesse errado.

É a degradação silenciosa que a regra proíbe: o sintoma (índice quebrado)
some e o custo (varredura por pedido) fica. As listagens já tratam a
ausência do índice como erro alto desde o #313; a busca era a exceção.

**Achado da prova (ph4)**: desde o #313, o ramo de reserva está
*comportamentalmente* morto — o primeiro passo dele é `list_messages`,
que já erra alto sem índice ("índice indisponível: listagem de mensagens
exige o índice SQLite"). Mas o código continua lá, armado: qualquer
mudança futura que devolva uma listagem de disco legítima a outro
chamador revive a varredura por pedido sem ninguém perceber, e o erro
que a busca devolve hoje nem é dela — é o da listagem. Por isso a prova
exige o erro **da própria busca** ("índice indisponível: busca exige o
índice SQLite"), e a correção apaga o ramo em vez de confiar na morte
por tabela.

## Decisões

1. **O ramo de reserva morre.** Sem store, `search_messages_single_box`
   devolve `BackendError::Internal` com mensagem nomeada —
   "índice indisponível: busca exige o índice SQLite" — na mesma família
   das mensagens do #313 (`list_mailboxes`, `list_messages`).
2. **A busca global herda**: `search_messages` (caixa `All` e filtro
   `in:`) delega por caixa a `search_messages_single_box`, então o erro
   sobe igual, sem ramo próprio.
3. **Com o índice íntegro, nada muda**: mesmos resultados, mesmo status
   de sincronização, mesmos limites.
4. **Fora de escopo**: `get_index_slice` sem store devolve lista vazia
   (não varre disco; é acessório do índice, fica pra auditoria do #315);
   o fallback de contatos sem índice (`scan_contacts_box`) é outro item
   da auditoria, com ticket próprio quando priorizado. Ingestão e
   exibição da mensagem definida não mudam.

## Prova

Teste de integração com o índice sabotado na construção: um diretório
no lugar do arquivo `.lauda_index.db` faz a abertura falhar e o backend
nasce sem store, com mensagens reais na caixa.

- busca (caixa única e `All`, consulta vazia e com termo) devolve o erro
  nomeado — e não resultado nenhum, o que prova que nenhuma listagem de
  disco aconteceu (pelo caminho velho, a busca responderia com as
  mensagens da caixa);
- controle: o mesmo cenário com o índice íntegro encontra as mensagens.
