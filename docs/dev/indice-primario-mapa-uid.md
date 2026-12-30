# Índice primário — mapa UID→arquivo servido do índice (lauda#321)

Instância da regra do lauda#315 (o índice é a fonte primária de leitura; o
disco só é tocado pelo processador de entrada e pela exibição da mensagem
definida). Depois do #313/#314/#318, restavam dois caminhos de **consulta**
que ainda liam o mapa UID→arquivo do disco a cada chamada:

1. `search_messages_single_box` (adapters/maildir.rs): com o índice ativo,
   chamava `load_uid_maps(dir)` só para montar o conjunto de UIDs ativos e o
   `total_count` do estado de sincronização — uma varredura de diretório
   (via cache) por busca.
2. `resolve_unique_box_for_uid`: para resolver em qual caixa um UID mora
   (caixa virtual `All` em `get_message`, leitura, flag, mover e apagar),
   varria os mapas de **todas** as caixas a cada chamada.

## Decisões

1. **O índice guarda o inventário de arquivos.** Nova tabela
   `maildir_files(mailbox, uid, file_prefix)` no SQLite, chave
   `(mailbox, uid)`: o inventário de arquivos como o processador de entrada
   o viu por último. É ele quem alimenta as duas consultas — nunca o disco.
2. **Quem escreve é o processador de entrada.** O inventário é substituído
   (transação única por caixa) nos dois pontos que já enumeram a caixa
   sabendo o nome dela: `reconcile_and_index_mailbox` e
   `sync_all_mailboxes_once`. Nenhum caminho de consulta escreve inventário.
3. **A busca lê o total do inventário.** `total_count` do estado de
   sincronização passa a ser `file_count(mailbox)` da loja; a semântica não
   muda (pendentes = arquivos conhecidos − documentos indexados, os dois
   lados agora dentro do índice). Sem fallback silencioso: caixa ainda não
   inventariada lê total 0 até a primeira passada da anti-entropia, que roda
   na subida do servidor.
4. **A resolução UID→caixa lê o índice.** Com loja presente,
   `resolve_unique_box_for_uid` usa `boxes_with_uid(uid)` da loja, com a
   mesma semântica (0 = não encontrada, 1 = a caixa, >1 = conflito nomeado).
   Sem loja (implantação sem índice), mantém-se o caminho atual por mapas
   de disco — esta decisão não muda o comportamento sem índice; o fallback
   de busca sem índice é o lauda#322.
5. **A exibição não muda.** `find_message_file` segue resolvendo o arquivo
   da mensagem definida na hora de exibi-la — é o papel permitido do disco.
   Os mapas de disco continuam existindo para ingestão e mutações, que são
   os papéis deles.

## Prova

- Teste de integração: ingerida uma caixa, os arquivos são removidos do
  disco (e o cache de diretório esvaziado); a busca responde os mesmos
  envelopes e o mesmo estado de sincronização, servidos só do índice — no
  código anterior o total desabava para 0.
- Teste da loja: inventário substituído reflete adições e remoções;
  `boxes_with_uid` devolve 0/1/N caixas conforme o inventário.
