//! The symbols of the interface, in two sets with the same meaning. Every one takes a single
//! cell, which in a Nerd Font is only true of the "Mono" variant, and always goes next to
//! text that says the same thing.

use clap::ValueEnum;

use crate::app::Focus;
use crate::status::Status;
use crate::thread::EntryKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum Icons {
    /// Ícones da fonte "JetBrainsMono Nerd Font Mono"
    #[default]
    Nerd,
    /// Só símbolos comuns, para qualquer fonte
    Unicode,
}

impl Icons {
    fn pick<T>(self, nerd: T, unicode: T) -> T {
        match self {
            Self::Nerd => nerd,
            Self::Unicode => unicode,
        }
    }

    /// Also says whether the project is folded.
    pub fn project(self, collapsed: bool) -> char {
        if collapsed {
            self.pick('\u{f07b}', '▸') // fa-folder
        } else {
            self.pick('\u{f07c}', '▾') // fa-folder_open
        }
    }

    /// An idle chat has nothing to report, so its icon only says that it is a chat.
    pub fn status(self, status: Status) -> char {
        match status {
            Status::PendingApproval => self.pick('\u{f071}', '!'), // fa-warning
            Status::AwaitingInput | Status::NeedsYou => self.pick('\u{f059}', '?'), // fa-question_circle
            Status::GuestRequest => self.pick('\u{f234}', '@'),                     // fa-user_plus
            Status::Working | Status::SettingUp => self.pick('\u{f013}', '●'),      // fa-cog
            Status::Failed => self.pick('\u{f057}', '✗'), // fa-times_circle
            Status::Limited => self.pick('\u{f0e4}', '◌'), // fa-tachometer
            Status::PlanReady => self.pick('\u{f0ae}', '▣'), // fa-tasks
            Status::Completed => self.pick('\u{f058}', '✓'), // fa-check_circle
            Status::Connecting | Status::Reconnecting | Status::Offline => {
                self.pick('\u{f127}', '◌') // fa-chain_broken
            }
            Status::Waiting => self.pick('\u{f252}', '◌'), // fa-hourglass_half
            Status::Idle => self.pick('\u{f0e5}', '·'),    // fa-comment_o
        }
    }

    // What follows is written before a text and brings its own space, if there is an icon.

    pub fn pinned(self) -> &'static str {
        self.pick("\u{f08d} ", "^") // fa-thumb_tack
    }

    /// Names a pane in its title and in the footer.
    pub fn pane(self, focus: Focus) -> &'static str {
        let nerd = match focus {
            Focus::Sidebar => "\u{f086} ",  // fa-comments
            Focus::Chat => "\u{f0e5} ",     // fa-comment_o
            Focus::Request => "\u{f059} ",  // fa-question_circle
            Focus::Composer => "\u{f040} ", // fa-pencil
            Focus::Terminal => "\u{f120} ", // fa-terminal
        };
        self.pick(nerd, "")
    }

    pub fn new_chat(self) -> &'static str {
        self.pick("\u{f067} ", "") // fa-plus
    }

    pub fn disconnected(self) -> &'static str {
        self.pick("\u{f127} ", "") // fa-chain_broken
    }

    /// Who or what an entry of the chat comes from.
    pub fn role(self, kind: EntryKind) -> &'static str {
        match kind {
            EntryKind::User => self.pick("\u{f007} ", ""), // fa-user
            EntryKind::Queued => self.pick("\u{f017} ", ""), // fa-clock_o
            EntryKind::Assistant => self.pick("\u{eb08} ", "◆ "), // cod-hubot
            EntryKind::Reasoning => self.pick("\u{f0eb} ", ""), // fa-lightbulb_o
            EntryKind::Plan | EntryKind::Tasks => self.pick("\u{f0ae} ", ""), // fa-tasks
            EntryKind::Error => self.pick("\u{f057} ", ""), // fa-times_circle
            EntryKind::Tool | EntryKind::Notice => "",
        }
    }
}
