//! Raiz da seção Configurações (lauda#229): conta, servidor, estado de
//! sincronização, sobre/versões e sair da conta.
//!
//! A gestão do método de login da instância (lauda#219) não mora aqui: a API
//! dela pede token de serviço com escopo Admin. Gestão pelo app pede uma
//! decisão de API própria, registrada na spec (`docs/dev/navegacao.md`).

use dioxus::prelude::*;
use lauda_types::{MailboxInfo, Message, MessageEnvelope};

use crate::domain::session::{SessionConfig, logout_and_wipe};

#[component]
pub fn SettingsView(
    mut session: Signal<SessionConfig>,
    mut mailboxes: Signal<Vec<MailboxInfo>>,
    mut messages: Signal<Vec<MessageEnvelope>>,
    mut active_message: Signal<Option<Message>>,
    is_online: bool,
    sync_pending_count: usize,
    outbox_pending_count: usize,
) -> Element {
    let username = session.read().username.clone();
    let server_url = session.read().server_url.clone();
    let identities = session.read().identities.clone();
    let status_text =
        crate::domain::sync::SyncStatusIndicator::format(is_online, sync_pending_count);
    let version = env!("LAUDA_APP_VERSION");

    let do_logout = move |_| {
        let current_session = session.read().clone();
        let cache_dir = crate::domain::cache::get_default_cache_dir();
        let clean_session = logout_and_wipe(&current_session, None, &cache_dir);
        session.set(clean_session);
        mailboxes.set(Vec::new());
        messages.set(Vec::new());
        active_message.set(None);
        // Sem token, a raiz volta pra tela de Login e reseta a navegação.
    };

    rsx! {
        div {
            style: "display: flex; flex-direction: column; gap: 1rem; max-width: 640px; margin: 0 auto; width: 100%;",

            div {
                style: "border: 2px solid #0a0a0a; background: #fff; padding: 1rem; box-shadow: 4px 4px 0 #0a0a0a;",
                h2 { style: "margin: 0 0 0.8rem 0; font-size: 1.15rem;", "⚙ CONFIGURAÇÕES" }
                p { style: "margin: 0.3rem 0;", strong { "Conta: " } "{username}" }
                p { style: "margin: 0.3rem 0;", strong { "Servidor: " } "{server_url}" }
                if !identities.is_empty() {
                    p { style: "margin: 0.3rem 0;", strong { "Identidades: " } "{identities.join(\", \")}" }
                }
            }

            div {
                style: "border: 2px solid #0a0a0a; background: #fff; padding: 1rem; box-shadow: 4px 4px 0 #0a0a0a;",
                h3 { style: "margin: 0 0 0.6rem 0; font-size: 1rem;", "SINCRONIZAÇÃO" }
                p { style: "margin: 0.3rem 0;", "{status_text}" }
                p { style: "margin: 0.3rem 0;", "Mensagens aguardando na caixa de saída: {outbox_pending_count}" }
            }

            div {
                style: "border: 2px solid #0a0a0a; background: #fff; padding: 1rem; box-shadow: 4px 4px 0 #0a0a0a;",
                h3 { style: "margin: 0 0 0.6rem 0; font-size: 1rem;", "SOBRE" }
                p { style: "margin: 0.3rem 0;", "Lauda Smolclient v{version}" }
                p { style: "margin: 0.3rem 0; color: #555;", "Correio, agenda, contatos e chat na casa própria — sem nuvem dos outros." }
            }

            button {
                style: "background: #dc143c; color: #fff; border: 2px solid #0a0a0a; padding: 0.6rem 1rem; font-weight: bold; cursor: pointer; box-shadow: 3px 3px 0 #0a0a0a;",
                onclick: do_logout,
                "SAIR DA CONTA"
            }
        }
    }
}
