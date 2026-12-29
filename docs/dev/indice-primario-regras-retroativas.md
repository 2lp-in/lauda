# Prévia e aplicação retroativa lendo só do índice (lauda#314)

Complemento de `docs/dev/indice-primario-listagens.md` (#313) para o
motor de aplicação retroativa de regras (#222): a prévia e o job de
aplicação passam a coletar os envelopes da caixa numa única leitura do
índice, sem paginação sobre a listagem.

## O defeito

`collect_envelopes` (em `lauda-server/src/domain/rule_apply.rs`)
paginava `list_messages` em páginas de 500 até vir página curta. Antes
do #313, cada página revarria e reordenava o Maildir inteiro no disco:
na INBOX de produção (~67 mil mensagens), a prévia levou **155,9 s**
(medido em 2026-12-28) — 135 páginas × o custo integral da varredura.

Com o #313, a listagem já é servida do índice, mas a paginação
continua multiplicando chamadas, locks e reconstruções de envelope sem
nenhum ganho: a coleta quer a caixa inteira, sempre.

## Decisões

1. **Coleta em uma chamada só.** `collect_envelopes` chama
   `list_messages(username, mailbox, None, None)` uma única vez — que,
   depois do #313, é uma única consulta ao índice SQLite
   (`list_envelopes` sem `LIMIT`). A constante `PAGE_SIZE` e o laço de
   paginação deixam de existir.
2. **Nenhuma porta nova.** A porta de listagem pós-#313 já é a leitura
   do índice que a regra do #315 manda; criar uma porta paralela de
   "todos os envelopes" duplicaria o contrato sem mudar a fonte. O
   motor continua recebendo `Vec<MessageEnvelope>` e avaliando com o
   avaliador puro de `lauda_types::rule_apply`, sem nenhuma alteração
   de semântica: mesmos contadores por regra, mesmas regras não
   aplicáveis nomeadas, mesmo relatório do job.
3. **Aplicação sem regressão.** O job de aplicação usa a mesma coleta
   (uma vez, na abertura) e executa as ações mensagem a mensagem pelas
   operações existentes (`move_message`, `delete_message`,
   `mark_message_read`), com progresso e cancelamento como no #222.
   As escritas tocam o disco por natureza — a regra do #315 governa
   leitura e consulta, não mutação sobre mensagens definidas.
4. **Prova por contagem de chamadas.** A regressão se prova com um
   backend espião que conta as chamadas de `list_messages`: coletar
   uma caixa com mais de uma página antiga (501 mensagens) faz
   **exatamente uma** chamada e devolve todas. Os contadores da prévia
   sobre a mesma caixa de prova permanecem idênticos aos de antes.

## Fora de escopo

- Avaliação em fluxo (streaming) pra caixas gigantes: o desenho do
  #222 já materializa os envelopes em memória, e a escala atual
  (~67 mil) é confortável; mudar isso é outra frente, com decisão
  própria.
- O defeito do documento de busca esvaziado pelo `move_message`
  (#318): a aplicação retroativa move mensagens pelas operações
  existentes; a preservação do documento de busca é do #318.
- As demais linhas da tabela de auditoria do #315 (mapa UID→arquivo,
  rascunhos, resíduos de contatos, descoberta de pastas): tickets
  próprios quando priorizadas.
