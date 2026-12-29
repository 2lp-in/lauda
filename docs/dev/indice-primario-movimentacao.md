# Mover mensagem preservando o documento de busca (#318)

## O defeito

`MaildirBackend::move_message` (`lauda-server/src/adapters/maildir.rs`) move o
arquivo no Maildir e regrava o documento do destino **com a carga de busca
vazia**: `term_frequencies` vazio, `doc_len` 0 e `segment_embeddings` vazio.
A mensagem movida some da busca BM25 e da busca semântica até uma reindexação
completa que nada garante. Quem move é caminho quente: arrastar pra lixeira
(`delete_message` delega pra `move_message` fora da lixeira) e o motor de
regras retroativas (#222) usam a mesma função.

## Decisões

1. **A transferência da carga é do repositório (store), numa transação só.**
   Novo método `SqliteIndexStore::move_document(src_mailbox, src_uid, dest,
   has_autocrypt) -> Result<bool>`:
   - lê a linha de origem (`terms_json`, `embeddings_blob`, `doc_len`);
   - grava a linha do destino com o **envelope** do `IndexedDoc` passado
     (assunto, remetente, data, flags, anexos, destinatários — frescos do
     arquivo, como hoje) e a **carga** (termos, `doc_len`, embeddings) da
     origem;
   - copia as linhas do `inverted_index` da origem pro destino e apaga as da
     origem, na mesma transação;
   - ajusta o índice vetorial em RAM: remove o uid da caixa de origem e
     insere o vetor representativo na caixa de destino, sob as mesmas regras
     de teto do `save_document_full`;
   - devolve `true` quando havia documento de origem (carga transferida) e
     `false` quando não havia.

2. **Sem documento de origem, o comportamento é o de hoje.** Mensagem ainda
   não indexada: grava-se o envelope com a carga vazia, como hoje, e a
   ingestão/antientropia completa o documento depois. Nada muda nesse caminho.

3. **`move_message` chama `move_document` no lugar do par
   `remove_document` + `save_document_full`.** Os metadados de thread e de
   criptografia continuam gravados pelas chamadas existentes
   (`save_thread_metadata`, `save_crypto_metadata`), intocados. Se a leitura
   ou o parse do arquivo movido falhar (borda: arquivo corrompido), mantém-se
   o comportamento atual: o documento de origem é removido e nada é gravado
   no destino.

4. **Sem porta nova e sem mudança de API.** A correção é interna ao
   adaptador de índice e ao chamador em `maildir.rs`.

## Prova

- Teste de integração: mensagem ingerida com termo distintivo no corpo;
  depois de movida, a busca BM25 a encontra na caixa de destino e não a
  encontra mais na origem.
- Teste do repositório: documento com embeddings sintéticos; depois de
  `move_document`, a carga decodificada no destino é idêntica à da origem
  (termos, `doc_len` e embeddings), e a origem não tem mais documento.
- Regressão: mover mensagem sem documento de origem segue gravando o
  envelope no destino (comportamento atual preservado).

## Fora de escopo

- Os 25 itens pendentes de indexação (#305) e os timeouts da fila de
  embeddings (#306): defeitos vizinhos, ciclos próprios.
- O mapa UID→arquivo (#321) e o fallback sem índice (#322): instâncias
  seguintes da regra do #315.
