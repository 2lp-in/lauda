//! Máquina de navegação por seções do cliente (lauda#229).
//!
//! Spec permanente: `docs/dev/navegacao.md`. Cada seção mantém sua própria
//! pilha de telas; trocar de seção nunca toca nas pilhas das outras. Este
//! módulo é domínio puro: nada de UI, nada de I/O.

use crate::ui::state::Screen;

/// Seções da casca, na ordem aprovada no desenho (Correio primeiro,
/// Configurações por último).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Correio,
    Chat,
    Agenda,
    Contatos,
    Configuracoes,
}

impl Section {
    /// Todas as seções, na ordem da barra de abas.
    pub const ALL: [Section; 5] = [
        Section::Correio,
        Section::Chat,
        Section::Agenda,
        Section::Contatos,
        Section::Configuracoes,
    ];

    /// Rótulo visível da aba.
    pub fn label(&self) -> &'static str {
        match self {
            Section::Correio => "Correio",
            Section::Chat => "Chat",
            Section::Agenda => "Agenda",
            Section::Contatos => "Contatos",
            Section::Configuracoes => "Configurações",
        }
    }

    /// Tela raiz da seção: o fundo permanente da pilha dela.
    pub fn root_screen(&self) -> Screen {
        match self {
            Section::Correio => Screen::Inbox,
            Section::Chat => Screen::ChatHome,
            Section::Agenda => Screen::Calendar,
            Section::Contatos => Screen::Contacts,
            Section::Configuracoes => Screen::Settings,
        }
    }

    /// A seção dona de uma tela; `None` pra telas fora da casca (Login).
    pub fn owner_of(screen: &Screen) -> Option<Section> {
        match screen {
            Screen::Inbox
            | Screen::MessageDetail(_)
            | Screen::Compose { .. }
            | Screen::Rules { .. } => Some(Section::Correio),
            Screen::ChatHome => Some(Section::Chat),
            Screen::Calendar => Some(Section::Agenda),
            Screen::Contacts => Some(Section::Contatos),
            Screen::Settings => Some(Section::Configuracoes),
            Screen::Login => None,
        }
    }

    fn index(&self) -> usize {
        match self {
            Section::Correio => 0,
            Section::Chat => 1,
            Section::Agenda => 2,
            Section::Contatos => 3,
            Section::Configuracoes => 4,
        }
    }
}

/// Por que um `push` foi recusado.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavError {
    /// A tela pertence a outra seção (ou a nenhuma — Login mora fora da casca).
    WrongSection,
}

/// Estado completo da navegação: seção ativa + uma pilha por seção.
///
/// Invariante: nenhuma pilha fica vazia — o fundo é sempre a tela raiz da
/// seção, e `pop` na raiz não faz nada.
#[derive(Clone, Debug)]
pub struct NavState {
    active: Section,
    stacks: [Vec<Screen>; 5],
}

impl Default for NavState {
    fn default() -> Self {
        Self::new()
    }
}

impl NavState {
    /// Estado inicial: Correio ativo, todas as pilhas nas raízes.
    pub fn new() -> Self {
        Self {
            active: Section::Correio,
            stacks: [
                vec![Section::Correio.root_screen()],
                vec![Section::Chat.root_screen()],
                vec![Section::Agenda.root_screen()],
                vec![Section::Contatos.root_screen()],
                vec![Section::Configuracoes.root_screen()],
            ],
        }
    }

    pub fn active_section(&self) -> Section {
        self.active
    }

    /// Tela visível agora: o topo da pilha da seção ativa.
    pub fn current(&self) -> Screen {
        self.stacks[self.active.index()]
            .last()
            .cloned()
            .unwrap_or_else(|| self.active.root_screen())
    }

    /// Profundidade da pilha de uma seção (1 = na raiz).
    pub fn depth(&self, section: Section) -> usize {
        self.stacks[section.index()].len()
    }

    /// Se o "voltar" tem pra onde ir dentro da seção.
    pub fn can_pop(&self, section: Section) -> bool {
        self.depth(section) > 1
    }

    /// Empilha uma tela na seção ativa. Tela de outra seção (ou Login) é
    /// recusada sem mudar nada.
    pub fn push(&mut self, screen: Screen) -> Result<(), NavError> {
        if Section::owner_of(&screen) != Some(self.active) {
            return Err(NavError::WrongSection);
        }
        self.stacks[self.active.index()].push(screen);
        Ok(())
    }

    /// Troca o topo da pilha ativa por outra tela da mesma seção — é o
    /// "próxima/anterior" dentro do mesmo tipo de tela (ex.: mensagem
    /// seguinte), que não deve inflar a pilha. Na raiz, empilha.
    pub fn replace_top(&mut self, screen: Screen) -> Result<(), NavError> {
        if Section::owner_of(&screen) != Some(self.active) {
            return Err(NavError::WrongSection);
        }
        let stack = &mut self.stacks[self.active.index()];
        if stack.len() > 1 {
            *stack.last_mut().expect("pilha nunca vazia") = screen;
        } else {
            stack.push(screen);
        }
        Ok(())
    }

    /// Desempilha a seção ativa. Na raiz, devolve `false` e não muda nada —
    /// o voltar na raiz é do sistema, não do app.
    pub fn pop(&mut self) -> bool {
        let stack = &mut self.stacks[self.active.index()];
        if stack.len() > 1 {
            stack.pop();
            true
        } else {
            false
        }
    }

    /// Troca a seção ativa sem tocar em pilha nenhuma. Trocar pra seção já
    /// ativa (tocar de novo na aba) desempilha ela até a raiz.
    pub fn switch_section(&mut self, section: Section) {
        if section == self.active {
            let root = section.root_screen();
            let stack = &mut self.stacks[section.index()];
            stack.clear();
            stack.push(root);
        } else {
            self.active = section;
        }
    }

    /// Vai pra raiz do Correio de onde estiver (o clique no título do app).
    pub fn go_home(&mut self) {
        self.active = Section::Correio;
        let stack = &mut self.stacks[Section::Correio.index()];
        stack.clear();
        stack.push(Section::Correio.root_screen());
    }

    /// Volta tudo ao estado inicial (logout, troca de conta).
    pub fn reset(&mut self) {
        *self = Self::new();
    }
}
