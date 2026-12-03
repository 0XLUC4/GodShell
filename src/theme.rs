//! Classic monochrome palette (black on white, white on black) and the terminal colours.

use gpui_kit::{App, Global, Hsla, Rgba, rgb};

/// Colours of the window chrome.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Hsla,
    /// Title bar and prompt bar.
    pub bar: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_dim: Hsla,
    /// Fill of the tab shown and of selected text.
    pub selected: Hsla,
    pub accent: Hsla,
    pub terminal: &'static TermColors,
}

/// The colours output is drawn with.
pub struct TermColors {
    pub ansi: [u32; 16],
    pub text: u32,
}

#[rustfmt::skip]
pub const DARK_TERM: TermColors = TermColors {
    ansi: [
        0x3a3a3a, 0xef6b73, 0x8fd18b, 0xe9c46a,
        0x6fa8f7, 0xc792ea, 0x5fd1d1, 0xd6d6d6,
        0x7a7a7a, 0xff8a91, 0xa8e6a3, 0xffd98a,
        0x93c1ff, 0xdcb0f5, 0x86e3e3, 0xffffff,
    ],
    text: 0xf2f2f2,
};

#[rustfmt::skip]
pub const LIGHT_TERM: TermColors = TermColors {
    ansi: [
        0x111111, 0xc4313b, 0x2f8a3b, 0x9a6b00,
        0x2457c5, 0x8a3fb8, 0x0f7f86, 0x8a8a8a,
        0x555555, 0xd9434d, 0x3a9e48, 0xb07d00,
        0x3368d6, 0x9c4fca, 0x16929a, 0x111111,
    ],
    text: 0x111111,
};

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

/// `value` with the given opacity.
pub fn alpha(value: Hsla, opacity: f32) -> Hsla {
    Hsla { a: opacity, ..value }
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg: color(0x0e0e0e),
            bar: color(0x141414),
            hover: color(0x242424),
            border: color(0x262626),
            text: color(0xf2f2f2),
            text_dim: color(0x8a8a8a),
            selected: color(0x2c2c2c),
            accent: color(0x2563eb),
            terminal: &DARK_TERM,
        }
    }

    pub fn light() -> Self {
        Self {
            bg: color(0xffffff),
            bar: color(0xf4f4f4),
            hover: color(0xe8e8e8),
            border: color(0xe2e2e2),
            text: color(0x111111),
            text_dim: color(0x6a6a6a),
            selected: color(0xffffff),
            accent: color(0x2563eb),
            terminal: &LIGHT_TERM,
        }
    }

    /// The palette of the current theme.
    pub fn of(cx: &App) -> Self {
        if cx.try_global::<Dark>().is_none_or(|dark| dark.0) {
            Self::dark()
        } else {
            Self::light()
        }
    }

    /// Colour `index` of the xterm palette: 16 named colours, a 6x6x6 cube, then 24 greys.
    pub fn indexed(&self, index: u8) -> Hsla {
        match index {
            0..16 => color(self.terminal.ansi[index as usize]),
            16..232 => {
                let level = |value: u8| if value == 0 { 0 } else { 55 + value * 40 };
                let cube = index - 16;
                rgba(level(cube / 36), level(cube / 6 % 6), level(cube % 6))
            }
            _ => {
                let grey = 8 + (index - 232) * 10;
                rgba(grey, grey, grey)
            }
        }
    }

    pub fn term_text(&self) -> Hsla {
        color(self.terminal.text)
    }
}

pub fn rgba(r: u8, g: u8, b: u8) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
    .into()
}

/// Whether the dark theme is on.
pub struct Dark(pub bool);

impl Global for Dark {}

/// The theme chosen by hand; the running program may borrow the window for its own.
pub struct PreferredDark(pub bool);

impl Global for PreferredDark {}
