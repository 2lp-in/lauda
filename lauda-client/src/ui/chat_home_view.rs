//! Raiz da seção Chat: a casa do Cochicho (lauda#229).
//!
//! O cliente de chat em si — componente Dioxus sobre o Sereno, com OMEMO —
//! é a frente própria do #227/#269/#270 e monta aqui quando pousar. Até lá
//! esta tela é uma espera honesta: nenhuma conversa falsa, nenhum campo
//! decorativo.

use dioxus::prelude::*;

#[component]
pub fn ChatHomeView() -> Element {
    rsx! {
        div {
            style: "border: 2px solid #0a0a0a; background: #fff; padding: 1.2rem; box-shadow: 4px 4px 0 #0a0a0a; max-width: 640px; margin: 0 auto;",
            h2 {
                style: "margin: 0 0 0.6rem 0; font-size: 1.2rem;",
                "💬 CHAT"
            }
            p {
                style: "margin: 0 0 0.6rem 0; line-height: 1.5;",
                "Esta aba é a casa do "
                strong { "Cochicho" }
                ", o cliente XMPP do Lauda: conversas com OMEMO de ponta a ponta, com o estado guardado no Sereno pra todos os teus aparelhos verem a mesma coisa."
            }
            p {
                style: "margin: 0; line-height: 1.5; color: #555;",
                "Ele está em construção na frente própria dele e pousa aqui quando estiver pronto. Sem conversa de mentira até lá."
            }
        }
    }
}
