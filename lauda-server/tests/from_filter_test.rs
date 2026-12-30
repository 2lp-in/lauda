//! lauda#316 — a busca GLOBAL precisa cobrir as pastas customizadas que
//! o índice tem: a mensagem de noreply@codeberg.org mora em
//! Forjas/Codeberg (movida já indexada, como na produção) e o
//! `from:codeberg.org` global precisa devolvê-la.

use std::sync::Arc;
use std::time::Duration;

use lauda_server::adapters::MaildirBackend;
use lauda_server::domain::ports::MailBackend;

fn write_msg(
    dir: &std::path::Path,
    filename: &str,
    from: &str,
    subject: &str,
    body: &str,
    date: &str,
) {
    std::fs::create_dir_all(dir.join("cur")).unwrap();
    std::fs::create_dir_all(dir.join("new")).unwrap();
    std::fs::create_dir_all(dir.join("tmp")).unwrap();
    let content = format!(
        "From: {from}\nTo: dest@2lp.in\nSubject: {subject}\nDate: {date}\nContent-Type: text/plain; charset=utf-8\n\n{body}\n"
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

#[tokio::test]
async fn busca_global_encontra_remetente_em_pasta_customizada() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    write_msg(
        &root,
        "1728000001.M1.test:2,S",
        "Val Packett <noreply@codeberg.org>",
        "Notificacao do projeto",
        "Uma notificacao qualquer do projeto.",
        "Fri, 29 Mar 2024 12:00:00 +0000",
    );
    write_msg(
        &root,
        "1728000002.M2.test:2,S",
        "Suporte <atendimento@unifahe.edu.br>",
        "Aviso da faculdade",
        "Um aviso qualquer da faculdade.",
        "Thu, 10 Sep 2026 12:00:00 +0000",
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

    // O caminho da produção: a mensagem é movida já indexada pra pasta
    // customizada (a varredura retroativa das Forjas fez exatamente isso).
    backend
        .create_mailbox("lumen", "Forjas/Codeberg")
        .await
        .expect("cria a pasta customizada");
    backend
        .move_message("lumen", "INBOX", "Forjas/Codeberg", 100)
        .await
        .expect("move a mensagem indexada");

    // Controle 1: na caixa única, a mensagem aparece — o documento está
    // no índice, sob a pasta.
    let na_caixa = backend
        .search_messages("lumen", "Forjas/Codeberg", "from:codeberg.org")
        .await
        .expect("a busca na caixa responde");
    assert_eq!(na_caixa.messages.len(), 1, "a caixa única encontra");

    // O defeito: na busca GLOBAL, a mesma consulta devolve 0, porque a
    // global só itera as 6 caixas padrão.
    let global = backend
        .search_messages("lumen", "All", "from:codeberg.org")
        .await
        .expect("a busca global responde");
    assert_eq!(
        global.messages.len(),
        1,
        "a busca global encontra o remetente na pasta customizada"
    );
    // A uid muda na caixa de destino (uid é por caixa); quem identifica
    // a mensagem aqui é o remetente.
    assert!(
        global.messages[0].sender.contains("noreply@codeberg.org"),
        "a mensagem achada é a do codeberg: {}",
        global.messages[0].sender
    );

    // Controle 2: o remetente da INBOX segue achado na global.
    let global_inbox = backend
        .search_messages("lumen", "All", "from:unifahe.edu.br")
        .await
        .expect("a busca global responde");
    assert_eq!(global_inbox.messages.len(), 1);
    assert_eq!(global_inbox.messages[0].uid, 101);
}
