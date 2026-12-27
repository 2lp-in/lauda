//! Barra de abas das seções (lauda#229): inferior no celular (zona do
//! polegar), lateral no desktop — a postura muda por CSS (classes
//! `lauda-tabbar`/`lauda-tab` definidas na raiz), o componente é um só.

use dioxus::prelude::*;

use crate::domain::navigation::{NavState, Section};

#[component]
pub fn TabBar(mut nav: Signal<NavState>, badges: [Option<u32>; 5]) -> Element {
    let active = nav.read().active_section();
    rsx! {
        nav {
            class: "lauda-tabbar",
            style: "background: #fff; border-top: 3px solid #0a0a0a; z-index: 40;",
            for (i, section) in Section::ALL.iter().enumerate() {
                {
                    let section = *section;
                    let is_active = section == active;
                    let badge = badges[i].filter(|n| *n > 0);
                    let bg = if is_active { "#0a0a0a" } else { "#fff" };
                    let fg = if is_active { "#fff" } else { "#0a0a0a" };
                    rsx! {
                        button {
                            key: "{section:?}",
                            class: "lauda-tab",
                            style: "flex: 1; background: {bg}; color: {fg}; border: none; border-right: 1px solid #0a0a0a; padding: 0.55rem 0.2rem; font-family: monospace; font-weight: bold; font-size: 0.78rem; cursor: pointer; display: flex; align-items: center; justify-content: center; gap: 0.35rem;",
                            onclick: move |_| nav.write().switch_section(section),
                            span { "{section.label()}" }
                            if let Some(n) = badge {
                                span {
                                    style: "background: #dc143c; color: #fff; border: 1px solid #0a0a0a; padding: 0 0.35rem; font-size: 0.7rem; font-weight: bold;",
                                    "{n}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
