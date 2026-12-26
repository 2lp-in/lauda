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

async fn servidor_imap(
    resposta_login: &'static str,
) -> (DuplexStream, tokio::task::JoinHandle<()>) {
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

async fn servidor_smtp(resposta_auth: &'static str) -> (DuplexStream, tokio::task::JoinHandle<()>) {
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

// ---------------------------------------------------------------------------
// Rodada de mutação (ph7): testes que matam os sobreviventes dos
// ajudantes de diálogo e de análise sintática.
// ---------------------------------------------------------------------------

use lauda_server::adapters::auth_providers::parse_endpoint;

/// Lê uma linha (até o \n) de qualquer fluxo — ajudante dos
/// servidores falsos desta seção.
async fn ler_linha<S: tokio::io::AsyncRead + Unpin>(stream: &mut S, out: &mut String) {
    out.clear();
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).await.unwrap();
        assert!(n > 0, "servidor falso: conexão fechada no meio da linha");
        if byte[0] == b'\n' {
            break;
        }
        out.push(byte[0] as char);
    }
}

#[test]
fn parse_endpoint_esquemas_portas_e_modos() {
    let e = parse_endpoint("imap://mail.exemplo", "LAUDA_AUTH_IMAP_URL").unwrap();
    assert_eq!((e.port, e.tls, e.starttls), (143, false, false));
    let e = parse_endpoint("imaps://mail.exemplo", "LAUDA_AUTH_IMAP_URL").unwrap();
    assert_eq!((e.port, e.tls, e.starttls), (993, true, false));
    let e = parse_endpoint("smtp://mail.exemplo", "LAUDA_AUTH_SMTP_URL").unwrap();
    assert_eq!((e.port, e.tls, e.starttls), (587, false, true));
    let e = parse_endpoint("smtps://mail.exemplo", "LAUDA_AUTH_SMTP_URL").unwrap();
    assert_eq!((e.port, e.tls, e.starttls), (465, true, false));
    let e = parse_endpoint("ldap://dir.exemplo", "LAUDA_AUTH_LDAP_URL").unwrap();
    assert_eq!((e.port, e.tls, e.starttls), (389, false, false));
    let e = parse_endpoint("ldaps://dir.exemplo", "LAUDA_AUTH_LDAP_URL").unwrap();
    assert_eq!((e.port, e.tls, e.starttls), (636, true, false));
    // Porta explícita vence o padrão do esquema.
    let e = parse_endpoint("imaps://mail.exemplo:1993", "LAUDA_AUTH_IMAP_URL").unwrap();
    assert_eq!(e.port, 1993);
    assert_eq!(e.host, "mail.exemplo");
}

#[test]
fn parse_endpoint_rejeita_caminho_e_userinfo() {
    assert!(parse_endpoint("imap://mail.exemplo/caixa", "LAUDA_AUTH_IMAP_URL").is_err());
    assert!(parse_endpoint("imap://user@mail.exemplo", "LAUDA_AUTH_IMAP_URL").is_err());
}

#[tokio::test]
async fn imap_login_escapa_aspas_e_barra_na_credencial() {
    // O servidor só responde OK se a linha LOGIN vier com o escape
    // exato: usuario lu"men e senha sen\ha viram "lu\"men" "sen\\ha".
    let esperado = "a1 LOGIN \"lu\\\"men\" \"sen\\\\ha\"\r\n".to_string();
    let (client, server) = tokio::io::duplex(8192);
    let server_task = tokio::spawn(async move {
        let mut server = server;
        server.write_all(b"* OK pronto\r\n").await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = server.read(&mut buf).await.unwrap();
        let linha = String::from_utf8_lossy(&buf[..n]).to_string();
        if linha == esperado {
            server.write_all(b"a1 OK LOGIN feito\r\n").await.unwrap();
        } else {
            server.write_all(b"a1 NO escape errado\r\n").await.unwrap();
        }
    });
    let resultado = imap_login(client, "lu\"men", "sen\\ha").await;
    server_task.await.unwrap();
    assert!(resultado.is_ok(), "escape errado vira NO: {resultado:?}");
}

#[tokio::test]
async fn imap_saudacao_no_limite_da_linha_passa_e_acima_recusa() {
    // Linha de exatamente 8192 bytes (com o \r) é aceita; o teto só
    // estoura acima disso.
    let enchimento = "x".repeat(8186);
    let saudacao = format!("* OK {enchimento}\r\n");
    assert_eq!(saudacao.len() - 1, 8192); // sem o \n
    let (client, server) = tokio::io::duplex(16384);
    let server_task = tokio::spawn(async move {
        let mut server = server;
        server.write_all(saudacao.as_bytes()).await.unwrap();
        let mut line = String::new();
        ler_linha(&mut server, &mut line).await;
        server.write_all(b"a1 OK\r\n").await.unwrap();
    });
    assert!(imap_login(client, "lumen", "senha").await.is_ok());
    server_task.await.unwrap();

    // Acima do teto: erro de indisponibilidade nomeando o limite.
    let (client, server) = tokio::io::duplex(16384);
    let server_task = tokio::spawn(async move {
        let mut server = server;
        let gigante = format!("* OK {}\r\n", "y".repeat(9000));
        let _ = server.write_all(gigante.as_bytes()).await;
    });
    let err = imap_login(client, "lumen", "senha").await.unwrap_err();
    server_task.await.unwrap();
    match err {
        AuthError::Unavailable(msg) => assert!(msg.contains("8192"), "msg: {msg}"),
        other => panic!("esperava Unavailable, veio {other:?}"),
    }
}

#[tokio::test]
async fn smtp_saudacao_e_respostas_multilinha() {
    let (client, server) = tokio::io::duplex(4096);
    let server_task = tokio::spawn(async move {
        let mut server = server;
        server
            .write_all(b"220-fake em duas linhas\r\n220 pronto\r\n")
            .await
            .unwrap();
        let mut line = String::new();
        ler_linha(&mut server, &mut line).await; // EHLO
        server
            .write_all(b"250-fake\r\n250 AUTH PLAIN\r\n")
            .await
            .unwrap();
        ler_linha(&mut server, &mut line).await; // AUTH PLAIN
        server.write_all(b"235 feito\r\n").await.unwrap();
    });
    smtp_auth_plain(client, "lumen", "senha")
        .await
        .expect("multilinha é o formato normal de servidor SMTP");
    server_task.await.unwrap();
}

#[tokio::test]
async fn smtp_saudacao_sem_codigo_e_erro_nomeado() {
    let (client, server) = tokio::io::duplex(4096);
    let server_task = tokio::spawn(async move {
        let mut server = server;
        server.write_all(b"abcde sem codigo\r\n").await.unwrap();
    });
    let err = smtp_auth_plain(client, "lumen", "senha").await.unwrap_err();
    server_task.await.unwrap();
    match err {
        AuthError::Unavailable(msg) => assert!(msg.contains("inesperada"), "msg: {msg}"),
        other => panic!("esperava Unavailable, veio {other:?}"),
    }
}

#[tokio::test]
async fn smtp_ehlo_linha_curta_demais_e_erro() {
    let (client, server) = tokio::io::duplex(4096);
    let server_task = tokio::spawn(async move {
        let mut server = server;
        server.write_all(b"220 fake\r\n").await.unwrap();
        let mut line = String::new();
        ler_linha(&mut server, &mut line).await; // EHLO
        server.write_all(b"250\r\n").await.unwrap();
    });
    let err = smtp_auth_plain(client, "lumen", "senha").await.unwrap_err();
    server_task.await.unwrap();
    assert!(matches!(err, AuthError::Unavailable(_)), "veio {err:?}");
}

// --- STARTTLS contra um ouvinte TCP de verdade (a função exige TcpStream)

use tokio::net::TcpListener;

async fn servidor_smtp_falso(
    roteiro: Vec<&'static str>,
) -> (u16, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (mut reader, mut writer) = stream.into_split();
        let mut recebidas = Vec::new();
        let mut linha = String::new();
        for resposta in roteiro {
            if !resposta.is_empty() {
                writer.write_all(resposta.as_bytes()).await.unwrap();
            }
            ler_linha(&mut reader, &mut linha).await;
            recebidas.push(linha.clone());
        }
        recebidas
    });
    (port, task)
}

fn provedor_smtp(port: u16) -> AuthService {
    let config = AuthConfig {
        method: AuthMethod::Imap,
        imap_url: None,
        smtp_url: Some(format!("smtp://127.0.0.1:{port}")),
        ldap_url: None,
        ldap_bind_template: None,
    };
    AuthService::from_config(&config, backend_com_lumen()).unwrap()
}

#[tokio::test]
async fn smtp_starttls_nao_anunciado_recusa_auth_em_claro() {
    // Roteiro: saudação, EHLO respondido sem STARTTLS; se o cliente
    // insistir e mandar STARTTLS, o falso responde 454 — o erro tem
    // que ser o da recusa por não anunciar, não o do 454.
    let (port, task) =
        servidor_smtp_falso(vec!["220 fake\r\n", "250 fake\r\n", "454 tarde demais\r\n"]).await;
    let err = provedor_smtp(port)
        .authenticate("lumen", "senha")
        .await
        .unwrap_err();
    let _ = task.await;
    match err {
        AuthError::Unavailable(msg) => {
            assert!(msg.contains("não anuncia STARTTLS"), "msg: {msg}")
        }
        other => panic!("esperava Unavailable, veio {other:?}"),
    }
}

#[tokio::test]
async fn smtp_saudacao_que_nao_e_220_e_indisponibilidade() {
    let (port, task) = servidor_smtp_falso(vec!["554 fechado\r\n"]).await;
    let err = provedor_smtp(port)
        .authenticate("lumen", "senha")
        .await
        .unwrap_err();
    let _ = task.await;
    match err {
        AuthError::Unavailable(msg) => {
            assert!(msg.contains("saudação SMTP inesperada: 554"), "msg: {msg}")
        }
        other => panic!("esperava Unavailable, veio {other:?}"),
    }
}

#[tokio::test]
async fn smtp_starttls_recusado_pelo_servidor_e_indisponibilidade() {
    let (port, task) = servidor_smtp_falso(vec![
        "220 fake\r\n",
        "250-STARTTLS\r\n250 fake\r\n",
        "454 nao vai ter tls\r\n",
    ])
    .await;
    let err = provedor_smtp(port)
        .authenticate("lumen", "senha")
        .await
        .unwrap_err();
    let _ = task.await;
    match err {
        AuthError::Unavailable(msg) => {
            assert!(
                msg.contains("STARTTLS recusado com código 454"),
                "msg: {msg}"
            )
        }
        other => panic!("esperava Unavailable, veio {other:?}"),
    }
}

#[tokio::test]
async fn ldap_bind_longo_usa_comprimento_ber_estendido() {
    // DN dimensionado pra o conteúdo da mensagem ter exatamente 128
    // bytes: o comprimento BER tem que ir na forma estendida (0x81);
    // o servidor falso confere o cabeçalho e só responde sucesso se
    // ele estiver certo.
    let dn = format!("uid={}", "u".repeat(107));
    assert_eq!(dn.len(), 111);
    let (client, server) = tokio::io::duplex(4096);
    let server_task = tokio::spawn(async move {
        let mut server = server;
        let mut buf = vec![0u8; 4096];
        let n = server.read(&mut buf).await.unwrap();
        let req = &buf[..n];
        let ok = req.len() == 131 && req[0] == 0x30 && req[1] == 0x81 && req[2] == 128;
        let resp: &[u8] = if ok { LDAP_BIND_OK } else { LDAP_BIND_INVALID };
        server.write_all(resp).await.unwrap();
    });
    let _ = &client;
    let resultado = ldap_bind(client, &dn, "senha").await;
    server_task.await.unwrap();
    assert!(
        resultado.is_ok(),
        "cabeçalho BER estendido recusado: {resultado:?}"
    );
}
