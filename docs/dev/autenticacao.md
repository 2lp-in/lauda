# Autenticação de pessoas no Lauda

Como o Lauda autentica pessoas (login web/app e Basic do CardDAV/CalDAV),
quais métodos existem e como a instância escolhe entre eles. Ticket #219,
com a emenda da Lumen de 2026-12-24 registrada no ticket.

## Princípio

Autenticação externa é **opcional, sempre**. Nenhum método externo é
obrigatório: a instância nasce e funciona sozinha com a base local, e liga
um método externo se a operação quiser. Quem escolhe o método é a
**configuração da instância**, nunca o código — trocar de método não exige
recompilar nem reimplantar.

Tokens de serviço (`lauda_svc_…`) não são senha de pessoa: seguem
inalterados, com escopos e revogação próprios, e continuam **recusados no
DAV** (403 nomeado), como hoje.

## Métodos

Exatamente um método fica ativo por vez para pessoas:

| Método   | Como valida                                                        | Senha no Lauda |
|----------|--------------------------------------------------------------------|----------------|
| `local`  | Mapa de usuárias da própria instância (`LAUDA_BASIC_USERS`)        | Sim, no mapa   |
| `imap`   | Login no servidor IMAP configurado e/ou AUTH no SMTP configurado   | Não            |
| `ldap`   | Bind simples no diretório LDAP configurado                         | Não            |

- **local** — o comportamento histórico do Lauda, promovido a método de
  primeira classe. É o padrão quando nada é configurado (falha fechada:
  sem mapa, ninguém entra por senha).
- **imap** — modelo clássico de webmail: o Lauda tenta `LOGIN` no IMAP
  configurado; se só SMTP estiver configurado, tenta `AUTH PLAIN` no
  servidor de submissão. Com os dois configurados, tenta IMAP e depois
  SMTP; sucesso em qualquer um autentica. Nenhuma senha é guardada — a
  credencial apresentada é conferida no servidor de e-mail e descartada.
- **ldap** — bind simples com o DN montado pelo modelo configurado
  (`LAUDA_AUTH_LDAP_BIND_TEMPLATE`, com `{user}` substituído pela usuária
  com escape de DN). Sem modelo, usa a usuária como DN (cobre UPN tipo
  `user@dominio`). Suporta `ldap://` (texto, rede interna) e `ldaps://`
  (TLS). StartTLS fica fora deste desenho.

OIDC é a camada seguinte deste mesmo desenho (a porta de provedor é onde
ele encaixa) e continua opcional; não faz parte deste ciclo.

## Comportamento na borda

- Login (`POST /auth/login`) e o Basic do DAV validam **pelo mesmo
  provedor ativo**. O JWT de sessão emitido após o login não muda.
- Credencial recusada pelo provedor → `401`, sem distinguir "usuária não
  existe" de "senha errada".
- Provedor externo **inacessível** (rede, TLS, timeout) → `401` também
  (falha fechada), com o motivo registrado em log. **Não há fallback**
  silencioso pra base local quando o método ativo é externo: a troca de
  método é ato explícito de configuração.
- Senha vazia é recusada antes de qualquer ida à rede.

## Configuração

Padrões de boot por ambiente; a configuração gravada pela interface
prevalece sobre o ambiente depois de salva.

| Variável                        | Significado                                             |
|---------------------------------|---------------------------------------------------------|
| `LAUDA_AUTH_METHOD`             | `local` (padrão), `imap` ou `ldap`                      |
| `LAUDA_BASIC_USERS`             | Mapa do método local: `user:senha;user2:senha2`         |
| `LAUDA_AUTH_IMAP_URL`           | `imap://host:143` ou `imaps://host:993`                 |
| `LAUDA_AUTH_SMTP_URL`           | `smtp://host:587` (STARTTLS) ou `smtps://host:465`      |
| `LAUDA_AUTH_LDAP_URL`           | `ldap://host:389` ou `ldaps://host:636`                 |
| `LAUDA_AUTH_LDAP_BIND_TEMPLATE` | DN com `{user}`; padrão: a própria usuária              |

Método externo sem o endpoint correspondente é **erro de configuração na
subida** (falha ruidosa, com a variável nomeada), não degradação
silenciosa.

A configuração viva mora na base de configurações da instância
(`.lauda_settings.db` ao lado do Maildir, sobrescrevível por
`LAUDA_SETTINGS_DB_PATH`) e é editável por `GET/PUT /settings/auth`
(mesma guarda das operações de administração de caixas). `PUT` válido
troca o provedor **a quente**, sem reiniciar; `PUT` inválido é recusado
com o motivo e o provedor anterior segue ativo. Endpoints externos são
devolvidos pela leitura; segredo nenhum é guardado nos métodos externos
(não há o que devolver).

## O que este desenho recusa

- **Fallback automático entre métodos** — esconderia queda do diretório
  ou do servidor de e-mail e misturaria fontes de verdade.
- **Guardar a senha conferida** (cache de credenciais) — os métodos
  externos existem justamente pra senha não morar no Lauda.
- **Multi-método simultâneo** (tentar local, depois LDAP…) — um método
  ativo por vez; a escolha é da instância e é auditável na configuração.
