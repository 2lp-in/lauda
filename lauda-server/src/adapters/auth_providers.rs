//! Provedores de autenticação de pessoas (ticket #219, emenda de
//! 2026-12-24; desenho em `docs/dev/autenticacao.md`).
//!
//! Um método ativo por vez, escolhido pela configuração da instância:
//! base local, IMAP/SMTP ou LDAP. Autenticação externa é opcional — a
//! instância nasce e funciona com a base local. Não há fallback
//! silencioso entre métodos: provedor externo inacessível é
//! [`AuthError::Unavailable`], nunca sucesso pela base local.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::config::{AuthConfig, AuthMethod};
use crate::domain::ports::{AuthError, AuthProvider, MailBackend};

/// Prazo total de uma tentativa de autenticação externa (conexão +
/// diálogo). Estourar o prazo é indisponibilidade, falha fechada.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);

/// Fluxo assíncrono dos diálogos (TCP puro, TLS ou duplex de teste).
pub trait AuthStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AuthStream for T {}

type BoxStream = Box<dyn AuthStream>;

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

/// Endpoint de um servidor de autenticação externa, já analisado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    /// TLS implícito desde a conexão (`imaps`/`smtps`/`ldaps`).
    pub tls: bool,
    /// STARTTLS obrigatório antes de autenticar (`smtp://`).
    pub starttls: bool,
}

/// Analisa a URL de um endpoint. `var` é o nome da variável de ambiente,
/// citado em todo erro — configuração errada tem que ser ruidosa e
/// apontar a origem.
pub fn parse_endpoint(url: &str, var: &str) -> Result<Endpoint, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("{var}: URL sem esquema: '{url}'"))?;
    if rest.is_empty() || rest.contains('/') || rest.contains('@') {
        return Err(format!("{var}: URL malformada: '{url}'"));
    }
    let (host, port, tls, starttls) = match scheme {
        "imap" => (rest, None, false, false),
        "imaps" => (rest, Some(993), true, false),
        "smtp" => (rest, Some(587), false, true),
        "smtps" => (rest, Some(465), true, false),
        "ldap" => (rest, Some(389), false, false),
        "ldaps" => (rest, Some(636), true, false),
        _ => {
            return Err(format!(
                "{var}: esquema '{scheme}' não suportado (imap/imaps/smtp/smtps/ldap/ldaps)"
            ));
        }
    };
    let (host, port) = match host.rsplit_once(':') {
        Some((h, p)) => {
            let port: u16 = p
                .parse()
                .map_err(|_| format!("{var}: porta inválida em '{url}'"))?;
            (h, port)
        }
        None => {
            // Cuidado: `unwrap_or(match ...)` avaliaria o match antes da
            // hora e recusaria esquemas com porta padrão própria.
            let port = match port {
                Some(p) => p,
                None if scheme == "imap" => 143,
                None => return Err(format!("{var}: porta ausente em '{url}'")),
            };
            (host, port)
        }
    };
    if host.is_empty() {
        return Err(format!("{var}: host vazio em '{url}'"));
    }
    Ok(Endpoint {
        host: host.to_string(),
        port,
        tls,
        starttls,
    })
}

// ---------------------------------------------------------------------------
// Conexão (TCP puro ou TLS, TLS com provider ring fixado — #211)
// ---------------------------------------------------------------------------

fn tls_connector() -> Result<tokio_rustls::TlsConnector, AuthError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| AuthError::Unavailable(format!("configuração TLS: {e}")))?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(tokio_rustls::TlsConnector::from(Arc::new(config)))
}

async fn wrap_tls(stream: TcpStream, host: &str) -> Result<BoxStream, AuthError> {
    let connector = tls_connector()?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| AuthError::Unavailable(format!("nome TLS inválido: {host}")))?;
    let tls = connector
        .connect(name, stream)
        .await
        .map_err(|e| AuthError::Unavailable(format!("TLS com {host}: {e}")))?;
    Ok(Box::new(tls))
}

async fn connect(endpoint: &Endpoint) -> Result<BoxStream, AuthError> {
    let tcp = TcpStream::connect((endpoint.host.as_str(), endpoint.port))
        .await
        .map_err(|e| {
            AuthError::Unavailable(format!(
                "conexão com {}:{}: {e}",
                endpoint.host, endpoint.port
            ))
        })?;
    if endpoint.tls {
        wrap_tls(tcp, &endpoint.host).await
    } else {
        Ok(Box::new(tcp))
    }
}

// ---------------------------------------------------------------------------
// Linhas (diálogos IMAP/SMTP são por linha CRLF)
// ---------------------------------------------------------------------------

/// Lê uma linha CRLF/LF da conexão, com teto de tamanho — resposta sem
/// fim é indisponibilidade, não espera infinita.
async fn read_line<S: AsyncRead + Unpin>(stream: &mut S) -> Result<String, AuthError> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stream
            .read(&mut byte)
            .await
            .map_err(|e| AuthError::Unavailable(format!("leitura: {e}")))?;
        if n == 0 {
            return Err(AuthError::Unavailable(
                "conexão fechada pelo servidor".to_string(),
            ));
        }
        line.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
        if line.len() > 8192 {
            return Err(AuthError::Unavailable(
                "linha do servidor excede 8192 bytes".to_string(),
            ));
        }
    }
    Ok(String::from_utf8_lossy(&line).trim_end().to_string())
}

// ---------------------------------------------------------------------------
// IMAP LOGIN
// ---------------------------------------------------------------------------

fn imap_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// Diálogo IMAP mínimo: saudação `* OK`, `LOGIN`, resposta com a tag.
/// `NO` é credencial recusada; `BAD`, saudação estranha ou queda são
/// indisponibilidade do provedor.
pub async fn imap_login<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    username: &str,
    password: &str,
) -> Result<(), AuthError> {
    let greeting = read_line(&mut stream).await?;
    if !greeting.starts_with("* OK") {
        return Err(AuthError::Unavailable(format!(
            "saudação IMAP inesperada: {greeting}"
        )));
    }
    let cmd = format!(
        "a1 LOGIN {} {}\r\n",
        imap_quote(username),
        imap_quote(password)
    );
    stream
        .write_all(cmd.as_bytes())
        .await
        .map_err(|e| AuthError::Unavailable(format!("escrita IMAP: {e}")))?;
    loop {
        let line = read_line(&mut stream).await?;
        if let Some(rest) = line.strip_prefix("a1 ") {
            if rest.starts_with("OK") {
                return Ok(());
            }
            if rest.starts_with("NO") {
                return Err(AuthError::InvalidCredentials);
            }
            return Err(AuthError::Unavailable(format!(
                "resposta IMAP inesperada: {line}"
            )));
        }
        // Linhas `* ...` intermediárias (avisos) são ignoradas.
    }
}

// ---------------------------------------------------------------------------
// SMTP AUTH PLAIN
// ---------------------------------------------------------------------------

/// Lê uma resposta SMTP possivelmente multilinha (`250-...` até `250 ...`)
/// e devolve o código de 3 dígitos.
async fn smtp_read_code<S: AsyncRead + Unpin>(stream: &mut S) -> Result<u16, AuthError> {
    loop {
        let line = read_line(stream).await?;
        if line.len() < 4 || !line[..3].chars().all(|c| c.is_ascii_digit()) {
            return Err(AuthError::Unavailable(format!(
                "resposta SMTP inesperada: {line}"
            )));
        }
        let code: u16 = line[..3]
            .parse()
            .map_err(|_| AuthError::Unavailable(format!("código SMTP inválido: {line}")))?;
        match line.as_bytes()[3] {
            b'-' => continue,
            _ => return Ok(code),
        }
    }
}

async fn smtp_ehlo<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
) -> Result<String, AuthError> {
    stream
        .write_all(b"EHLO lauda\r\n")
        .await
        .map_err(|e| AuthError::Unavailable(format!("escrita SMTP: {e}")))?;
    // Lê a resposta inteira guardando o texto (capacidades, ex. STARTTLS).
    let mut text = String::new();
    loop {
        let line = read_line(stream).await?;
        text.push_str(&line);
        text.push('\n');
        if line.len() >= 4 && line[..3].chars().all(|c| c.is_ascii_digit()) {
            if line.as_bytes()[3] != b'-' {
                break;
            }
        } else {
            return Err(AuthError::Unavailable(format!(
                "resposta SMTP inesperada: {line}"
            )));
        }
    }
    Ok(text)
}

/// Diálogo SMTP de autenticação numa conexão nova: saudação `220`,
/// EHLO + `AUTH PLAIN`, esperando `235`. `535` é credencial recusada;
/// qualquer outro desvio é indisponibilidade.
pub async fn smtp_auth_plain<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    username: &str,
    password: &str,
) -> Result<(), AuthError> {
    smtp_auth_dialogue(stream, username, password, true).await
}

/// O diálogo em si. Após STARTTLS a saudação já foi consumida na fase
/// pura, então o diálogo recomeça do EHLO (`expect_greeting = false`).
async fn smtp_auth_dialogue<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    username: &str,
    password: &str,
    expect_greeting: bool,
) -> Result<(), AuthError> {
    if expect_greeting {
        let code = smtp_read_code(&mut stream).await?;
        if code != 220 {
            return Err(AuthError::Unavailable(format!(
                "saudação SMTP inesperada: {code}"
            )));
        }
    }
    smtp_ehlo(&mut stream).await?;
    let token = base64::engine::general_purpose::STANDARD.encode(format!(
        "\0{}\0{}",
        username, password
    ));
    stream
        .write_all(format!("AUTH PLAIN {token}\r\n").as_bytes())
        .await
        .map_err(|e| AuthError::Unavailable(format!("escrita SMTP: {e}")))?;
    match smtp_read_code(&mut stream).await? {
        235 => Ok(()),
        535 => Err(AuthError::InvalidCredentials),
        code => Err(AuthError::Unavailable(format!(
            "AUTH SMTP recusado com código {code}"
        ))),
    }
}

/// Sobe STARTTLS numa conexão SMTP pura e devolve o fluxo já cifrado,
/// pronto pro [`smtp_auth_plain`] sem saudação.
async fn smtp_starttls_upgrade(
    mut stream: TcpStream,
    endpoint: &Endpoint,
) -> Result<BoxStream, AuthError> {
    let code = smtp_read_code(&mut stream).await?;
    if code != 220 {
        return Err(AuthError::Unavailable(format!(
            "saudação SMTP inesperada: {code}"
        )));
    }
    let caps = smtp_ehlo(&mut stream).await?;
    if !caps.to_ascii_uppercase().contains("STARTTLS") {
        return Err(AuthError::Unavailable(
            "servidor SMTP não anuncia STARTTLS; AUTH em texto puro recusado".to_string(),
        ));
    }
    stream
        .write_all(b"STARTTLS\r\n")
        .await
        .map_err(|e| AuthError::Unavailable(format!("escrita SMTP: {e}")))?;
    let code = smtp_read_code(&mut stream).await?;
    if code != 220 {
        return Err(AuthError::Unavailable(format!(
            "STARTTLS recusado com código {code}"
        )));
    }
    wrap_tls(stream, &endpoint.host).await
}

// ---------------------------------------------------------------------------
// LDAP bind simples (BER mínimo, RFC 4511)
// ---------------------------------------------------------------------------

fn ber_len(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else if len < 0x100 {
        vec![0x81, len as u8]
    } else {
        vec![0x82, (len >> 8) as u8, len as u8]
    }
}

fn ber_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(ber_len(content.len()));
    out.extend_from_slice(content);
    out
}

fn build_bind_request(dn: &str, password: &str) -> Vec<u8> {
    let mut op = Vec::new();
    op.extend(ber_tlv(0x02, &[3])); // version 3
    op.extend(ber_tlv(0x04, dn.as_bytes())); // name
    op.extend(ber_tlv(0x80, password.as_bytes())); // simple auth [0]
    let mut message = Vec::new();
    message.extend(ber_tlv(0x02, &[1])); // messageID 1
    message.extend(ber_tlv(0x60, &op)); // BindRequest [APPLICATION 0]
    ber_tlv(0x30, &message)
}

/// Lê um TLV BER completo (tag de 1 byte, comprimento curto/longo de até
/// 2 bytes) e devolve `(tag, conteúdo)`.
async fn read_tlv<S: AsyncRead + Unpin>(stream: &mut S) -> Result<(u8, Vec<u8>), AuthError> {
    let mut head = [0u8; 2];
    stream
        .read_exact(&mut head)
        .await
        .map_err(|e| AuthError::Unavailable(format!("leitura BER: {e}")))?;
    let tag = head[0];
    let len = if head[1] < 0x80 {
        head[1] as usize
    } else if head[1] == 0x81 {
        let mut b = [0u8; 1];
        stream
            .read_exact(&mut b)
            .await
            .map_err(|e| AuthError::Unavailable(format!("leitura BER: {e}")))?;
        b[0] as usize
    } else if head[1] == 0x82 {
        let mut b = [0u8; 2];
        stream
            .read_exact(&mut b)
            .await
            .map_err(|e| AuthError::Unavailable(format!("leitura BER: {e}")))?;
        u16::from_be_bytes(b) as usize
    } else {
        return Err(AuthError::Unavailable(format!(
            "comprimento BER não suportado: {:#x}",
            head[1]
        )));
    };
    if len > 65536 {
        return Err(AuthError::Unavailable(format!(
            "TLV BER gigante demais: {len}"
        )));
    }
    let mut content = vec![0u8; len];
    stream
        .read_exact(&mut content)
        .await
        .map_err(|e| AuthError::Unavailable(format!("leitura BER: {e}")))?;
    Ok((tag, content))
}

/// Devolve o que vem depois do primeiro TLV BER de `buf`.
fn skip_tlv(buf: &[u8]) -> Result<&[u8], AuthError> {
    if buf.len() < 2 {
        return Err(AuthError::Unavailable("resposta LDAP truncada".into()));
    }
    let len = if buf[1] < 0x80 {
        buf[1] as usize
    } else if buf[1] == 0x81 {
        if buf.len() < 3 {
            return Err(AuthError::Unavailable("resposta LDAP truncada".into()));
        }
        buf[2] as usize
    } else {
        return Err(AuthError::Unavailable(
            "comprimento BER inesperado na resposta".into(),
        ));
    };
    let header = if buf[1] < 0x80 { 2 } else { 3 };
    let total = header + len;
    if buf.len() < total {
        return Err(AuthError::Unavailable("resposta LDAP truncada".into()));
    }
    Ok(&buf[total..])
}

/// Extrai o resultCode do BindResponse dentro do conteúdo do LDAPMessage.
fn bind_result_code(message_content: &[u8]) -> Result<u8, AuthError> {
    // messageID INTEGER, depois BindResponse [APPLICATION 1] (0x61),
    // cujo primeiro elemento é o resultCode ENUMERATED (0x0a).
    if message_content.is_empty() || message_content[0] != 0x02 {
        return Err(AuthError::Unavailable(
            "resposta LDAP sem messageID".into(),
        ));
    }
    let rest = skip_tlv(message_content)?;
    if rest.len() < 2 || rest[0] != 0x61 {
        return Err(AuthError::Unavailable(
            "resposta LDAP sem BindResponse".into(),
        ));
    }
    // Conteúdo do BindResponse: pula o cabeçalho do TLV.
    let header = if rest[1] < 0x80 { 2 } else { 3 };
    let inner = &rest[header..];
    if inner.len() < 3 || inner[0] != 0x0a || inner[1] != 1 {
        return Err(AuthError::Unavailable(
            "BindResponse sem resultCode".into(),
        ));
    }
    Ok(inner[2])
}

/// Diálogo LDAP mínimo: um BindRequest de autenticação simples e a
/// leitura do resultCode. `0` autentica; `49` é credencial recusada;
/// qualquer outro código ou desvio de protocolo é indisponibilidade.
pub async fn ldap_bind<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    dn: &str,
    password: &str,
) -> Result<(), AuthError> {
    let request = build_bind_request(dn, password);
    stream
        .write_all(&request)
        .await
        .map_err(|e| AuthError::Unavailable(format!("escrita LDAP: {e}")))?;
    let (tag, content) = read_tlv(&mut stream).await?;
    if tag != 0x30 {
        return Err(AuthError::Unavailable(format!(
            "resposta LDAP inesperada (tag {tag:#x})"
        )));
    }
    match bind_result_code(&content)? {
        0 => Ok(()),
        49 => Err(AuthError::InvalidCredentials),
        code => Err(AuthError::Unavailable(format!(
            "bind LDAP recusado com resultCode {code}"
        ))),
    }
}

/// Escapa um valor de componente de DN (RFC 4514 §2.4).
fn escape_dn_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    for (i, ch) in chars.iter().enumerate() {
        let first = i == 0;
        let last = i == chars.len() - 1;
        let escape = matches!(ch, ',' | '+' | '"' | '\\' | '<' | '>' | ';')
            || (first && (*ch == '#' || *ch == ' '))
            || (last && *ch == ' ')
            || *ch == '\0';
        if escape {
            out.push('\\');
        }
        out.push(*ch);
    }
    out
}

/// Monta o DN de bind a partir do modelo (`{user}` substituído pela
/// usuária escapada). Sem modelo, a usuária é o próprio DN (cobre UPN).
pub fn build_bind_dn(template: Option<&str>, username: &str) -> String {
    match template {
        Some(t) => t.replace("{user}", &escape_dn_value(username)),
        None => username.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Provedores
// ---------------------------------------------------------------------------

/// Base local: o mapa de usuárias da própria instância, guardado nos
/// backends de correio (populado de `LAUDA_BASIC_USERS` na subida).
pub struct LocalAuthProvider {
    backend: Arc<dyn MailBackend>,
}

#[async_trait]
impl AuthProvider for LocalAuthProvider {
    async fn authenticate(&self, username: &str, password: &str) -> Result<(), AuthError> {
        if password.is_empty() {
            return Err(AuthError::InvalidCredentials);
        }
        self.backend
            .authenticate(username, password)
            .await
            .map_err(|_| AuthError::InvalidCredentials)
    }
}

/// Servidor de e-mail: valida a credencial por LOGIN IMAP e/ou AUTH
/// SMTP nos endpoints configurados. Sucesso em qualquer um autentica;
/// nenhuma senha é guardada.
pub struct MailServerAuthProvider {
    imap: Option<Endpoint>,
    smtp: Option<Endpoint>,
}

impl MailServerAuthProvider {
    async fn try_imap(
        &self,
        endpoint: &Endpoint,
        username: &str,
        password: &str,
    ) -> Result<(), AuthError> {
        let stream = connect(endpoint).await?;
        imap_login(stream, username, password).await
    }

    async fn try_smtp(
        &self,
        endpoint: &Endpoint,
        username: &str,
        password: &str,
    ) -> Result<(), AuthError> {
        if endpoint.starttls {
            let tcp = TcpStream::connect((endpoint.host.as_str(), endpoint.port))
                .await
                .map_err(|e| {
                    AuthError::Unavailable(format!(
                        "conexão com {}:{}: {e}",
                        endpoint.host, endpoint.port
                    ))
                })?;
            let stream = smtp_starttls_upgrade(tcp, endpoint).await?;
            smtp_auth_dialogue(stream, username, password, false).await
        } else {
            let stream = connect(endpoint).await?;
            smtp_auth_plain(stream, username, password).await
        }
    }
}

#[async_trait]
impl AuthProvider for MailServerAuthProvider {
    async fn authenticate(&self, username: &str, password: &str) -> Result<(), AuthError> {
        if password.is_empty() {
            return Err(AuthError::InvalidCredentials);
        }
        let attempt = async {
            let mut saw_invalid = false;
            let mut last_unavailable = None;
            if let Some(endpoint) = &self.imap {
                match self.try_imap(endpoint, username, password).await {
                    Ok(()) => return Ok(()),
                    Err(AuthError::InvalidCredentials) => saw_invalid = true,
                    Err(e) => last_unavailable = Some(e),
                }
            }
            if let Some(endpoint) = &self.smtp {
                match self.try_smtp(endpoint, username, password).await {
                    Ok(()) => return Ok(()),
                    Err(AuthError::InvalidCredentials) => saw_invalid = true,
                    Err(e) => last_unavailable = Some(e),
                }
            }
            if saw_invalid {
                Err(AuthError::InvalidCredentials)
            } else {
                Err(last_unavailable.unwrap_or_else(|| {
                    AuthError::Unavailable("nenhum endpoint de e-mail configurado".to_string())
                }))
            }
        };
        tokio::time::timeout(AUTH_TIMEOUT, attempt)
            .await
            .unwrap_or_else(|_| {
                Err(AuthError::Unavailable(
                    "tempo esgotado falando com o servidor de e-mail".to_string(),
                ))
            })
    }
}

/// Diretório LDAP: bind simples com o DN do modelo configurado.
pub struct LdapAuthProvider {
    endpoint: Endpoint,
    bind_template: Option<String>,
}

#[async_trait]
impl AuthProvider for LdapAuthProvider {
    async fn authenticate(&self, username: &str, password: &str) -> Result<(), AuthError> {
        if password.is_empty() {
            return Err(AuthError::InvalidCredentials);
        }
        let dn = build_bind_dn(self.bind_template.as_deref(), username);
        let attempt = async {
            let stream = connect(&self.endpoint).await?;
            ldap_bind(stream, &dn, password).await
        };
        tokio::time::timeout(AUTH_TIMEOUT, attempt)
            .await
            .unwrap_or_else(|_| {
                Err(AuthError::Unavailable(
                    "tempo esgotado falando com o diretório LDAP".to_string(),
                ))
            })
    }
}

// ---------------------------------------------------------------------------
// Serviço: provedor ativo + troca a quente
// ---------------------------------------------------------------------------

fn build_provider(
    config: &AuthConfig,
    backend: &Arc<dyn MailBackend>,
) -> Result<Arc<dyn AuthProvider>, String> {
    config.validate()?;
    match config.method {
        AuthMethod::Local => Ok(Arc::new(LocalAuthProvider {
            backend: backend.clone(),
        })),
        AuthMethod::Imap => {
            let imap = config
                .imap_url
                .as_deref()
                .map(|u| parse_endpoint(u, "LAUDA_AUTH_IMAP_URL"))
                .transpose()?;
            let smtp = config
                .smtp_url
                .as_deref()
                .map(|u| parse_endpoint(u, "LAUDA_AUTH_SMTP_URL"))
                .transpose()?;
            Ok(Arc::new(MailServerAuthProvider { imap, smtp }))
        }
        AuthMethod::Ldap => {
            let url = config
                .ldap_url
                .as_deref()
                .ok_or("LAUDA_AUTH_LDAP_URL ausente para o método ldap")?;
            Ok(Arc::new(LdapAuthProvider {
                endpoint: parse_endpoint(url, "LAUDA_AUTH_LDAP_URL")?,
                bind_template: config.ldap_bind_template.clone(),
            }))
        }
    }
}

/// O serviço de autenticação da instância: guarda a configuração viva e
/// o provedor ativo, e troca os dois atomicamente numa reconfiguração
/// válida. Login HTTP e Basic do DAV passam por aqui.
pub struct AuthService {
    backend: Arc<dyn MailBackend>,
    current: RwLock<(AuthConfig, Arc<dyn AuthProvider>)>,
}

impl AuthService {
    pub fn from_config(
        config: &AuthConfig,
        backend: Arc<dyn MailBackend>,
    ) -> Result<Self, String> {
        let provider = build_provider(config, &backend)?;
        Ok(Self {
            backend,
            current: RwLock::new((config.clone(), provider)),
        })
    }

    pub fn method(&self) -> AuthMethod {
        self.current.read().unwrap().0.method
    }

    pub fn config(&self) -> AuthConfig {
        self.current.read().unwrap().0.clone()
    }

    /// Troca o método a quente. Configuração inválida é recusada com o
    /// motivo e o provedor anterior segue ativo — nunca troca pra
    /// depois descobrir.
    pub fn reconfigure(&self, config: &AuthConfig) -> Result<(), String> {
        let provider = build_provider(config, &self.backend)?;
        *self.current.write().unwrap() = (config.clone(), provider);
        Ok(())
    }
}

#[async_trait]
impl AuthProvider for AuthService {
    async fn authenticate(&self, username: &str, password: &str) -> Result<(), AuthError> {
        let provider = self.current.read().unwrap().1.clone();
        provider.authenticate(username, password).await
    }
}
