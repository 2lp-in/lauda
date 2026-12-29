# Listagens servidas do índice — /mailboxes e /messages (lauda#313)

Primeira instância executável da regra do lauda#315 (o índice é a fonte
primária de leitura; o disco só é tocado pelo processador de entrada e pela
exibição da mensagem definida). Este ciclo cobre `list_mailboxes` (contadores)
e `list_messages` (envelopes), incluindo a caixa virtual `All`.

## Estado atual (provado no código)

- `list_mailboxes` chama `count_messages_in` por caixa: `read_dir` de
  `cur`+`new` iterando **todos** os arquivos e parseando flags de cada nome.
  Na INBOX de produção (~67 mil), cada `GET /mailboxes` é uma varredura.
- `list_messages` lê o diretório inteiro da caixa, faz `metadata()` por
  arquivo, ordena tudo em memória e só então lê a página pedida — `limit`
  não poupa a varredura. A caixa `All` repete isso por caixa real, sem
  limite, e ordena o conjunto no fim.
- O índice SQLite (`indexed_documents`) já guarda, por documento: mailbox,
  uid, subject, sender, date, is_read, is_flagged, has_attachments,
  recipients_to, recipients_cc, message_id, in_reply_to, references_json,
  thread_id, has_autocrypt. É a mesma fonte que a busca já usa.

## Decisões

1. **Contadores do índice.** `list_mailboxes` obtém `total` e `não lidas`
   de `indexed_documents` (`COUNT(*)`, `SUM(is_read = 0)`) por caixa. A
   enumeração das caixas (fixas presentes + customizadas) não muda neste
   ciclo — muda a fonte dos contadores. A caixa `All` continua a soma das
   caixas listadas. Caixa presente sem documentos indexados reporta 0.

2. **Envelopes do índice.** Nova consulta no `SqliteIndexStore`:
   `list_envelopes(mailbox, limit, offset)` devolvendo as linhas de
   `indexed_documents` na ordem do contrato (item 3), e
   `list_envelopes_all(mailboxes, limit, offset)` para a caixa virtual,
   ordenando o conjunto por `date DESC, uid DESC, mailbox ASC` — a mesma
   ordenação que o caminho de disco fazia em memória. O `MessageEnvelope`
   é montado da linha do índice, sem tocar o disco:
   - `thread_id`: o da coluna; se `NULL`, recalculado pela função pura
     `resolve_thread_id` a partir de message_id/in_reply_to/references/
     subject/sender (os mesmos insumos do caminho atual).
   - `to`/`cc`: das colunas recipients_to/cc, com a mesma conversão que o
     caminho da busca já usa (string vazia → `None`).
   - `crypto_meta`: reconstruído dos sinais indexados (item 4); `None`
     quando nenhum sinal existe — o mesmo critério do extrator de
     cabeçalhos atual.
   - `mailbox`: `None` na listagem de uma caixa; a caixa de origem na
     listagem do `All`.

3. **Ordenação: `mtime DESC` morre; vale `uid DESC`.** A coluna `mtime`
   do índice é vestigial: todos os pontos de escrita chamam
   `save_document_full` com `mtime = 0`. Ordenar por ela poria documentos
   antigos à frente de novos assim que algum caminho gravasse o valor
   real. O contrato novo é `ORDER BY uid DESC` (ordem de chegada; é a
   ordenação que `get_recent_slice` já usa). Empates não existem: uid é
   único por caixa.

4. **Crypto entra no índice.** O envelope de listagem carrega
   `crypto_meta` (is_encrypted, signature_status, has_autocrypt), e o
   índice só guardava `has_autocrypt`. Sem isto, a listagem perderia em
   silêncio o estado de criptografia/assinatura dos cabeçalhos
   `X-Ishcondidim-*`. Extensão:
   - Colunas novas em `indexed_documents`: `crypto_encrypted INTEGER`
     e `crypto_signature TEXT`, ambas `NULL` até preenchidas (padrão
     ALTER das colunas de threading).
   - Escrita por `save_crypto_metadata(mailbox, uid, meta)`, chamada
     pelos caminhos de ingestão que já parseiam cabeçalhos (indexador
     semântico, sync bulk, move) — família do processador de entrada.
   - `backfill_crypto_once` na subida, nos moldes do
     `backfill_autocrypt_once` (flag em `index_meta`, lê cabeçalhos dos
     documentos com as colunas `NULL` via mapa de UIDs): a base de
     produção se completa sem varredura por pedido.

5. **Flags reparadas na reconciliação.** A antientropia
   (`reconcile_mailbox` + `sync_all_mailboxes_once`) passa a reparar
   `is_read`/`is_flagged` dos documentos existentes a partir das flags
   dos nomes de arquivo, além de incluir/remover por UID. Motivo:
   `move_message` grava o documento de destino com `is_read = true`,
   `is_flagged = false` fixos — a base real já carrega milhares de
   documentos movidos (varreduras retroativas) com flags divergentes do
   disco; sem o reparo, os contadores do índice nasceriam errados.
   Pelo mesmo motivo, `move_message` passa a gravar as flags reais da
   origem e o `has_attachments` pelo mesmo heurístico da listagem.
   E `mark_message_flagged` passa a atualizar o índice
   (`update_flagged_flag`, espelho de `update_read_flag`) — hoje ele
   renomeia o arquivo e o índice nunca fica sabendo.

6. **Sem índice, erro alto — nunca varredura silenciosa.** Se
   `sqlite_index` for `None` (a abertura do banco falhou), `list_mailboxes`
   e `list_messages` devolvem `BackendError::Internal` nomeando o índice
   indisponível. É a guarda 2 do #315: índice ausente é erro ou modo de
   reconstrução pelo processador de entrada, nunca degradação para
   varredura por pedido. (Na prática `MaildirBackend::new` abre o índice
   ao lado do Maildir; `None` é falha de abertura, não estado normal.)

7. **Testes ingerem antes de listar.** Os testes que escrevem arquivos
   no Maildir temporário e listam passam a chamar a ingestão
   (`sync_all_mailboxes_once` e a sincronização por caixa quando a
   fixture usa caixa fora da lista fixa) antes das listagens. Nenhum
   comportamento especial de teste dentro do código de produção.

## Fora deste ciclo

- `list_drafts`, `scan_contacts_box`, descoberta de pastas por disco e o
  mapa UID→arquivo fora do índice: violações irmãs do #315, tickets
  próprios quando priorizados.
- O documento esvaziado por `move_message` (termos/embeddings zerados no
  destino, que a busca perde) é defeito da busca, não da listagem —
  registrado no fechamento deste ciclo para ticket próprio.
- A prévia/aplicação retroativa de regras (#314) continua lendo pela
  listagem neste ciclo; o ciclo do #314 a desvia para o índice direto.

## Aceite

- Latência de `/mailboxes` e `/messages` independente do tamanho da
  caixa (medição por teste com caixa grande sintética: tempo da
  listagem não cresce com o total fora da página).
- Contadores e envelopes conferem com o disco numa caixa de prova
  (incluindo flags reparadas de mensagens movidas).
- Suíte verde; ciclo GOST completo.
