//! Styled text: the colours and attributes of terminal cells, ready to draw.

use std::ops::Range;

use gpui_kit::{FontStyle, FontWeight, HighlightStyle, UnderlineStyle, px};

use crate::theme::{Palette, alpha};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tint {
    #[default]
    Default,
    Index(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub fg: Tint,
    pub bg: Tint,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

impl Style {
    pub fn fg(index: u8) -> Self {
        Self {
            fg: Tint::Index(index),
            ..Self::default()
        }
    }

    /// How this style draws, in `palette`; `None` for plain text.
    pub fn highlight(&self, palette: &Palette) -> Option<HighlightStyle> {
        if *self == Self::default() {
            return None;
        }
        let resolve = |tint: Tint| match tint {
            Tint::Default => None,
            // Bold text in one of the 8 base colours is drawn bright, as terminals do.
            Tint::Index(index) if self.bold && index < 8 => Some(palette.indexed(index + 8)),
            Tint::Index(index) => Some(palette.indexed(index)),
            Tint::Rgb(r, g, b) => Some(crate::theme::rgba(r, g, b)),
        };
        let (mut fg, mut bg) = (resolve(self.fg), resolve(self.bg));
        if self.inverse {
            let text = fg.unwrap_or_else(|| palette.term_text());
            fg = Some(bg.unwrap_or(palette.bg));
            bg = Some(text);
        }
        if self.dim {
            let text = fg.unwrap_or_else(|| palette.term_text());
            fg = Some(alpha(text, 0.6));
        }
        Some(HighlightStyle {
            color: fg,
            background_color: bg,
            font_weight: self.bold.then_some(FontWeight::BOLD),
            font_style: self.italic.then_some(FontStyle::Italic),
            underline: self.underline.then(|| UnderlineStyle {
                thickness: px(1.0),
                color: fg,
                wavy: false,
            }),
            ..HighlightStyle::default()
        })
    }
}

/// Text of one style in a line, by byte range.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub text: String,
    /// Sorted, never overlapping; plain text has none.
    pub spans: Vec<Span>,
}

impl Line {
    pub fn push(&mut self, text: &str, style: Style) {
        let start = self.text.len();
        self.text.push_str(text);
        if style == Style::default() {
            return;
        }
        match self.spans.last_mut() {
            Some(last) if last.style == style && last.range.end == start => {
                last.range.end = self.text.len();
            }
            _ => self.spans.push(Span {
                range: start..self.text.len(),
                style,
            }),
        }
    }
}
