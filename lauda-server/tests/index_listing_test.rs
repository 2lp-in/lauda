//! lauda#313 — listagens (`list_mailboxes`/`list_messages`) servidas do
//! índice SQLite, sem varredura do Maildir por pedido (regra do #315).
//!
//! Testes discriminantes (vermelhos no código atual, que lê do disco):
//! divergência disco×índice não aparece na listagem; índice indisponível
//! é erro alto. Os demais são guardas de preservação do contrato
//! (ordem, paginação, campos, flags, crypto) que a troca de fonte não
//! pode quebrar.

use lauda_server::adapters::MaildirBackend;
use lauda_server::domain::ports::MailBackend;

fn eml(from: &str, to: &str, subject: &str, date: &str, extra_headers: &str) -> String {
    format!(
        "From: {from}\nTo: {to}\nSubject: {subject}\nDate: {date}\n{extra_headers}Content-Type: text/plain; charset=utf-8\n\nCorpo de {subject}\n"
    )
}

/// Escreve uma mensagem na INBOX do maildir temporário e devolve o nome
/// do arquivo. `flags` é o sufixo maildir (ex.: "S" lida, "SF" lida e
/// marcada, "" não lida).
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
    let backend = MaildirBackend::new(&root);
    backend.add_user("lumen", "senha-ficticia-de-teste");
    (tmp, backend)
}

#[tokio::test]
async fn contadores_vem_do_indice_nao_do_disco() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "Um",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "",
        ),
    );
    write_inbox(
        root,
        2,
        101,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "Dois",
            "Mon, 05 Oct 2026 11:00:00 +0000",
            "",
        ),
    );
    write_inbox(
        root,
        3,
        102,
        "S",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "Tres",
            "Mon, 05 Oct 2026 12:00:00 +0000",
            "",
        ),
    );
    backend.sync_all_mailboxes_once().await;

    let boxes = backend.list_mailboxes("lumen").await.unwrap();
    let inbox = boxes.iter().find(|m| m.name == "INBOX").unwrap();
    assert_eq!(inbox.total_messages, 3);
    assert_eq!(inbox.unread_messages, 2);

    // Diverge o disco SEM ingerir: entra um arquivo novo e some um
    // indexado. A listagem lê o índice — nada muda.
    write_inbox(
        root,
        4,
        103,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "Quatro",
            "Mon, 05 Oct 2026 13:00:00 +0000",
            "",
        ),
    );
    std::fs::remove_file(root.join("cur").join("1728000001.M123P456.test:2,")).unwrap();

    let boxes = backend.list_mailboxes("lumen").await.unwrap();
    let inbox = boxes.iter().find(|m| m.name == "INBOX").unwrap();
    assert_eq!(
        inbox.total_messages, 3,
        "contador segue o índice, não o disco"
    );
    assert_eq!(inbox.unread_messages, 2);

    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    assert_eq!(msgs.len(), 3);
    assert!(msgs.iter().all(|m| m.subject != "Quatro"));
}

#[tokio::test]
async fn envelopes_ordem_uid_desc_e_paginacao() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    for i in 1..=5u32 {
        write_inbox(
            root,
            i,
            100 + i,
            "",
            &eml(
                "a@2lp.in",
                "l@lohn.in",
                &format!("Msg {i}"),
                "Mon, 05 Oct 2026 10:00:00 +0000",
                "",
            ),
        );
    }
    backend.sync_all_mailboxes_once().await;

    let all = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 5);
    for w in all.windows(2) {
        assert!(w[0].uid > w[1].uid, "ordem uid DESC");
    }

    let p1 = backend
        .list_messages("lumen", "INBOX", Some(2), Some(0))
        .await
        .unwrap();
    let p2 = backend
        .list_messages("lumen", "INBOX", Some(2), Some(2))
        .await
        .unwrap();
    let p3 = backend
        .list_messages("lumen", "INBOX", Some(2), Some(4))
        .await
        .unwrap();
    assert_eq!(p1.len(), 2);
    assert_eq!(p2.len(), 2);
    assert_eq!(p3.len(), 1);
    let uids: Vec<u32> = [p1, p2, p3].concat().iter().map(|m| m.uid).collect();
    assert_eq!(uids, all.iter().map(|m| m.uid).collect::<Vec<_>>());
}

#[tokio::test]
async fn envelope_campos_destinatarios_e_thread() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "orig@2lp.in",
            "dest@2lp.in",
            "Base",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "Message-ID: <m1@2lp.in>\nCc: copia@2lp.in\n",
        ),
    );
    write_inbox(
        root,
        2,
        101,
        "",
        &eml(
            "dest@2lp.in",
            "orig@2lp.in",
            "Re: Base",
            "Mon, 05 Oct 2026 11:00:00 +0000",
            "Message-ID: <m2@2lp.in>\nIn-Reply-To: <m1@2lp.in>\nReferences: <m1@2lp.in>\n",
        ),
    );
    backend.sync_all_mailboxes_once().await;

    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    assert_eq!(msgs.len(), 2);
    let base = msgs.iter().find(|m| m.subject == "Base").unwrap();
    assert_eq!(base.to.as_deref(), Some("dest@2lp.in"));
    assert_eq!(base.cc.as_deref(), Some("copia@2lp.in"));
    assert_eq!(base.message_id.as_deref(), Some("<m1@2lp.in>"));
    let reply = msgs.iter().find(|m| m.subject == "Re: Base").unwrap();
    assert_eq!(reply.in_reply_to.as_deref(), Some("<m1@2lp.in>"));
    assert!(base.thread_id.is_some());
    assert_eq!(base.thread_id, reply.thread_id, "resposta na mesma thread");
}

#[tokio::test]
async fn caixa_all_agrega_do_indice_com_origem() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    std::fs::create_dir_all(root.join(".Sent").join("cur")).unwrap();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "DaInbox",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "",
        ),
    );
    std::fs::write(
        root.join(".Sent")
            .join("cur")
            .join("1728000009.M123P456.test:2,S"),
        eml(
            "l@lohn.in",
            "b@2lp.in",
            "DaSent",
            "Tue, 06 Oct 2026 10:00:00 +0000",
            "",
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".Sent").join("dovecot-uidlist"),
        "3 V1728000000 N100 Gabcdef\n200 :1728000009.M123P456.test\n",
    )
    .unwrap();
    backend.sync_all_mailboxes_once().await;

    let all = backend
        .list_messages("lumen", "All", None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    // Mais nova primeiro (ordem por data do contrato do All).
    assert_eq!(all[0].subject, "DaSent");
    assert_eq!(all[0].mailbox.as_deref(), Some("Sent"));
    assert_eq!(all[1].subject, "DaInbox");
    assert_eq!(all[1].mailbox.as_deref(), Some("INBOX"));
}

#[tokio::test]
async fn marcada_atualiza_o_indice_e_a_listagem() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "Estrela",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "",
        ),
    );
    backend.sync_all_mailboxes_once().await;

    backend
        .mark_message_flagged("lumen", "INBOX", 100, true)
        .await
        .unwrap();
    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    assert!(msgs[0].is_flagged, "flagged aparece na listagem do índice");

    backend
        .mark_message_flagged("lumen", "INBOX", 100, false)
        .await
        .unwrap();
    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    assert!(!msgs[0].is_flagged);
}

#[tokio::test]
async fn movida_preserva_flags_e_anexo_na_listagem() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    // Não lida, marcada, multipart/mixed (anexo pelo heurístico vigente).
    let content = "From: a@2lp.in\nTo: l@lohn.in\nSubject: ComAnexo\nDate: Mon, 05 Oct 2026 10:00:00 +0000\nContent-Type: multipart/mixed; boundary=\"x\"\n\n--x\nContent-Type: text/plain\n\nola\n--x\nContent-Type: application/pdf\nContent-Disposition: attachment; filename=\"a.pdf\"\n\nJVBERi0=\n--x--\n";
    write_inbox(root, 1, 100, "F", content);
    backend.sync_all_mailboxes_once().await;

    backend
        .move_message("lumen", "INBOX", "Trash", 100)
        .await
        .unwrap();
    let msgs = backend
        .list_messages("lumen", "Trash", None, None)
        .await
        .unwrap();
    assert_eq!(msgs.len(), 1);
    assert!(!msgs[0].is_read, "movida não nasce lida no índice");
    assert!(msgs[0].is_flagged, "movida preserva a marca");
    assert!(msgs[0].has_attachments, "movida preserva o anexo");
}

#[tokio::test]
async fn reconciliacao_repara_flags_divergentes() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "S",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "Lida",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "",
        ),
    );
    backend.sync_all_mailboxes_once().await;

    // Corrompe o índice como o move antigo fazia (flags divergentes do disco).
    let store =
        lauda_server::adapters::sqlite_index::SqliteIndexStore::open(root.join(".lauda_index.db"))
            .unwrap();
    {
        let conn = store.raw_connection();
        conn.execute(
            "UPDATE indexed_documents SET is_read = 0 WHERE mailbox = 'INBOX' AND uid = 100",
            [],
        )
        .unwrap();
    }
    drop(store);

    let boxes = backend.list_mailboxes("lumen").await.unwrap();
    let inbox = boxes.iter().find(|m| m.name == "INBOX").unwrap();
    assert_eq!(
        inbox.unread_messages, 1,
        "antes do reparo, o índice divergente aparece"
    );

    backend.sync_all_mailboxes_once().await;

    let boxes = backend.list_mailboxes("lumen").await.unwrap();
    let inbox = boxes.iter().find(|m| m.name == "INBOX").unwrap();
    assert_eq!(
        inbox.unread_messages, 0,
        "reconciliação reparou a flag pelo disco"
    );
}

#[tokio::test]
async fn crypto_aparece_no_envelope_da_listagem() {
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "ComAutocrypt",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "Autocrypt: addr=a@2lp.in; type=p; prefer-encrypt=mutual; keydata=AAAA\n",
        ),
    );
    write_inbox(
        root,
        2,
        101,
        "",
        &eml(
            "b@2lp.in",
            "l@lohn.in",
            "Decifrada",
            "Mon, 05 Oct 2026 11:00:00 +0000",
            "X-Ishcondidim-Decrypted: verified=pass\n",
        ),
    );
    backend.sync_all_mailboxes_once().await;

    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    let ac = msgs.iter().find(|m| m.subject == "ComAutocrypt").unwrap();
    let meta = ac
        .crypto_meta
        .as_ref()
        .expect("crypto_meta presente (autocrypt)");
    assert!(meta.has_autocrypt);
    let dec = msgs.iter().find(|m| m.subject == "Decifrada").unwrap();
    let meta = dec
        .crypto_meta
        .as_ref()
        .expect("crypto_meta presente (ishcondidim)");
    assert!(meta.is_encrypted);
    assert_eq!(
        meta.signature_status,
        lauda_types::message::SignatureStatus::Valid
    );
    let plain = msgs.iter().find(|m| m.subject == "ComAutocrypt").unwrap();
    assert!(!plain.is_read);
}

#[tokio::test]
async fn sem_indice_listagem_e_erro_alto() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("cur")).unwrap();
    // Um diretório no lugar do arquivo do banco faz a abertura falhar:
    // o backend fica sem índice e a listagem tem que errar alto,
    // nunca degradar para varredura de disco em silêncio.
    std::fs::create_dir_all(root.join(".lauda_index.db")).unwrap();
    let backend = MaildirBackend::new(root);
    backend.add_user("lumen", "senha-ficticia-de-teste");
    assert!(backend.list_mailboxes("lumen").await.is_err());
    assert!(
        backend
            .list_messages("lumen", "INBOX", None, None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn backfill_crypto_preenche_documentos_antigos() {
    // #313, fase 7: os documentos indexados antes de as colunas crypto_*
    // existirem têm os sinais NULL; o backfill de subida os preenche a
    // partir dos cabeçalhos em disco. Fixture grava os documentos direto
    // na store (sem crypto) e chama o backfill pela API pública.
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "AntigaAutocrypt",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "Autocrypt: addr=a@2lp.in; type=p; prefer-encrypt=mutual; keydata=AAAA\n",
        ),
    );
    // O cabeçalho decisivo fica além de 1280 bytes de enchimento: um
    // limite de leitura curto demais (mutante do 256 * 1024) o perde.
    let pad = "a".repeat(3000);
    write_inbox(
        root,
        2,
        101,
        "",
        &eml(
            "b@2lp.in",
            "l@lohn.in",
            "AntigaDecifrada",
            "Mon, 05 Oct 2026 11:00:00 +0000",
            &format!("X-Pad: {pad}\nX-Ishcondidim-Decrypted: verified=pass\n"),
        ),
    );
    {
        let store = lauda_server::adapters::sqlite_index::SqliteIndexStore::open(
            root.join(".lauda_index.db"),
        )
        .unwrap();
        // O `has_autocrypt` é coluna anterior (#179, com backfill
        // próprio): o documento com Autocrypt já o traz preenchido; o
        // que falta nos dois é só o trio crypto_* deste ciclo.
        for (uid, subject, autocrypt) in [
            (100, "AntigaAutocrypt", true),
            (101, "AntigaDecifrada", false),
        ] {
            let doc = lauda_index::IndexedDoc {
                uid,
                mailbox: "INBOX".to_string(),
                sender: "a@2lp.in".to_string(),
                subject: subject.to_string(),
                date: "2026-10-05T12:00:00Z".to_string(),
                is_read: false,
                is_flagged: false,
                has_attachments: false,
                subject_terms: Default::default(),
                sender_terms: Default::default(),
                term_frequencies: Default::default(),
                doc_len: 0,
                recipients_to: "l@lohn.in".to_string(),
                recipients_cc: String::new(),
                segment_embeddings: Vec::new(),
            };
            store
                .save_document_full("INBOX", &doc, 0, autocrypt)
                .unwrap();
        }
    }

    let filled = backend.backfill_crypto_once().await;
    assert_eq!(filled, 2, "os dois documentos antigos preenchidos");

    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    let ac = msgs
        .iter()
        .find(|m| m.subject == "AntigaAutocrypt")
        .unwrap();
    assert!(
        ac.crypto_meta
            .as_ref()
            .expect("crypto presente")
            .has_autocrypt
    );
    let dec = msgs
        .iter()
        .find(|m| m.subject == "AntigaDecifrada")
        .unwrap();
    let meta = dec.crypto_meta.as_ref().expect("crypto presente");
    assert!(meta.is_encrypted);
    assert_eq!(
        meta.signature_status,
        lauda_types::message::SignatureStatus::Valid
    );
}

#[tokio::test]
async fn nomes_de_caixa_em_minusculas_caem_na_caixa_canonica() {
    // #313, fase 7: o nome canônico é a chave do índice — mover pra
    // "sent" minúsculo e listar "Sent" tem que achar a mensagem (sem a
    // canonicalização, o documento nasce sob a grafia errada e some).
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    for (seq, uid) in [(1, 100), (2, 101), (3, 102), (4, 103)] {
        write_inbox(
            root,
            seq,
            uid,
            "",
            &eml(
                "a@2lp.in",
                "l@lohn.in",
                &format!("Msg{uid}"),
                "Mon, 05 Oct 2026 10:00:00 +0000",
                "",
            ),
        );
    }
    backend.sync_all_mailboxes_once().await;

    // A consulta também canonicaliza: "inbox" acha a INBOX.
    let inbox = backend
        .list_messages("lumen", "inbox", None, None)
        .await
        .unwrap();
    assert_eq!(inbox.len(), 4);

    backend
        .move_message("lumen", "INBOX", "sent", 100)
        .await
        .unwrap();
    backend
        .move_message("lumen", "INBOX", "drafts", 101)
        .await
        .unwrap();
    backend
        .move_message("lumen", "INBOX", "trash", 102)
        .await
        .unwrap();
    backend
        .move_message("lumen", "INBOX", "junk", 103)
        .await
        .unwrap();

    // O uid no destino é o do mapa da caixa de destino; a identidade da
    // mensagem aqui é o assunto.
    for (caixa, uid) in [
        ("Sent", 100),
        ("Drafts", 101),
        ("Trash", 102),
        ("Junk", 103),
    ] {
        let msgs = backend
            .list_messages("lumen", caixa, None, None)
            .await
            .unwrap();
        assert!(
            msgs.iter().any(|m| m.subject == format!("Msg{uid}")),
            "Msg{uid} aparece na listagem de {caixa}"
        );
    }
}

#[tokio::test]
async fn anexo_heuristico_so_em_multipart_nao_alternativo() {
    // #313, fase 7: o heurístico da listagem (o mesmo do código antigo)
    // é multipart E não-alternativo. Texto puro e multipart/alternative
    // movidos NÃO ganham has_attachments.
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "Pura",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "",
        ),
    );
    let alternativa = "From: a@2lp.in\nTo: l@lohn.in\nSubject: Alternativa\nDate: Mon, 05 Oct 2026 11:00:00 +0000\nContent-Type: multipart/alternative; boundary=\"bb\"\n\n--bb\nContent-Type: text/plain\n\ntexto\n--bb\nContent-Type: text/html\n\n<p>texto</p>\n--bb--\n";
    write_inbox(root, 2, 101, "", alternativa);
    backend.sync_all_mailboxes_once().await;

    backend
        .move_message("lumen", "INBOX", "Trash", 100)
        .await
        .unwrap();
    backend
        .move_message("lumen", "INBOX", "Trash", 101)
        .await
        .unwrap();

    let msgs = backend
        .list_messages("lumen", "Trash", None, None)
        .await
        .unwrap();
    let pura = msgs.iter().find(|m| m.subject == "Pura").unwrap();
    assert!(!pura.has_attachments, "texto puro não tem anexo");
    let alt = msgs.iter().find(|m| m.subject == "Alternativa").unwrap();
    assert!(!alt.has_attachments, "multipart/alternative não tem anexo");
}

#[tokio::test]
async fn crypto_meta_ausente_sem_sinais_e_presente_so_com_autocrypt() {
    // #313, fase 7: sem sinal nenhum, o envelope não carrega crypto;
    // com só o Autocrypt (documento examinado, crypto_present = 0),
    // carrega — o sinal antigo não se perde.
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    write_inbox(
        root,
        1,
        100,
        "",
        &eml(
            "a@2lp.in",
            "l@lohn.in",
            "SemCrypto",
            "Mon, 05 Oct 2026 10:00:00 +0000",
            "",
        ),
    );
    backend.sync_all_mailboxes_once().await;
    {
        let store = lauda_server::adapters::sqlite_index::SqliteIndexStore::open(
            root.join(".lauda_index.db"),
        )
        .unwrap();
        let doc = lauda_index::IndexedDoc {
            uid: 102,
            mailbox: "INBOX".to_string(),
            sender: "a@2lp.in".to_string(),
            subject: "SoAutocrypt".to_string(),
            date: "2026-10-05T12:00:00Z".to_string(),
            is_read: false,
            is_flagged: false,
            has_attachments: false,
            subject_terms: Default::default(),
            sender_terms: Default::default(),
            term_frequencies: Default::default(),
            doc_len: 0,
            recipients_to: "l@lohn.in".to_string(),
            recipients_cc: String::new(),
            segment_embeddings: Vec::new(),
        };
        store.save_document_full("INBOX", &doc, 0, true).unwrap();
        // Examinado, sem meta de criptografia: crypto_present = 0.
        store.save_crypto_metadata("INBOX", 102, None).unwrap();
        // Assinatura inválida gravada: o envelope reconstrói o status.
        let mut doc_inv = doc.clone();
        doc_inv.uid = 103;
        doc_inv.subject = "AssinaturaInvalida".to_string();
        store
            .save_document_full("INBOX", &doc_inv, 0, false)
            .unwrap();
        let meta_inv = lauda_types::message::CryptoMeta {
            is_encrypted: true,
            signature_status: lauda_types::message::SignatureStatus::Invalid,
            signer_key_id: None,
            verified_sender: None,
            security_word: None,
            has_autocrypt: false,
        };
        store
            .save_crypto_metadata("INBOX", 103, Some(&meta_inv))
            .unwrap();
    }

    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    let plain = msgs.iter().find(|m| m.subject == "SemCrypto").unwrap();
    assert!(plain.crypto_meta.is_none(), "sem sinais, sem crypto_meta");
    let ac = msgs.iter().find(|m| m.subject == "SoAutocrypt").unwrap();
    let meta = ac.crypto_meta.as_ref().expect("autocrypt basta");
    assert!(meta.has_autocrypt);
    assert!(!meta.is_encrypted);
    let inv = msgs
        .iter()
        .find(|m| m.subject == "AssinaturaInvalida")
        .unwrap();
    let meta = inv.crypto_meta.as_ref().expect("crypto presente");
    assert!(meta.is_encrypted);
    assert_eq!(
        meta.signature_status,
        lauda_types::message::SignatureStatus::Invalid
    );
}

#[tokio::test]
async fn thread_id_da_coluna_quando_presente_e_recalculado_quando_vazio() {
    // #313, fase 7: thread_id gravado na coluna é o do envelope; coluna
    // vazia recalcula pelos metadados (mesmo resultado do documento
    // cuja coluna nunca foi preenchida).
    let (_tmp, backend) = backend_with_inbox();
    let root = _tmp.path();
    {
        let store = lauda_server::adapters::sqlite_index::SqliteIndexStore::open(
            root.join(".lauda_index.db"),
        )
        .unwrap();
        for uid in [100, 101] {
            let doc = lauda_index::IndexedDoc {
                uid,
                mailbox: "INBOX".to_string(),
                sender: "a@2lp.in".to_string(),
                subject: format!("T{uid}"),
                date: "2026-10-05T12:00:00Z".to_string(),
                is_read: false,
                is_flagged: false,
                has_attachments: false,
                subject_terms: Default::default(),
                sender_terms: Default::default(),
                term_frequencies: Default::default(),
                doc_len: 0,
                recipients_to: "l@lohn.in".to_string(),
                recipients_cc: String::new(),
                segment_embeddings: Vec::new(),
            };
            store.save_document_full("INBOX", &doc, 0, false).unwrap();
        }
        store
            .save_thread_metadata("INBOX", 100, Some("<raiz@x>"), None, &[], "tid-gravado")
            .unwrap();
        store
            .save_thread_metadata("INBOX", 101, Some("<raiz@x>"), None, &[], "")
            .unwrap();
    }

    let msgs = backend
        .list_messages("lumen", "INBOX", None, None)
        .await
        .unwrap();
    let gravado = msgs.iter().find(|m| m.subject == "T100").unwrap();
    assert_eq!(gravado.thread_id.as_deref(), Some("tid-gravado"));
    let vazio = msgs.iter().find(|m| m.subject == "T101").unwrap();
    assert!(
        vazio.thread_id.as_deref().is_some_and(|t| !t.is_empty()),
        "thread recalculada não é vazia"
    );
}
