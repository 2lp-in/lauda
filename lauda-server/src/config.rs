//! Resolução de configuração sensível do servidor.
//!
//! O segredo JWT **não** tem valor padrão utilizável: sem `LAUDA_JWT_SECRET`
//! válido, o servidor recusa subir (falha fechada). Antes, a ausência da
//! variável caía num literal conhecido publicado no código, e um deploy sem
//! a variável assinava tokens com um segredo que qualquer pessoa podia ler
//! no repositório (ticket #186).

use std::fmt;

/// Variável de ambiente com o segredo de assinatura dos JWT.
pub const JWT_SECRET_ENV: &str = "LAUDA_JWT_SECRET";

/// Flag explícita e nomeada que libera, só para desenvolvimento local, um
/// segredo efêmero gerado a cada boot quando `LAUDA_JWT_SECRET` falta.
/// Nunca é o padrão: precisa ser definida com o valor `1`.
pub const ALLOW_INSECURE_DEV_JWT_SECRET_ENV: &str = "LAUDA_ALLOW_INSECURE_DEV_JWT_SECRET";

/// Comprimento mínimo aceito para o segredo JWT.
pub const MIN_JWT_SECRET_LEN: usize = 32;

/// Erro de resolução do segredo JWT. As mensagens são acionáveis e nunca
/// incluem o valor do segredo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JwtSecretError {
    /// Variável ausente ou vazia, sem a flag de desenvolvimento.
    Missing,
    /// Variável presente, mas curta demais.
    TooShort { len: usize },
}

impl fmt::Display for JwtSecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JwtSecretError::Missing => write!(
                f,
                "{JWT_SECRET_ENV} não definida: o servidor recusa subir sem um segredo JWT \
                 próprio. Defina {JWT_SECRET_ENV} com ao menos {MIN_JWT_SECRET_LEN} caracteres \
                 (ex.: `openssl rand -hex 32`). Apenas para desenvolvimento local, \
                 {ALLOW_INSECURE_DEV_JWT_SECRET_ENV}=1 gera um segredo efêmero por boot \
                 (os tokens não sobrevivem a um restart)."
            ),
            JwtSecretError::TooShort { len } => write!(
                f,
                "{JWT_SECRET_ENV} curta demais ({len} caracteres; mínimo {MIN_JWT_SECRET_LEN}). \
                 Gere um segredo mais forte (ex.: `openssl rand -hex 32`)."
            ),
        }
    }
}

impl std::error::Error for JwtSecretError {}

fn ephemeral_dev_secret() -> String {
    // Dois UUIDv4 (aleatoriedade do SO via getrandom) = 64 caracteres hex.
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Resolve o segredo JWT a partir do valor bruto da variável de ambiente.
///
/// - `Some` com ao menos [`MIN_JWT_SECRET_LEN`] caracteres: usa o valor.
/// - `Some` vazio: tratado como ausente.
/// - `Some` curto demais: erro, mesmo com a flag de desenvolvimento — um
///   segredo definido explicitamente nunca é substituído em silêncio.
/// - Ausente com `allow_insecure_dev`: gera um segredo efêmero (dev apenas).
/// - Ausente sem a flag: erro [`JwtSecretError::Missing`].
pub fn resolve_jwt_secret(
    raw: Option<&str>,
    allow_insecure_dev: bool,
) -> Result<String, JwtSecretError> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty());
    match trimmed {
        Some(value) if value.len() >= MIN_JWT_SECRET_LEN => Ok(value.to_string()),
        Some(value) => Err(JwtSecretError::TooShort { len: value.len() }),
        None if allow_insecure_dev => {
            tracing::warn!(
                "{JWT_SECRET_ENV} ausente e {ALLOW_INSECURE_DEV_JWT_SECRET_ENV}=1: usando \
                 segredo JWT efêmero de desenvolvimento; tokens não sobrevivem a um restart"
            );
            Ok(ephemeral_dev_secret())
        }
        None => Err(JwtSecretError::Missing),
    }
}

/// Lê `LAUDA_JWT_SECRET` e a flag de desenvolvimento do ambiente e resolve
/// o segredo JWT, falhando fechado.
pub fn jwt_secret_from_env() -> Result<String, JwtSecretError> {
    let raw = std::env::var(JWT_SECRET_ENV).ok();
    let allow_insecure_dev = std::env::var(ALLOW_INSECURE_DEV_JWT_SECRET_ENV).as_deref() == Ok("1");
    resolve_jwt_secret(raw.as_deref(), allow_insecure_dev)
}

/// Variável de ambiente com os usuários de autenticação por senha (login
/// HTTP e Basic do CardDAV/CalDAV), no formato
/// `usuario:senha;usuario2:senha2`.
///
/// Não existe valor padrão nem literal no código: sem a variável, a lista é
/// vazia e **nenhum** usuário por senha é aceito (falha fechada, ticket
/// #213). Antes, o `main` populava esse mapa com uma credencial literal
/// publicada no repositório, que autenticava em produção.
pub const BASIC_USERS_ENV: &str = "LAUDA_BASIC_USERS";

/// Analisa o valor bruto de [`BASIC_USERS_ENV`] em pares
/// `(usuário, senha)`.
///
/// Entradas são separadas por `;` e cada uma é `usuario:senha` — a senha é
/// tudo depois do primeiro `:`, então pode conter `:` (mas não `;`).
/// Entradas vazias, sem `:` ou com usuário/senha vazios são ignoradas: uma
/// entrada malformada nunca vira um usuário aceito.
pub fn parse_basic_users(raw: Option<&str>) -> Vec<(String, String)> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    raw.split(';')
        .filter_map(|entry| {
            let (user, password) = entry.trim().split_once(':')?;
            let user = user.trim();
            if user.is_empty() || password.is_empty() {
                return None;
            }
            Some((user.to_string(), password.to_string()))
        })
        .collect()
}

/// Lê [`BASIC_USERS_ENV`] do ambiente e analisa os usuários de senha.
/// Ausente ou vazia ⇒ lista vazia ⇒ autenticação por senha fechada.
pub fn basic_users_from_env() -> Vec<(String, String)> {
    parse_basic_users(std::env::var(BASIC_USERS_ENV).ok().as_deref())
}

/// Método de autenticação de pessoas da instância (ticket #219).
/// Exatamente um fica ativo por vez; a escolha é configuração, nunca
/// código — e autenticação externa é sempre opcional: sem configuração,
/// a instância autentica pela base local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    Local,
    Imap,
    Ldap,
}

impl AuthMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthMethod::Local => "local",
            AuthMethod::Imap => "imap",
            AuthMethod::Ldap => "ldap",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local" => Ok(AuthMethod::Local),
            "imap" => Ok(AuthMethod::Imap),
            "ldap" => Ok(AuthMethod::Ldap),
            other => Err(format!(
                "LAUDA_AUTH_METHOD desconhecido: '{other}' (esperado: local, imap ou ldap)"
            )),
        }
    }
}

/// Configuração de autenticação da instância (ticket #219; desenho em
/// `docs/dev/autenticacao.md`). Os campos de endpoint só são exigidos
/// pelo método que os usa; método externo sem endpoint é erro de
/// configuração ruidoso, nunca degradação silenciosa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    pub method: AuthMethod,
    pub imap_url: Option<String>,
    pub smtp_url: Option<String>,
    pub ldap_url: Option<String>,
    pub ldap_bind_template: Option<String>,
}

impl AuthConfig {
    /// Configuração só com a base local — o padrão de nascimento de
    /// qualquer instância.
    pub fn local_default() -> Self {
        Self {
            method: AuthMethod::Local,
            imap_url: None,
            smtp_url: None,
            ldap_url: None,
            ldap_bind_template: None,
        }
    }

    pub fn from_env() -> Result<Self, String> {
        Self::from_getter(|key| std::env::var(key).ok())
    }

    /// Lê a configuração de uma fonte chave→valor (ambiente em
    /// produção, mapa em teste) e já a valida.
    pub fn from_getter(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let clean = |key: &str| get(key).filter(|v| !v.trim().is_empty());
        let method = match clean("LAUDA_AUTH_METHOD") {
            Some(raw) => AuthMethod::parse(&raw)?,
            None => AuthMethod::Local,
        };
        let config = Self {
            method,
            imap_url: clean("LAUDA_AUTH_IMAP_URL"),
            smtp_url: clean("LAUDA_AUTH_SMTP_URL"),
            ldap_url: clean("LAUDA_AUTH_LDAP_URL"),
            ldap_bind_template: clean("LAUDA_AUTH_LDAP_BIND_TEMPLATE"),
        };
        config.validate()?;
        Ok(config)
    }

    /// Confere o que o método ativo exige. Todo erro nomeia a variável
    /// responsável.
    pub fn validate(&self) -> Result<(), String> {
        fn scheme(url: &str) -> &str {
            url.split("://").next().unwrap_or("")
        }
        match self.method {
            AuthMethod::Local => Ok(()),
            AuthMethod::Imap => {
                if self.imap_url.is_none() && self.smtp_url.is_none() {
                    return Err(
                        "método imap exige LAUDA_AUTH_IMAP_URL e/ou LAUDA_AUTH_SMTP_URL"
                            .to_string(),
                    );
                }
                if let Some(url) = &self.imap_url
                    && !matches!(scheme(url), "imap" | "imaps")
                {
                    return Err(format!(
                        "LAUDA_AUTH_IMAP_URL com esquema inválido: '{url}' (esperado imap:// ou imaps://)"
                    ));
                }
                if let Some(url) = &self.smtp_url
                    && !matches!(scheme(url), "smtp" | "smtps")
                {
                    return Err(format!(
                        "LAUDA_AUTH_SMTP_URL com esquema inválido: '{url}' (esperado smtp:// ou smtps://)"
                    ));
                }
                Ok(())
            }
            AuthMethod::Ldap => {
                let url = self
                    .ldap_url
                    .as_deref()
                    .ok_or("método ldap exige LAUDA_AUTH_LDAP_URL")?;
                if !matches!(scheme(url), "ldap" | "ldaps") {
                    return Err(format!(
                        "LAUDA_AUTH_LDAP_URL com esquema inválido: '{url}' (esperado ldap:// ou ldaps://)"
                    ));
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recusa_sem_variavel() {
        assert_eq!(
            resolve_jwt_secret(None, false),
            Err(JwtSecretError::Missing)
        );
    }

    #[test]
    fn recusa_variavel_vazia() {
        assert_eq!(
            resolve_jwt_secret(Some(""), false),
            Err(JwtSecretError::Missing)
        );
        assert_eq!(
            resolve_jwt_secret(Some("   "), false),
            Err(JwtSecretError::Missing)
        );
    }

    #[test]
    fn recusa_segredo_curto_mesmo_com_flag_dev() {
        assert_eq!(
            resolve_jwt_secret(Some("curto"), false),
            Err(JwtSecretError::TooShort { len: 5 })
        );
        assert_eq!(
            resolve_jwt_secret(Some("curto"), true),
            Err(JwtSecretError::TooShort { len: 5 })
        );
    }

    #[test]
    fn aceita_segredo_com_comprimento_minimo() {
        let secret = "a".repeat(MIN_JWT_SECRET_LEN);
        assert_eq!(resolve_jwt_secret(Some(&secret), false), Ok(secret.clone()));
        let longer = "b".repeat(64);
        assert_eq!(resolve_jwt_secret(Some(&longer), false), Ok(longer));
    }

    #[test]
    fn flag_dev_gera_segredo_efemero_distinto_por_boot() {
        let first = resolve_jwt_secret(None, true).expect("dev gera segredo");
        let second = resolve_jwt_secret(None, true).expect("dev gera segredo");
        assert!(first.len() >= MIN_JWT_SECRET_LEN);
        assert_ne!(first, second);
    }

    #[test]
    fn mensagem_de_erro_nao_contem_segredo() {
        let err = resolve_jwt_secret(Some("valor-marcado"), false)
            .expect_err("curto deve falhar")
            .to_string();
        assert!(!err.contains("valor-marcado"));
        assert!(err.contains(JWT_SECRET_ENV));
    }

    #[test]
    fn basic_users_ausente_ou_vazio_e_lista_vazia() {
        // Falha fechada (ticket #213): sem LAUDA_BASIC_USERS, nenhum
        // usuário por senha é aceito.
        assert!(parse_basic_users(None).is_empty());
        assert!(parse_basic_users(Some("")).is_empty());
        assert!(parse_basic_users(Some("   ")).is_empty());
    }

    #[test]
    fn basic_users_analisa_um_e_varios_pares() {
        assert_eq!(
            parse_basic_users(Some("lumen:segredo-ficticio")),
            vec![("lumen".to_string(), "segredo-ficticio".to_string())]
        );
        assert_eq!(
            parse_basic_users(Some("lumen:um; hi@lumen.pink:dois")),
            vec![
                ("lumen".to_string(), "um".to_string()),
                ("hi@lumen.pink".to_string(), "dois".to_string()),
            ]
        );
    }

    #[test]
    fn basic_users_senha_pode_conter_dois_pontos() {
        assert_eq!(
            parse_basic_users(Some("lumen:parte1:parte2")),
            vec![("lumen".to_string(), "parte1:parte2".to_string())]
        );
    }

    #[test]
    fn basic_users_ignora_entradas_malformadas() {
        assert_eq!(
            parse_basic_users(Some("sem-dois-pontos;:sem-senha;lumen:valida;:")),
            vec![("lumen".to_string(), "valida".to_string())]
        );
    }
}
