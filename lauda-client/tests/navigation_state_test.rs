//! Contrato da máquina de navegação por seções (lauda#229, spec em
//! `docs/dev/navegacao.md`): cinco seções, uma pilha por seção, trocar de
//! aba nunca desmonta o estado das outras.

use lauda_client::domain::navigation::{NavError, NavState, Section};
use lauda_client::ui::state::Screen;

fn compose_vazio() -> Screen {
    Screen::Compose {
        reply_to: None,
        reply_cc: None,
        reply_subject: None,
        initial_body: None,
    }
}

#[test]
fn secoes_na_ordem_e_com_rotulos_do_desenho() {
    assert_eq!(
        Section::ALL,
        [
            Section::Correio,
            Section::Chat,
            Section::Agenda,
            Section::Contatos,
            Section::Configuracoes,
        ]
    );
    let rotulos: Vec<&str> = Section::ALL.iter().map(|s| s.label()).collect();
    assert_eq!(
        rotulos,
        ["Correio", "Chat", "Agenda", "Contatos", "Configurações"]
    );
}

#[test]
fn raiz_de_cada_secao() {
    assert_eq!(Section::Correio.root_screen(), Screen::Inbox);
    assert_eq!(Section::Chat.root_screen(), Screen::Cochicho);
    assert_eq!(Section::Agenda.root_screen(), Screen::Calendar);
    assert_eq!(Section::Contatos.root_screen(), Screen::Contacts);
    assert_eq!(Section::Configuracoes.root_screen(), Screen::Settings);
}

#[test]
fn estado_inicial_abre_no_correio_com_todas_as_pilhas_na_raiz() {
    let nav = NavState::new();
    assert_eq!(nav.active_section(), Section::Correio);
    assert_eq!(nav.current(), Screen::Inbox);
    for secao in Section::ALL {
        assert_eq!(nav.depth(secao), 1, "pilha de {secao:?} nasce na raiz");
        assert!(!nav.can_pop(secao));
    }
}

#[test]
fn push_empilha_so_na_secao_ativa() {
    let mut nav = NavState::new();
    nav.push(Screen::MessageDetail(42)).unwrap();
    assert_eq!(nav.current(), Screen::MessageDetail(42));
    assert_eq!(nav.depth(Section::Correio), 2);
    assert!(nav.can_pop(Section::Correio));
    assert_eq!(nav.depth(Section::Agenda), 1);
}

#[test]
fn push_de_tela_de_outra_secao_e_recusado() {
    let mut nav = NavState::new();
    let erro = nav.push(Screen::Calendar).unwrap_err();
    assert_eq!(erro, NavError::WrongSection);
    assert_eq!(nav.current(), Screen::Inbox);
    // Login mora fora da casca: também não empilha.
    assert_eq!(nav.push(Screen::Login), Err(NavError::WrongSection));
}

#[test]
fn pop_desempilha_e_na_raiz_nao_faz_nada() {
    let mut nav = NavState::new();
    assert!(!nav.pop(), "pop na raiz devolve false");
    assert_eq!(nav.current(), Screen::Inbox);
    nav.push(Screen::MessageDetail(7)).unwrap();
    nav.push(compose_vazio()).unwrap();
    assert!(nav.pop());
    assert_eq!(nav.current(), Screen::MessageDetail(7));
    assert!(nav.pop());
    assert_eq!(nav.current(), Screen::Inbox);
    assert!(!nav.can_pop(Section::Correio));
}

#[test]
fn trocar_de_secao_preserva_as_pilhas() {
    let mut nav = NavState::new();
    nav.push(Screen::MessageDetail(99)).unwrap();
    nav.switch_section(Section::Agenda);
    assert_eq!(nav.active_section(), Section::Agenda);
    assert_eq!(nav.current(), Screen::Calendar);
    assert_eq!(nav.depth(Section::Correio), 2, "correio ficou como estava");
    nav.switch_section(Section::Correio);
    assert_eq!(
        nav.current(),
        Screen::MessageDetail(99),
        "a mensagem aberta continua aberta ao voltar"
    );
}

#[test]
fn tocar_na_aba_ativa_volta_a_raiz_da_secao() {
    let mut nav = NavState::new();
    nav.push(Screen::MessageDetail(3)).unwrap();
    nav.push(compose_vazio()).unwrap();
    nav.switch_section(Section::Correio);
    assert_eq!(nav.current(), Screen::Inbox);
    assert_eq!(nav.depth(Section::Correio), 1);
}

#[test]
fn regras_e_composicao_pertencem_ao_correio() {
    let mut nav = NavState::new();
    nav.push(Screen::Rules { initial_rule: None }).unwrap();
    assert_eq!(nav.depth(Section::Correio), 2);
    nav.pop();
    nav.push(compose_vazio()).unwrap();
    assert_eq!(nav.depth(Section::Correio), 2);
    // E não empilham noutra seção:
    nav.switch_section(Section::Contatos);
    assert_eq!(nav.push(compose_vazio()), Err(NavError::WrongSection));
}

#[test]
fn replace_top_troca_sem_inflar_a_pilha() {
    let mut nav = NavState::new();
    nav.push(Screen::MessageDetail(10)).unwrap();
    nav.replace_top(Screen::MessageDetail(11)).unwrap();
    assert_eq!(nav.current(), Screen::MessageDetail(11));
    assert_eq!(nav.depth(Section::Correio), 2, "troca, não empilha");
    assert_eq!(
        nav.replace_top(Screen::Calendar),
        Err(NavError::WrongSection)
    );
    // E o voltar cai na lista, não na mensagem anterior:
    assert!(nav.pop());
    assert_eq!(nav.current(), Screen::Inbox);
}

#[test]
fn replace_top_na_raiz_empilha_sem_engolir_a_raiz() {
    let mut nav = NavState::new();
    nav.replace_top(Screen::MessageDetail(7)).unwrap();
    assert_eq!(
        nav.depth(Section::Correio),
        2,
        "na raiz, replace_top empilha — a raiz continua no fundo"
    );
    assert_eq!(nav.current(), Screen::MessageDetail(7));
    assert!(nav.pop());
    assert_eq!(nav.current(), Screen::Inbox);
}

#[test]
fn go_home_volta_a_raiz_do_correio_preservando_as_outras_secoes() {
    let mut nav = NavState::new();
    nav.push(Screen::MessageDetail(5)).unwrap();
    nav.switch_section(Section::Contatos);
    nav.go_home();
    assert_eq!(nav.active_section(), Section::Correio);
    assert_eq!(nav.current(), Screen::Inbox);
    assert_eq!(nav.depth(Section::Correio), 1);
}

#[test]
fn reset_volta_ao_estado_inicial() {
    let mut nav = NavState::new();
    nav.push(Screen::MessageDetail(1)).unwrap();
    nav.switch_section(Section::Contatos);
    nav.reset();
    assert_eq!(nav.active_section(), Section::Correio);
    assert_eq!(nav.current(), Screen::Inbox);
    for secao in Section::ALL {
        assert_eq!(nav.depth(secao), 1);
    }
}
