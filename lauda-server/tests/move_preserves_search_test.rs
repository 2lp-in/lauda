//! lauda#318 — mover uma mensagem não pode esvaziar o documento de busca
//! dela: a mensagem movida continua achável por BM25 na caixa de destino
//! e some da origem.
//!
//! Teste discriminante (vermelho no código atual): o `move_message`
//! regrava o destino com termos/doc_len/embeddings vazios, então a busca
//! no destino não encontra a mensagem movida. O segundo teste é guarda de
//! preservação: mensagem sem documento de índice continua ganhando o
//! envelope no destino (comportamento atual).

use lauda_server::adapters::MaildirBackend;
use lauda_server::domain::ports::MailBackend;

fn eml_com_corpo(from: &str, to: &str, subject: &str, date: &str, corpo: &str) -> String {
    format!(
        "From: {from}\nTo: {to}\nSubject: {subject}\nDate: {date}\nContent-Type: text/plain; charset=utf-8\n\n{corpo}\n"
    )
}

fn write_inbox(root: &std::path::Path, seq: u32, uid: u32, flags: &str, content: &str) {
    let fname = format!("1728000{seq:03}.M123P456.test:2,{flags}");
    std::fs::write(root.join("cur").join(&fname), content).unwrap();
    let uidlist = root.join("dovecot-uidlist");
    let mut cur = std::fs::read_to_string(&uidlist)
        .unwrap_or_else(|_| "3 V1728000000 N100 Gabcdef\n".to_string());
    cur.push_str(&format!("{uid} :1728000{seq:03}.M123P456.test\n"));
    std::fs::write(&uidlist, cur).unwrap();
}

fn backend_with_inbox() -> (tempfile::TempDir, MaildirBackend) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    std::fs::create_dir_all(root.join("cur")).unwrap();
    std::fs::create_dir_all(root.join("new")).unwrap();
    let backend = MaildirBackend::new(&root)
        .with_embedding_provider(lauda_index::DynamicEmbeddingProvider::new_fallback());
    backend.add_user("lumen", "senha-ficticia-de-teste");
    (tmp, backend)
}

#[tokio::test]
async fn movida_continua_achavel_por_bm25_no_destino() {
    // A indexação completa (termos do corpo + embeddings) é do indexador
    // contínuo: o primeiro ciclo roda na partida e o seguinte só depois
    // do intervalo — intervalo de 1h deixa a janela da prova determinística,
    // sem o indexador reparar a mensagem movida no meio do teste.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    std::fs::create_dir_all(root.join("cur")).unwrap();
    std::fs::create_dir_all(root.join("new")).unwrap();
    write_inbox(
        &root,
        1,
        100,
        "",
        &eml_com_corpo(
            "a@2lp.in",
            "l@lohn.in",
            "Receita da casa",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "O jerimum vai ao forno com alecrim por quarenta minutos.",
        ),
    );
    let backend = std::sync::Arc::new(
        MaildirBackend::new(&root)
            .with_embedding_provider(lauda_index::DynamicEmbeddingProvider::new_fallback()),
    );
    backend.add_user("lumen", "senha-ficticia-de-teste");
    backend.clone().start_continuous_indexer(3600);

    // Prontidão: a busca acha a mensagem na INBOX (termos já indexados).
    let mut pronta = false;
    for _ in 0..200 {
        let r = backend
            .search_messages("lumen", "INBOX", "jerimum")
            .await
            .unwrap();
        if r.messages.iter().any(|m| m.subject == "Receita da casa") {
            pronta = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(
        pronta,
        "a mensagem indexada tem que aparecer na busca da INBOX"
    );

    backend
        .move_message("lumen", "INBOX", "Archive", 100)
        .await
        .unwrap();

    // Sem nova espera: quem carrega a carga é o mover, não o indexador.
    let destino = backend
        .search_messages("lumen", "Archive", "jerimum")
        .await
        .unwrap();
    assert!(
        destino
            .messages
            .iter()
            .any(|m| m.subject == "Receita da casa"),
        "depois de mover, a busca tem que achar a mensagem no destino: {:?}",
        destino
            .messages
            .iter()
            .map(|m| &m.subject)
            .collect::<Vec<_>>()
    );

    let origem = backend
        .search_messages("lumen", "INBOX", "jerimum")
        .await
        .unwrap();
    assert!(
        origem
            .messages
            .iter()
            .all(|m| m.subject != "Receita da casa"),
        "a origem não acha mais a mensagem movida"
    );
}

#[tokio::test]
async fn movida_sem_documento_de_indice_ganha_o_envelope_no_destino() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    // Sem sync: a mensagem existe no disco, mas nunca foi indexada.
    write_inbox(
        root,
        1,
        100,
        "",
        &eml_com_corpo(
            "a@2lp.in",
            "l@lohn.in",
            "Ainda nao indexada",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "Corpo qualquer.",
        ),
    );

    backend
        .move_message("lumen", "INBOX", "Archive", 100)
        .await
        .unwrap();

    let lista = backend
        .list_messages("lumen", "Archive", None, None)
        .await
        .unwrap();
    assert_eq!(lista.len(), 1, "o envelope aparece na listagem do destino");
    assert_eq!(lista[0].subject, "Ainda nao indexada");
}
