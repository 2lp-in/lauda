# Busca global cobre as caixas que o índice tem (lauda#316)

## O defeito, como foi provado

A queixa original: `from:codeberg.org` devolve 0, embora as mensagens
existam e o motor de regras as encontre pelo remetente. A investigação
descartou as hipóteses rasas:

- O caminho de produção avalia `from:` por `contains` sobre o remetente
  completo normalizado (`structural_clause_matches`, desenho do #192) —
  correto para domínios com ponto.
- Uma reprodução local com indexação fresca (remetente
  `noreply@codeberg.org`) passa em todas as formas da consulta.

A causa está na **busca global** (caixa virtual `All` e seleção `in:`):
ela itera `present_indexed_mailboxes()`, que é a lista fixa
`INDEXED_MAILBOXES` — as 6 caixas padrão (INBOX, Sent, Archive, Trash,
Junk, Drafts). **Pasta customizada nenhuma entra na busca global**: as
mensagens da `Forjas/Codeberg` estão no índice (o motor de regras as lê
de lá), mas são invisíveis para qualquer busca global, com ou sem
`from:`. Os remetentes `@unifahe.edu.br` "funcionavam" porque as
mensagens deles estão na INBOX. O defeito é de cobertura de caixas, não
do filtro `from:`.

## Decisões

1. **O conjunto de caixas da busca global é o conjunto que o índice
   tem**: união das caixas padrão presentes com os nomes distintos de
   `indexed_documents` (consulta `DISTINCT mailbox` na store). É a regra
   do #315 aplicada ao escopo da busca: quem define o universo é o
   índice, não uma lista fixa no código.
2. A seleção `in:<caixa>` resolve contra o mesmo conjunto — `in:` de
   pasta customizada passa a funcionar; alvo fora do conjunto segue
   fora (resultado vazio, sem cair em outra caixa).
3. `present_indexed_mailboxes()` continua existindo para os demais
   chamadores (resolução de UID sem store, fatia de índice, envio), que
   têm semântica própria; a busca global ganha o próprio conjunto,
   derivado do índice. Sem store, o conjunto é o de hoje (as buscas por
   caixa já erram alto sem índice desde o #322; a global idem, por
   delegação).
4. **Fora de escopo**: como as pastas customizadas são *ingeridas*
   (o indexador contínuo e a anti-entropia iteram a lista fixa; as
   linhas das `Forjas/*` existem porque o motor de regras as moveu já
   indexadas). Essa pergunta é da auditoria do #315 e ganha registro
   próprio — este ticket é sobre **encontrar o que já está indexado**.

## Prova

Teste de integração: mensagem de `noreply@codeberg.org` indexada na
INBOX e movida para `Forjas/Codeberg` (o caminho exato da produção);
a busca global `from:codeberg.org` precisa devolvê-la (hoje: 0), e a
busca na caixa única segue devolvendo. Controle: `from:` de remetente
da INBOX continua achando na global.
