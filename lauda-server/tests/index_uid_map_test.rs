//! lauda#321 — o mapa UID→arquivo é servido do índice: a busca e a
//! resolução UID→caixa não tocam o disco por consulta. Depois da ingestão,
//! os arquivos podem sumir do disco que a busca responde os mesmos
//! envelopes e o mesmo estado de sincronização, e a resolução do UID
//! continua achando a caixa pelo índice.

use std::sync::Arc;
use std::time::Duration;

use lauda_server::adapters::MaildirBackend;
use lauda_server::domain::ports::MailBackend;

fn write_msg(dir: &std::path::Path, filename: &str, subject: &str, body: &str, date: &str) {
    std::fs::create_dir_all(dir.join("cur")).unwrap();
    std::fs::create_dir_all(dir.join("new")).unwrap();
    std::fs::create_dir_all(dir.join("tmp")).unwrap();
    let content = format!(
        "From: remetente@2lp.in\nTo: dest@2lp.in\nSubject: {subject}\nDate: {date}\nContent-Type: text/plain; charset=utf-8\n\n{body}\n"
    );
    std::fs::write(dir.join("cur").join(filename), content).unwrap();
}

fn uidlist(dir: &std::path::Path, entries: &[(u32, &str)]) {
    let mut s = String::from("3 V1728000000 N100 Gabcdef\n");
    for (uid, file) in entries {
        s.push_str(&format!("{uid} :{file}\n"));
    }
    std::fs::write(dir.join("dovecot-uidlist"), s).unwrap();
}

async fn setup_indexed_backend() -> (tempfile::TempDir, Arc<MaildirBackend>) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();

    write_msg(
        &root,
        "1728000001.M1.test:2,S",
        "Relatorio mensal",
        "Segue o relatorio mensal de atividades.",
        "Mon, 05 Oct 2026 12:00:00 +0000",
    );
    write_msg(
        &root,
        "1728000002.M2.test:2,S",
        "Ata da reuniao",
        "Ata da reuniao do conselho de ontem.",
        "Tue, 06 Oct 2026 12:00:00 +0000",
    );
    uidlist(
        &root,
        &[(100, "1728000001.M1.test"), (101, "1728000002.M2.test")],
    );

    let backend = Arc::new(
        MaildirBackend::new(&root)
            .with_embedding_provider(lauda_index::DynamicEmbeddingProvider::new_fallback()),
    );
    backend.add_user("lumen", "senha-ficticia-de-teste");
    backend.clone().start_continuous_indexer(3600);

    let store = backend.sqlite_index().expect("sqlite_index deve existir");
    let mut ready = false;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if store.indexed_count("INBOX") == 2 {
            ready = true;
            break;
        }
    }
    assert!(ready, "INBOX deve ser indexada");
    (tmp, backend)
}

/// Apaga os arquivos de mensagem e esvazia o uidlist: o disco deixa de
/// saber de qualquer UID, e o cache de diretório é invalidado.
fn apagar_disco(root: &std::path::Path) {
    for name in ["1728000001.M1.test:2,S", "1728000002.M2.test:2,S"] {
        std::fs::remove_file(root.join("cur").join(name)).unwrap();
    }
    uidlist(root, &[]);
    MaildirBackend::invalidate_cache_static(root);
}

#[tokio::test]
async fn busca_serve_total_do_indice_mesmo_sem_arquivos() {
    let (tmp, backend) = setup_indexed_backend().await;
    let root = tmp.path().to_path_buf();

    let antes = backend
        .search_messages("lumen", "INBOX", "relatorio")
        .await
        .expect("busca antes deve responder");
    assert_eq!(antes.messages.len(), 1);
    assert_eq!(antes.sync_status.total_count, 2);
    assert_eq!(antes.sync_status.indexed_count, 2);

    apagar_disco(&root);

    let depois = backend
        .search_messages("lumen", "INBOX", "relatorio")
        .await
        .expect("busca depois deve responder só do índice");
    assert_eq!(depois.messages.len(), 1);
    assert_eq!(depois.messages[0].uid, antes.messages[0].uid);
    assert_eq!(
        depois.sync_status.total_count, 2,
        "o total vem do inventário no índice, não do disco"
    );
    assert_eq!(depois.sync_status.indexed_count, 2);
}

#[tokio::test]
async fn resolve_uid_inexistente_segue_nao_encontrado() {
    let (_tmp, backend) = setup_indexed_backend().await;

    // UID que não existe em caixa nenhuma: a resolução pelo índice
    // responde "nenhuma caixa" (NotFound), nunca conflito nem sucesso.
    let erro = backend
        .get_message("lumen", "All", 999)
        .await
        .expect_err("uid inexistente não resolve");
    let texto = erro.to_string();
    assert!(
        texto.contains("nenhuma caixa"),
        "uid ausente do inventário é não-encontrado; erro: {texto}"
    );
}

#[tokio::test]
async fn resolve_uid_pelo_indice_mesmo_sem_arquivos() {
    let (tmp, backend) = setup_indexed_backend().await;
    let root = tmp.path().to_path_buf();

    apagar_disco(&root);

    // A exibição em si precisa do arquivo (papel permitido do disco) e vai
    // falhar — mas a resolução UID→caixa, que é consulta, tem que achar a
    // INBOX pelo índice: o erro passa a ser "não encontrada na caixa INBOX",
    // nunca "não encontrada em nenhuma caixa".
    let erro = backend
        .get_message("lumen", "All", 100)
        .await
        .expect_err("sem arquivo, a exibição falha depois da resolução");
    let texto = erro.to_string();
    assert!(
        texto.contains("na caixa INBOX"),
        "a resolução devia achar a INBOX pelo índice; erro: {texto}"
    );
    assert!(
        !texto.contains("nenhuma caixa"),
        "a resolução não pode depender dos mapas do disco; erro: {texto}"
    );
}
