//! `GET/PUT /settings/auth` (ticket #219): a configuração de
//! autenticação da instância é legível e trocável a quente pela API,
//! com a mesma guarda das operações de administração de caixas.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use lauda_server::adapters::InMemoryMailBackend;
use lauda_server::app_router;
use tower::ServiceExt;

const SECRET: &str = "segredo-de-teste";

fn backend() -> Arc<InMemoryMailBackend> {
    let backend = Arc::new(InMemoryMailBackend::new());
    backend.add_user("lumen", "senha-local");
    backend
}

async fn jwt() -> String {
    let (token, _) = lauda_server::auth::create_token("lumen", SECRET, 1).unwrap();
    token
}

async fn body_json(response: axum::response::Response) -> serde_json::Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn settings_auth_exige_autenticacao() {
    let app = app_router(backend(), SECRET);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/settings/auth")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn settings_auth_le_troca_e_recusa_invalida() {
    let app = app_router(backend(), SECRET);
    let token = jwt().await;

    // Leitura: nasce local.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/settings/auth")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body_json(response).await;
    assert_eq!(json["method"], "local");

    // Troca inválida (imap sem endpoint): 400 nomeando a variável, e
    // nada muda.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/settings/auth")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"method":"imap"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let msg = String::from_utf8_lossy(&bytes).to_string();
    assert!(
        msg.contains("LAUDA_AUTH_IMAP_URL") || msg.contains("LAUDA_AUTH_SMTP_URL"),
        "motivo deve nomear a variável: {msg}"
    );

    // Troca válida: ldap com URL — passa a valer na leitura seguinte.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/settings/auth")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"method":"ldap","ldap_url":"ldap://127.0.0.1:1","ldap_bind_template":"uid={user},ou=people"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/settings/auth")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let json = body_json(response).await;
    assert_eq!(json["method"], "ldap");
    assert_eq!(json["ldap_url"], "ldap://127.0.0.1:1");
    assert_eq!(json["ldap_bind_template"], "uid={user},ou=people");
}

#[tokio::test]
async fn login_segue_pela_base_local_padrao() {
    let app = app_router(backend(), SECRET);
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"lumen","password":"senha-local"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}
