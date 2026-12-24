//! Testes dos provedores de autenticação de pessoas (ticket #219, emenda
//! de 2026-12-24): base local, IMAP/SMTP e LDAP como métodos configuráveis
//! da instância, sem fallback silencioso entre métodos.

use std::collections::HashMap;
use std::sync::Arc;

use lauda_server::adapters::InMemoryMailBackend;
use lauda_server::adapters::auth_providers::{
    AuthService, build_bind_dn, imap_login, ldap_bind, smtp_auth_plain,
};
use lauda_server::adapters::settings_store::SettingsStore;
use lauda_server::config::{AuthConfig, AuthMethod};
use lauda_server::domain::ports::{AuthError, AuthProvider};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

fn getter(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |key: &str| map.get(key).cloned()
}

fn backend_com_lumen() -> Arc<InMemoryMailBackend> {
    let backend = Arc::new(InMemoryMailBackend::new());
    backend.add_user("lumen", "senha-local");
    backend
}

// ---------- Configuração ----------

#[test]
fn config_padrao_e_local() {
    let cfg = AuthConfig::from_getter(getter(&[])).expect("config padrão");
    assert_eq!(cfg.method, AuthMethod::Local);
}

#[test]
fn config_imap_sem_endpoint_e_erro_nomeado() {
    let err = AuthConfig::from_getter(getter(&[("LAUDA_AUTH_METHOD", "imap")]))
        .expect_err("imap sem endpoint deve falhar");
    assert!(
        err.contains("LAUDA_AUTH_IMAP_URL") || err.contains("LAUDA_AUTH_SMTP_URL"),
        "erro deve nomear a variável: {err}"
    );
}

#[test]
fn config_ldap_sem_url_e_erro_nomeado() {
    let err = AuthConfig::from_getter(getter(&[("LAUDA_AUTH_METHOD", "ldap")]))
        .expect_err("ldap sem URL deve falhar");
    assert!(err.contains("LAUDA_AUTH_LDAP_URL"), "erro: {err}");
}

#[test]
fn config_metodo_desconhecido_e_erro() {
    let err = AuthConfig::from_getter(getter(&[("LAUDA_AUTH_METHOD", "magico")]))
        .expect_err("método desconhecido deve falhar");
    assert!(err.contains("magico"), "erro: {err}");
}

#[test]
fn config_imap_completa_analisa() {
    let cfg = AuthConfig::from_getter(getter(&[
        ("LAUDA_AUTH_METHOD", "imap"),
        ("LAUDA_AUTH_IMAP_URL", "imaps://mail.exemplo:993"),
        ("LAUDA_AUTH_SMTP_URL", "smtp://mail.exemplo:587"),
    ]))
    .expect("config imap");
    assert_eq!(cfg.method, AuthMethod::Imap);
    assert_eq!(cfg.imap_url.as_deref(), Some("imaps://mail.exemplo:993"));
    assert_eq!(cfg.smtp_url.as_deref(), Some("smtp://mail.exemplo:587"));
}

#[test]
fn config_url_com_esquema_invalido_e_erro() {
    let err = AuthConfig::from_getter(getter(&[
        ("LAUDA_AUTH_METHOD", "imap"),
        ("LAUDA_AUTH_IMAP_URL", "http://mail.exemplo:993"),
    ]))
    .expect_err("esquema http não é IMAP");
    assert!(err.contains("LAUDA_AUTH_IMAP_URL"), "erro: {err}");
}

// ---------- Base local ----------

#[tokio::test]
async fn local_aceita_senha_certa_e_recusa_errada() {
    let service = AuthService::from_config(
        &AuthConfig::from_getter(getter(&[])).unwrap(),
        backend_com_lumen(),
    )
    .expect("serviço local");
    assert!(service.authenticate("lumen", "senha-local").await.is_ok());
    assert!(matches!(
        service.authenticate("lumen", "errada").await,
        Err(AuthError::InvalidCredentials)
    ));
    assert!(matches!(
        service.authenticate("ninguem", "senha-local").await,
        Err(AuthError::InvalidCredentials)
    ));
    assert!(matches!(
        service.authenticate("lumen", "").await,
        Err(AuthError::InvalidCredentials)
    ));
}

// ---------- Diálogo IMAP ----------

async fn servidor_imap(resposta_login: &'static str) -> (DuplexStream, tokio::task::JoinHandle<()>) {
    let (cliente, mut servidor) = tokio::io::duplex(4096);
    let handle = tokio::spawn(async move {
        servidor
            .write_all(b"* OK servidor falso\r\n")
            .await
            .unwrap();
        let mut buf = vec![0u8; 1024];
        let n = servidor.read(&mut buf).await.unwrap();
        let linha = String::from_utf8_lossy(&buf[..n]).to_string();
        assert!(linha.contains("LOGIN"), "esperava LOGIN, veio: {linha}");
        servidor.write_all(resposta_login.as_bytes()).await.unwrap();
    });
    (cliente, handle)
}

#[tokio::test]
async fn imap_login_ok_autentica() {
    let (stream, handle) = servidor_imap("a1 OK LOGIN concluido\r\n").await;
    assert!(imap_login(stream, "lumen", "senha").await.is_ok());
    handle.await.unwrap();
}

#[tokio::test]
async fn imap_login_no_e_credencial_invalida() {
    let (stream, handle) = servidor_imap("a1 NO credenciais invalidas\r\n").await;
    assert!(matches!(
        imap_login(stream, "lumen", "errada").await,
        Err(AuthError::InvalidCredentials)
    ));
    handle.await.unwrap();
}

#[tokio::test]
async fn imap_servidor_morto_e_indisponivel() {
    // Porta 1/fechada: conexão recusada na hora.
    let cfg = AuthConfig::from_getter(getter(&[
        ("LAUDA_AUTH_METHOD", "imap"),
        ("LAUDA_AUTH_IMAP_URL", "imap://127.0.0.1:1"),
    ]))
    .unwrap();
    let service = AuthService::from_config(&cfg, backend_com_lumen()).unwrap();
    assert!(matches!(
        service.authenticate("lumen", "senha-local").await,
        Err(AuthError::Unavailable(_))
    ));
}

// ---------- Diálogo SMTP AUTH ----------

async fn servidor_smtp(
    resposta_auth: &'static str,
) -> (DuplexStream, tokio::task::JoinHandle<()>) {
    let (cliente, mut servidor) = tokio::io::duplex(4096);
    let handle = tokio::spawn(async move {
        servidor.write_all(b"220 falso ESMTP\r\n").await.unwrap();
        let mut buf = vec![0u8; 1024];
        let n = servidor.read(&mut buf).await.unwrap();
        assert!(
            String::from_utf8_lossy(&buf[..n]).starts_with("EHLO"),
            "esperava EHLO"
        );
        servidor
            .write_all(b"250-falso\r\n250 AUTH PLAIN LOGIN\r\n")
            .await
            .unwrap();
        let n = servidor.read(&mut buf).await.unwrap();
        assert!(
            String::from_utf8_lossy(&buf[..n]).starts_with("AUTH PLAIN "),
            "esperava AUTH PLAIN"
        );
        servidor.write_all(resposta_auth.as_bytes()).await.unwrap();
    });
    (cliente, handle)
}

#[tokio::test]
async fn smtp_auth_235_autentica() {
    let (stream, handle) = servidor_smtp("235 2.7.0 autenticado\r\n").await;
    assert!(smtp_auth_plain(stream, "lumen", "senha").await.is_ok());
    handle.await.unwrap();
}

#[tokio::test]
async fn smtp_auth_535_e_credencial_invalida() {
    let (stream, handle) = servidor_smtp("535 5.7.8 credenciais recusadas\r\n").await;
    assert!(matches!(
        smtp_auth_plain(stream, "lumen", "errada").await,
        Err(AuthError::InvalidCredentials)
    ));
    handle.await.unwrap();
}

// ---------- LDAP ----------

#[test]
fn bind_dn_aplica_modelo_com_escape() {
    assert_eq!(
        build_bind_dn(Some("uid={user},ou=people,dc=exemplo"), "lu,men"),
        "uid=lu\\,men,ou=people,dc=exemplo"
    );
    assert_eq!(build_bind_dn(None, "lumen@exemplo"), "lumen@exemplo");
    assert_eq!(
        build_bind_dn(Some("uid={user},ou=people"), " lumen "),
        "uid=\\ lumen\\ ,ou=people"
    );
}

/// BindResponse de sucesso: LDAPMessage{ messageID 1, BindResponse{
/// resultCode 0, matchedDN "", diagnostic "" } }.
const LDAP_BIND_OK: &[u8] = &[
    0x30, 0x0c, 0x02, 0x01, 0x01, 0x61, 0x07, 0x0a, 0x01, 0x00, 0x04, 0x00, 0x04, 0x00,
];
/// Mesmo envelope com resultCode 49 (invalidCredentials).
const LDAP_BIND_INVALID: &[u8] = &[
    0x30, 0x0c, 0x02, 0x01, 0x01, 0x61, 0x07, 0x0a, 0x01, 0x31, 0x04, 0x00, 0x04, 0x00,
];

async fn servidor_ldap(resposta: &'static [u8]) -> (DuplexStream, tokio::task::JoinHandle<()>) {
    let (cliente, mut servidor) = tokio::io::duplex(4096);
    let handle = tokio::spawn(async move {
        let mut buf = vec![0u8; 1024];
        let n = servidor.read(&mut buf).await.unwrap();
        assert!(n > 10, "BindRequest curto demais: {n} bytes");
        assert_eq!(buf[0], 0x30, "LDAPMessage deve ser SEQUENCE");
        servidor.write_all(resposta).await.unwrap();
    });
    (cliente, handle)
}

#[tokio::test]
async fn ldap_bind_sucesso_autentica() {
    let (stream, handle) = servidor_ldap(LDAP_BIND_OK).await;
    assert!(
        ldap_bind(stream, "uid=lumen,ou=people", "senha")
            .await
            .is_ok()
    );
    handle.await.unwrap();
}

#[tokio::test]
async fn ldap_bind_49_e_credencial_invalida() {
    let (stream, handle) = servidor_ldap(LDAP_BIND_INVALID).await;
    assert!(matches!(
        ldap_bind(stream, "uid=lumen,ou=people", "errada").await,
        Err(AuthError::InvalidCredentials)
    ));
    handle.await.unwrap();
}

// ---------- Serviço: sem fallback, troca a quente ----------

#[tokio::test]
async fn metodo_externo_nao_cai_pra_base_local() {
    // A usuária existe na base local com esta senha, mas o método ativo é
    // LDAP apontando pra porta morta: o resultado é indisponível, nunca
    // sucesso pela base local.
    let cfg = AuthConfig::from_getter(getter(&[
        ("LAUDA_AUTH_METHOD", "ldap"),
        ("LAUDA_AUTH_LDAP_URL", "ldap://127.0.0.1:1"),
    ]))
    .unwrap();
    let service = AuthService::from_config(&cfg, backend_com_lumen()).unwrap();
    assert!(matches!(
        service.authenticate("lumen", "senha-local").await,
        Err(AuthError::Unavailable(_))
    ));
}

#[tokio::test]
async fn reconfigurar_invalido_mantem_o_anterior_e_valido_troca() {
    let local = AuthConfig::from_getter(getter(&[])).unwrap();
    let service = AuthService::from_config(&local, backend_com_lumen()).unwrap();
    assert_eq!(service.method(), AuthMethod::Local);

    let invalida = AuthConfig {
        method: AuthMethod::Ldap,
        imap_url: None,
        smtp_url: None,
        ldap_url: None,
        ldap_bind_template: None,
    };
    assert!(service.reconfigure(&invalida).is_err());
    assert_eq!(service.method(), AuthMethod::Local);
    assert!(service.authenticate("lumen", "senha-local").await.is_ok());

    let valida = AuthConfig::from_getter(getter(&[
        ("LAUDA_AUTH_METHOD", "ldap"),
        ("LAUDA_AUTH_LDAP_URL", "ldap://127.0.0.1:1"),
    ]))
    .unwrap();
    service.reconfigure(&valida).expect("troca válida");
    assert_eq!(service.method(), AuthMethod::Ldap);
}

// ---------- Configurações persistidas ----------

#[test]
fn settings_store_persiste_config_de_auth() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.db");
    let cfg = AuthConfig::from_getter(getter(&[
        ("LAUDA_AUTH_METHOD", "imap"),
        ("LAUDA_AUTH_IMAP_URL", "imaps://mail.exemplo:993"),
    ]))
    .unwrap();
    {
        let store = SettingsStore::open(&path).expect("abrir store");
        store.save_auth_config(&cfg).expect("salvar");
    }
    let store = SettingsStore::open(&path).expect("reabrir store");
    let fallback = AuthConfig::from_getter(getter(&[])).unwrap();
    let lida = store.load_auth_config(&fallback);
    assert_eq!(lida, cfg);

    // Sem nada salvo, vale o fallback (ambiente).
    let tmp2 = tempfile::tempdir().unwrap();
    let store2 = SettingsStore::open(&tmp2.path().join("vazia.db")).unwrap();
    assert_eq!(store2.load_auth_config(&fallback), fallback);
}
