//! Tokyo Night, "night" variant. Colors come from folke/tokyonight.nvim (Apache-2.0).

use ratatui::style::{Color, Modifier, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub bg: Color,
    /// Code blocks, and text on a colored badge.
    pub bg_dark: Color,
    /// Raised surfaces: user messages and the footer.
    pub bg_raised: Color,
    /// The selected row of the pane in focus.
    pub bg_selected: Color,
    pub fg: Color,
    pub fg_dark: Color,
    pub muted: Color,
    /// Lines that only separate things.
    pub line: Color,
    pub blue: Color,
    pub cyan: Color,
    pub sky: Color,
    pub green: Color,
    pub mint: Color,
    pub teal: Color,
    pub magenta: Color,
    pub purple: Color,
    pub orange: Color,
    pub yellow: Color,
    pub red: Color,
}

const fn hex(rgb: u32) -> Color {
    Color::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

impl Theme {
    pub const TRUE_COLOR: Self = Self {
        bg: hex(0x1a1b26),
        bg_dark: hex(0x16161e),
        bg_raised: hex(0x292e42),
        bg_selected: hex(0x283457),
        fg: hex(0xc0caf5),
        fg_dark: hex(0xa9b1d6),
        muted: hex(0x737aa2),
        line: hex(0x3b4261),
        blue: hex(0x7aa2f7),
        cyan: hex(0x7dcfff),
        sky: hex(0x2ac3de),
        green: hex(0x9ece6a),
        mint: hex(0x73daca),
        teal: hex(0x1abc9c),
        magenta: hex(0xbb9af7),
        purple: hex(0x9d7cd8),
        orange: hex(0xff9e64),
        yellow: hex(0xe0af68),
        red: hex(0xf7768e),
    };

    /// The nearest colors of the fixed part of the 256-color palette.
    pub const INDEXED: Self = Self {
        bg: Color::Indexed(234),
        bg_dark: Color::Indexed(233),
        bg_raised: Color::Indexed(236),
        bg_selected: Color::Indexed(238),
        fg: Color::Indexed(189),
        fg_dark: Color::Indexed(146),
        muted: Color::Indexed(103),
        line: Color::Indexed(239),
        blue: Color::Indexed(111),
        cyan: Color::Indexed(117),
        sky: Color::Indexed(38),
        green: Color::Indexed(149),
        mint: Color::Indexed(116),
        teal: Color::Indexed(36),
        magenta: Color::Indexed(141),
        purple: Color::Indexed(140),
        orange: Color::Indexed(215),
        yellow: Color::Indexed(179),
        red: Color::Indexed(210),
    };

    /// 24-bit color only where the terminal announces it: others would draw it wrong.
    pub fn detect(colorterm: Option<&str>, term: Option<&str>) -> Self {
        let announced = matches!(colorterm, Some("truecolor" | "24bit"));
        if announced || term.is_some_and(|term| term.ends_with("-direct")) {
            Self::TRUE_COLOR
        } else {
            Self::INDEXED
        }
    }

    pub fn base(&self) -> Style {
        Style::new().fg(self.fg).bg(self.bg)
    }

    pub fn muted(&self) -> Style {
        Style::new().fg(self.muted)
    }

    pub fn lines(&self) -> Style {
        Style::new().fg(self.line)
    }

    pub fn badge(&self, color: Color) -> Style {
        Style::new()
            .fg(self.bg_dark)
            .bg(color)
            .add_modifier(Modifier::BOLD)
    }
}
