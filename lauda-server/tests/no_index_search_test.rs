//! lauda#322 — sem índice, a busca NÃO cai em varredura de disco:
//! devolve erro alto e nomeado (guarda 2 do #315). O backend do cenário
//! nasce sem store porque um diretório ocupa o lugar do arquivo
//! `.lauda_index.db`, e a abertura do SQLite falha na construção.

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

fn caixa_com_mensagens(root: &std::path::Path) {
    write_msg(
        root,
        "1728000001.M1.test:2,S",
        "Relatorio mensal",
        "Segue o relatorio mensal de atividades.",
        "Mon, 05 Oct 2026 12:00:00 +0000",
    );
    write_msg(
        root,
        "1728000002.M2.test:2,S",
        "Ata da reuniao",
        "Ata da reuniao do conselho de ontem.",
        "Tue, 06 Oct 2026 12:00:00 +0000",
    );
    uidlist(
        root,
        &[(100, "1728000001.M1.test"), (101, "1728000002.M2.test")],
    );
}

#[tokio::test]
async fn busca_sem_indice_devolve_erro_alto_sem_varrer_disco() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    caixa_com_mensagens(&root);

    // Sabota a abertura do índice: um diretório no lugar do arquivo faz
    // o SqliteIndexStore::open falhar e o backend nasce sem store.
    std::fs::create_dir(root.join(".lauda_index.db")).unwrap();
    let backend = MaildirBackend::new(&root)
        .with_embedding_provider(lauda_index::DynamicEmbeddingProvider::new_fallback());
    backend.add_user("lumen", "senha-ficticia-de-teste");
    assert!(
        backend.sqlite_index().is_none(),
        "a fixture precisa nascer sem índice"
    );

    // Consulta com termo, consulta vazia, caixa única e caixa global:
    // todas devolvem o erro nomeado. Se qualquer varredura de disco
    // acontecesse, a busca responderia com as mensagens da caixa —
    // o erro alto é a prova de que nenhuma listagem ocorreu.
    for (mailbox, query) in [
        ("INBOX", "relatorio"),
        ("INBOX", ""),
        ("All", "relatorio"),
        ("All", ""),
    ] {
        let erro = backend
            .search_messages("lumen", mailbox, query)
            .await
            .expect_err("sem índice, a busca não responde — ela erra alto");
        let texto = erro.to_string();
        assert!(
            texto.contains("índice indisponível: busca exige o índice"),
            "o erro é o da própria busca, nomeando o índice ausente \
             ({mailbox}/{query:?}); erro: {texto}"
        );
    }
}

#[tokio::test]
async fn busca_com_indice_integro_segue_respondendo() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    caixa_com_mensagens(&root);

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

    let res = backend
        .search_messages("lumen", "INBOX", "relatorio")
        .await
        .expect("com índice íntegro, a busca responde como hoje");
    assert_eq!(res.messages.len(), 1);
    assert_eq!(res.sync_status.total_count, 2);
}
