//! lauda#318 — a transferência do documento no repositório
//! (`SqliteIndexStore::move_document`) carrega termos, `doc_len` e
//! embeddings da origem pro destino, numa transação só.
//!
//! No código atual este arquivo nem compila: o método não existe — é a
//! forma vermelha dele. Com a implementação, os dois testes passam.

use std::collections::{HashMap, HashSet};

use lauda_index::IndexedDoc;
use lauda_server::adapters::sqlite_index::SqliteIndexStore;
use urupema::domain::SegmentKind;

fn doc(uid: u32, mailbox: &str) -> IndexedDoc {
    let mut term_frequencies = HashMap::new();
    term_frequencies.insert("jerimum".to_string(), 3);
    term_frequencies.insert("forno".to_string(), 1);
    IndexedDoc {
        uid,
        mailbox: mailbox.to_string(),
        sender: "a@2lp.in".to_string(),
        subject: "Receita da casa".to_string(),
        date: "2026-10-05T10:00:00Z".to_string(),
        is_read: false,
        is_flagged: false,
        has_attachments: false,
        recipients_to: "l@lohn.in".to_string(),
        recipients_cc: String::new(),
        subject_terms: HashSet::new(),
        sender_terms: HashSet::new(),
        term_frequencies,
        doc_len: 42,
        segment_embeddings: vec![(SegmentKind::Body, vec![0.25, 0.5, 0.75, 1.0])],
    }
}

#[test]
fn move_document_carrega_a_carga_de_busca() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SqliteIndexStore::open(tmp.path().join("idx.db")).unwrap();
    store
        .save_document_full("INBOX", &doc(7, "INBOX"), 0, false)
        .unwrap();

    // O envelope do destino é fresco (flags do arquivo); a carga vem da origem.
    let mut envelope = doc(9, "Archive");
    envelope.is_read = true;
    envelope.term_frequencies = HashMap::new();
    envelope.doc_len = 0;
    envelope.segment_embeddings = Vec::new();

    let carried = store
        .move_document("INBOX", 7, "Archive", &envelope, false)
        .unwrap();
    assert!(
        carried,
        "havia documento de origem: a carga foi transferida"
    );

    let achados = store.search_bm25("Archive", "jerimum", 10).unwrap();
    assert_eq!(achados.len(), 1, "BM25 acha o termo no destino");
    assert_eq!(achados[0].uid, 9);
    let origem = store.search_bm25("INBOX", "jerimum", 10).unwrap();
    assert_eq!(origem.len(), 0, "BM25 não acha mais o termo na origem");

    let indice = store.load_mailbox_index("Archive").unwrap();
    let movido = indice
        .documents()
        .get(&9)
        .expect("documento presente no índice em memória do destino");
    assert_eq!(movido.doc_len, 42, "doc_len carregado da origem");
    assert_eq!(
        movido.term_frequencies.get("jerimum"),
        Some(&3),
        "frequências carregadas da origem"
    );
    assert_eq!(
        movido.segment_embeddings.len(),
        1,
        "embeddings carregados da origem"
    );
    assert_eq!(movido.segment_embeddings[0].1, vec![0.25, 0.5, 0.75, 1.0]);
}

#[test]
fn move_document_sem_origem_grava_so_o_envelope() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SqliteIndexStore::open(tmp.path().join("idx.db")).unwrap();

    let carried = store
        .move_document("INBOX", 7, "Archive", &doc(9, "Archive"), false)
        .unwrap();
    assert!(!carried, "sem documento de origem, nada foi transferido");

    let caixas = store.mailbox_counts().unwrap();
    let archive = caixas.iter().find(|(nome, _, _)| nome == "Archive");
    assert_eq!(
        archive.map(|(_, total, _)| *total),
        Some(1),
        "o envelope do destino foi gravado mesmo sem origem"
    );
}

#[test]
fn move_document_mesma_caixa_uid_novo_apaga_a_origem() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SqliteIndexStore::open(tmp.path().join("idx.db")).unwrap();
    store
        .save_document_full("INBOX", &doc(7, "INBOX"), 0, false)
        .unwrap();

    let carried = store
        .move_document("INBOX", 7, "INBOX", &doc(9, "INBOX"), false)
        .unwrap();
    assert!(carried);

    let achados = store.search_bm25("INBOX", "jerimum", 10).unwrap();
    assert_eq!(achados.len(), 1, "só o destino responde na mesma caixa");
    assert_eq!(achados[0].uid, 9, "a origem (uid 7) foi apagada");
}

#[test]
fn move_document_outra_caixa_mesmo_uid_apaga_a_origem() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SqliteIndexStore::open(tmp.path().join("idx.db")).unwrap();
    store
        .save_document_full("INBOX", &doc(7, "INBOX"), 0, false)
        .unwrap();

    let carried = store
        .move_document("INBOX", 7, "Archive", &doc(7, "Archive"), false)
        .unwrap();
    assert!(carried);

    let origem = store.search_bm25("INBOX", "jerimum", 10).unwrap();
    assert_eq!(origem.len(), 0, "a origem foi apagada mesmo com uid igual");
    let destino = store.search_bm25("Archive", "jerimum", 10).unwrap();
    assert_eq!(destino.len(), 1);
    assert_eq!(destino[0].uid, 7);
}

fn doc_dim(uid: u32, mailbox: &str, dim: usize) -> IndexedDoc {
    let mut d = doc(uid, mailbox);
    d.segment_embeddings = vec![(SegmentKind::Body, vec![0.5; dim])];
    d
}

#[test]
fn move_document_troca_o_indice_quando_a_dimensao_muda() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SqliteIndexStore::open_with_max_vectors(tmp.path().join("idx.db"), 10).unwrap();
    // Archive já tem índice vetorial de dimensão 4 com um documento.
    store
        .save_document_full("Archive", &doc_dim(1, "Archive", 4), 0, false)
        .unwrap();
    assert_eq!(store.vector_index_len("Archive"), 1);
    // A origem carrega vetores de dimensão 2.
    store
        .save_document_full("INBOX", &doc_dim(7, "INBOX", 2), 0, false)
        .unwrap();

    store
        .move_document("INBOX", 7, "Archive", &doc_dim(9, "Archive", 2), false)
        .unwrap();

    // O índice do destino foi substituído pelo da dimensão nova: só a
    // mensagem movida está nele (inserir na dimensão velha explodiria).
    assert_eq!(store.vector_index_len("Archive"), 1);
    assert_eq!(store.vector_index_len("INBOX"), 0);
}

#[test]
fn move_document_respeita_o_teto_do_indice_vetorial() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SqliteIndexStore::open_with_max_vectors(tmp.path().join("idx.db"), 1).unwrap();
    store
        .save_document_full("Archive", &doc(1, "Archive"), 0, false)
        .unwrap();
    assert_eq!(store.vector_index_len("Archive"), 1, "teto de 1 atingido");
    store
        .save_document_full("INBOX", &doc(7, "INBOX"), 0, false)
        .unwrap();

    store
        .move_document("INBOX", 7, "Archive", &doc(9, "Archive"), false)
        .unwrap();

    assert_eq!(
        store.vector_index_len("Archive"),
        1,
        "com o teto cheio, o vetor movido não entra"
    );
}

#[test]
fn move_document_alimenta_o_indice_vetorial_em_ram() {
    let tmp = tempfile::tempdir().unwrap();
    let store = SqliteIndexStore::open_with_max_vectors(tmp.path().join("idx.db"), 10).unwrap();
    store
        .save_document_full("INBOX", &doc(7, "INBOX"), 0, false)
        .unwrap();
    assert_eq!(store.vector_index_len("INBOX"), 1);

    store
        .move_document("INBOX", 7, "Archive", &doc(9, "Archive"), false)
        .unwrap();

    assert_eq!(store.vector_index_len("INBOX"), 0, "o vetor sai da origem");
    assert_eq!(
        store.vector_index_len("Archive"),
        1,
        "o vetor entra no destino"
    );
}
