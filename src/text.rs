//! Measuring and breaking text in terminal cells. A grapheme is never split, and its width
//! is the one ratatui gives it.

use ratatui::buffer::CellWidth;
use ratatui::style::Style;
use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;

use crate::sanitize::clean;

pub fn width(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.graphemes(true).map(cells).sum()
}

fn cells(grapheme: &str) -> usize {
    grapheme.cell_width().into()
}

/// Cuts text to a width in terminal cells.
pub fn fit(text: &str, room: usize) -> String {
    if width(text) <= room {
        return text.into();
    }
    let mut used = 1;
    let kept = text.graphemes(true).take_while(|grapheme| {
        used += cells(grapheme);
        used <= room
    });
    let mut out: String = kept.collect();
    if room > 0 {
        out.push('…');
    }
    out
}

/// Breaks plain text at spaces where it can, and inside words where it must. Spaces are kept,
/// so a cursor can be placed by wrapping what comes before it.
pub fn wrap(text: &str, room: u16) -> Vec<String> {
    let room = usize::from(room.max(1));
    let mut lines = Vec::new();
    for paragraph in clean(text).split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for word in paragraph.split_inclusive(' ') {
            if used > 0 && used + width(word.trim_end()) > room {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            for grapheme in word.graphemes(true) {
                let size = cells(grapheme);
                if used + size > room && used > 0 {
                    if grapheme == " " {
                        continue;
                    }
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                line.push_str(grapheme);
                used += size;
            }
        }
        lines.push(line);
    }
    lines
}

/// Breaks one line of code at the width, keeping every space.
pub fn chop(text: &str, room: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for grapheme in text.graphemes(true) {
        let size = cells(grapheme);
        if used + size > room && used > 0 {
            lines.push(String::new());
            used = 0;
        }
        if let Some(line) = lines.last_mut() {
            line.push_str(grapheme);
        }
        used += size;
    }
    lines
}

#[derive(Default)]
struct Row {
    spans: Vec<Span<'static>>,
    width: usize,
}

impl Row {
    fn push(&mut self, text: &str, style: Style) {
        self.width += width(text);
        match self.spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push_str(text),
            _ => self.spans.push(Span::styled(text.to_string(), style)),
        }
    }

    fn append(&mut self, other: &mut Self) {
        for span in std::mem::take(&mut other.spans) {
            self.push(&span.content, span.style);
        }
        other.width = 0;
    }
}

/// `wrap` for styled text that is already clean. Spaces at a break are dropped, and wide
/// characters, which are written without spaces, may break anywhere.
pub fn wrap_spans(spans: &[Span], room: usize) -> Vec<Vec<Span<'static>>> {
    let mut out = Wrapped {
        room: room.max(1),
        ..Wrapped::default()
    };
    for span in spans {
        for grapheme in span.content.graphemes(true) {
            match grapheme {
                "\n" => {
                    out.place();
                    out.gap = Row::default();
                    out.end_line();
                }
                " " => {
                    out.place();
                    out.gap.push(" ", span.style);
                }
                _ if cells(grapheme) > 1 => {
                    out.place();
                    out.word.push(grapheme, span.style);
                    out.place();
                }
                _ => out.word.push(grapheme, span.style),
            }
        }
    }
    out.place();
    out.end_line();
    out.lines
}

#[derive(Default)]
struct Wrapped {
    room: usize,
    lines: Vec<Vec<Span<'static>>>,
    line: Row,
    gap: Row,
    word: Row,
}

impl Wrapped {
    fn end_line(&mut self) {
        self.lines.push(std::mem::take(&mut self.line).spans);
    }

    fn place(&mut self) {
        if self.word.width == 0 && self.word.spans.is_empty() {
            return;
        }
        if self.line.width + self.gap.width + self.word.width <= self.room {
            self.line.append(&mut self.gap);
            self.line.append(&mut self.word);
            return;
        }
        self.gap = Row::default();
        if self.line.width > 0 {
            self.end_line();
        }
        if self.word.width <= self.room {
            self.line.append(&mut self.word);
            return;
        }
        for span in std::mem::take(&mut self.word).spans {
            for grapheme in span.content.graphemes(true) {
                if self.line.width > 0 && self.line.width + cells(grapheme) > self.room {
                    self.end_line();
                }
                self.line.push(grapheme, span.style);
            }
        }
    }
}
