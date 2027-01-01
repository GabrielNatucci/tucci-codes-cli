//! CommonMark and GFM, drawn as styled lines that never exceed the width they are given.
//!
//! The source is untrusted. Entities such as `&#27;` only become characters while parsing, so
//! text is cleaned after it, and nothing is ever written as a terminal escape: a link shows
//! its label, without an OSC 8 target.

use std::borrow::Cow;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
    TextMergeStream,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::sanitize::{clean, clean_line};
use crate::text::{chop, fit, width, wrap_spans};
use crate::theme::Theme;

/// A table column is never squeezed below this; the rows are listed one by one instead.
const NARROWEST_COLUMN: usize = 12;
const CURSOR: &str = "▍";
/// Longer last lines of an unfinished message are shown as they are.
const LONGEST_REPAIR: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub theme: Theme,
    pub base: Style,
    /// Line breaks are kept as typed, which is how T3 shows what the user wrote.
    pub breaks: bool,
    /// The message is still being written: open markup is closed and a cursor is shown.
    pub streaming: bool,
}

pub fn render(source: &str, room: u16, look: Look) -> Vec<Line<'static>> {
    let source = if look.streaming {
        complete(source)
    } else {
        source.into()
    };
    let room = usize::from(room.max(1));
    let mut page = Page {
        look,
        room,
        lines: Vec::new(),
        frames: Vec::new(),
        lists: Vec::new(),
        styles: vec![look.base],
        inline: Vec::new(),
        gap: false,
        link: None,
        code: None,
        table: Table::default(),
    };
    for event in TextMergeStream::new(Parser::new_ext(&source, options())) {
        page.event(event);
    }
    page.flush();
    let mut lines = page.lines;
    if look.streaming {
        let cursor = Span::styled(CURSOR, look.base.fg(look.theme.blue));
        match lines.last_mut() {
            Some(line) if line_width(&line.spans) < room => line.spans.push(cursor),
            _ => lines.push(Line::from(cursor)),
        }
    }
    lines
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
}

fn line_width(spans: &[Span]) -> usize {
    spans.iter().map(|span| width(&span.content)).sum()
}

/// What encloses a block, drawn to the left of each of its lines.
enum Frame {
    Quote(Style),
    /// The marker is taken by the item's first line; the others are indented as much.
    Item {
        marker: Option<Span<'static>>,
        indent: usize,
    },
}

#[derive(Default)]
struct Table {
    alignments: Vec<Alignment>,
    header: Vec<Cell>,
    rows: Vec<Vec<Cell>>,
    row: Vec<Cell>,
}

type Cell = Vec<Span<'static>>;

struct Page {
    look: Look,
    room: usize,
    lines: Vec<Line<'static>>,
    frames: Vec<Frame>,
    /// The next number of each open list, or `None` for bullets.
    lists: Vec<Option<u64>>,
    styles: Vec<Style>,
    inline: Vec<Span<'static>>,
    /// The previous block wants an empty line before the next one.
    gap: bool,
    /// The open link's target, and how much text there was before its label.
    link: Option<(String, usize)>,
    /// The open code block's language and text.
    code: Option<(String, String)>,
    table: Table,
}

impl Page {
    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => match &mut self.code {
                Some((_, code)) => code.push_str(&text),
                None => self.prose(&clean_line(&text)),
            },
            Event::Code(code) => {
                let theme = self.look.theme;
                let raised = self.look.base.bg == Some(theme.bg_raised);
                let behind = if raised {
                    theme.bg_dark
                } else {
                    theme.bg_raised
                };
                self.push(clean_line(&code), self.style().fg(theme.blue).bg(behind));
            }
            Event::SoftBreak if !self.look.breaks => self.push(" ".into(), self.style()),
            Event::SoftBreak | Event::HardBreak => self.push("\n".into(), self.style()),
            Event::Html(html) | Event::InlineHtml(html) => self.html(&html),
            Event::Rule => {
                self.begin();
                let rule = "─".repeat(self.inner());
                self.emit(vec![Span::styled(rule, self.look.theme.lines())]);
                self.gap = true;
            }
            Event::TaskListMarker(done) => self.task(done),
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        let theme = self.look.theme;
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.begin(),
            Tag::Heading { level, .. } => {
                self.begin();
                self.styled(|style| heading(style, level, &theme));
            }
            Tag::BlockQuote(kind) => {
                self.begin();
                let (color, title) = match kind {
                    None => (theme.muted, None),
                    Some(BlockQuoteKind::Note) => (theme.blue, Some("Nota")),
                    Some(BlockQuoteKind::Tip) => (theme.green, Some("Dica")),
                    Some(BlockQuoteKind::Important) => (theme.magenta, Some("Importante")),
                    Some(BlockQuoteKind::Warning) => (theme.yellow, Some("Aviso")),
                    Some(BlockQuoteKind::Caution) => (theme.red, Some("Cuidado")),
                };
                let color = Style::new().fg(color);
                self.frames.push(Frame::Quote(color));
                if let Some(title) = title {
                    let style = color.add_modifier(Modifier::BOLD);
                    self.emit(vec![Span::styled(title, style)]);
                }
            }
            Tag::CodeBlock(kind) => {
                self.begin();
                let language = match &kind {
                    CodeBlockKind::Fenced(info) => clean_line(info),
                    CodeBlockKind::Indented => String::new(),
                };
                let language = language.split([' ', ',']).next().unwrap_or_default();
                self.code = Some((language.into(), String::new()));
            }
            Tag::List(first) => {
                self.begin();
                self.lists.push(first);
            }
            Tag::Item => {
                self.begin();
                let depth = self.lists.len();
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        let marker = format!("{number}. ");
                        *number = number.saturating_add(1);
                        Span::styled(marker, Style::new().fg(theme.orange))
                    }
                    _ => {
                        let bullet = ["• ", "◦ ", "▪ "][depth.saturating_sub(1) % 3];
                        Span::styled(bullet, Style::new().fg(theme.orange))
                    }
                };
                self.frames.push(Frame::Item {
                    indent: width(&marker.content),
                    marker: Some(marker),
                });
            }
            Tag::Table(alignments) => {
                self.begin();
                self.table = Table {
                    alignments,
                    ..Table::default()
                };
            }
            Tag::TableHead => self.styled(|style| style.fg(theme.cyan).bold()),
            Tag::Emphasis => self.styled(|style| style.italic()),
            Tag::Strong => self.styled(|style| style.bold()),
            Tag::Strikethrough => self.styled(|style| style.crossed_out()),
            Tag::Link { dest_url, .. } => {
                self.styled(|style| link(style, &theme));
                self.link = Some((clean_line(&dest_url), self.inline.len()));
            }
            Tag::Image { dest_url, .. } => {
                self.push("imagem: ".into(), self.style().fg(theme.muted));
                self.styled(|style| link(style, &theme));
                self.link = Some((clean_line(&dest_url), self.inline.len()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush();
                self.gap = true;
            }
            TagEnd::HtmlBlock => {
                if let Some(last) = self.inline.last_mut() {
                    let text = last.content.trim_end_matches('\n').to_string();
                    last.content = text.into();
                }
                self.flush();
                self.gap = true;
            }
            TagEnd::Heading(_) => {
                self.flush();
                self.styles.pop();
                self.gap = true;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.frames.pop();
                self.gap = true;
            }
            TagEnd::CodeBlock => {
                if let Some((language, code)) = self.code.take() {
                    self.draw_code(&language, &clean(&code));
                }
                self.gap = true;
            }
            TagEnd::List(_) => {
                self.lists.pop();
                // Inside an item, whether the list is loose decides.
                if !matches!(self.frames.last(), Some(Frame::Item { .. })) {
                    self.gap = true;
                }
            }
            TagEnd::Item => {
                self.flush();
                if let Some(Frame::Item {
                    marker: Some(_), ..
                }) = self.frames.last()
                {
                    self.emit(vec![]);
                }
                self.frames.pop();
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.inline);
                self.table.row.push(cell);
            }
            TagEnd::TableHead => {
                self.styles.pop();
                self.table.header = std::mem::take(&mut self.table.row);
            }
            TagEnd::TableRow => {
                let row = std::mem::take(&mut self.table.row);
                self.table.rows.push(row);
            }
            TagEnd::Table => {
                let table = std::mem::take(&mut self.table);
                self.draw_table(&table);
                self.gap = true;
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link | TagEnd::Image => {
                // Without a label there is nothing else to show.
                if let Some((target, before)) = self.link.take()
                    && self.inline.len() == before
                {
                    self.push(fit(&target, 40), self.style());
                }
                self.styles.pop();
            }
            _ => {}
        }
    }

    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or(self.look.base)
    }

    fn styled(&mut self, change: impl FnOnce(Style) -> Style) {
        self.styles.push(change(self.style()));
    }

    fn push(&mut self, text: String, style: Style) {
        if !text.is_empty() {
            self.inline.push(Span::styled(text, style));
        }
    }

    /// Text outside code. GFM also links addresses written without any markup.
    fn prose(&mut self, text: &str) {
        let style = self.style();
        let mut rest = text;
        while self.link.is_none()
            && let Some((start, end)) = address(rest)
        {
            self.push(rest[..start].into(), style);
            self.push(rest[start..end].into(), link(style, &self.look.theme));
            rest = &rest[end..];
        }
        self.push(rest.into(), style);
    }

    /// Markup is not interpreted, only shown, except for the line breaks tables rely on.
    fn html(&mut self, html: &str) {
        let tag: String = html.chars().filter(|c| !c.is_whitespace()).collect();
        if matches!(tag.to_ascii_lowercase().as_str(), "<br>" | "<br/>") {
            self.push("\n".into(), self.style());
        } else {
            self.push(clean(html), self.style().fg(self.look.theme.muted));
        }
    }

    fn task(&mut self, done: bool) {
        let theme = self.look.theme;
        let (mark, color) = if done {
            ("[✓] ", theme.mint)
        } else {
            ("[ ] ", theme.blue)
        };
        if let Some(Frame::Item { marker, indent }) = self.frames.last_mut() {
            *indent = width(mark);
            *marker = Some(Span::styled(mark, Style::new().fg(color)));
        }
    }

    /// Cells left for content inside the open frames.
    fn inner(&self) -> usize {
        let (_, used) = self.prefix();
        self.room.saturating_sub(used).max(1)
    }

    /// How many of the open frames are drawn, and their width. Deep nesting stops indenting
    /// half way through, so there is always room for the text.
    fn prefix(&self) -> (usize, usize) {
        let mut used = 0;
        for (at, frame) in self.frames.iter().enumerate() {
            let size = match frame {
                Frame::Quote(_) => 2,
                Frame::Item { indent, .. } => *indent,
            };
            if used + size > self.room / 2 {
                return (at, used);
            }
            used += size;
        }
        (self.frames.len(), used)
    }

    fn emit(&mut self, content: Vec<Span<'static>>) {
        let (drawn, _) = self.prefix();
        let mut spans = Vec::new();
        for (at, frame) in self.frames.iter_mut().enumerate() {
            let span = match frame {
                Frame::Quote(style) => Span::styled("▎ ", *style),
                Frame::Item { marker, indent } => match marker.take() {
                    Some(marker) => marker,
                    None => Span::raw(" ".repeat(*indent)),
                },
            };
            if at < drawn {
                spans.push(span);
            }
        }
        spans.extend(content);
        self.lines.push(Line::from(spans));
    }

    /// Ends the text before a block and separates the two.
    fn begin(&mut self) {
        self.flush();
        if std::mem::take(&mut self.gap) && !self.lines.is_empty() {
            self.emit(vec![]);
        }
    }

    fn flush(&mut self) {
        if self.inline.is_empty() {
            return;
        }
        let inline = std::mem::take(&mut self.inline);
        self.begin();
        for line in wrap_spans(&inline, self.inner()) {
            self.emit(line);
        }
    }

    fn draw_code(&mut self, language: &str, code: &str) {
        let theme = self.look.theme;
        let room = self.inner();
        let text = Style::new().fg(theme.fg_dark).bg(theme.bg_dark);
        let edge = theme.lines().bg(theme.bg_dark);
        // The code touches neither the gutter nor the right edge.
        let inside = room.saturating_sub(3).max(1);
        let framed = room > 8;
        if framed {
            let label = if language.is_empty() {
                String::new()
            } else {
                format!(" {} ", fit(language, room - 5))
            };
            let rule = "─".repeat(room - 2 - width(&label));
            self.emit(vec![
                Span::styled("╭─", edge),
                Span::styled(label, edge.fg(theme.orange)),
                Span::styled(rule, edge),
            ]);
        }
        for line in code.strip_suffix('\n').unwrap_or(code).split('\n') {
            if !framed {
                for part in chop(line, room) {
                    self.emit(vec![Span::styled(part, text)]);
                }
                continue;
            }
            for (at, part) in chop(line, inside).into_iter().enumerate() {
                // A dashed gutter marks the rest of a line that did not fit.
                let gutter = if at == 0 { "│ " } else { "┆ " };
                let fill = " ".repeat((room - 2).saturating_sub(width(&part)));
                self.emit(vec![
                    Span::styled(gutter, edge),
                    Span::styled(part + &fill, text),
                ]);
            }
        }
        if framed {
            let rule = format!("╰{}", "─".repeat(room - 1));
            self.emit(vec![Span::styled(rule, edge)]);
        }
    }

    fn draw_table(&mut self, table: &Table) {
        let Some(widths) = columns(table, self.inner()) else {
            return self.list_rows(table);
        };
        let lines = self.look.theme.lines();
        let rule: Vec<_> = widths.iter().map(|size| "─".repeat(*size)).collect();
        let rule = rule.join("─┼─");
        let wrapped = |row: &[Cell]| -> Vec<Vec<Cell>> {
            let cells = widths.iter().enumerate();
            cells
                .map(|(at, size)| wrap_spans(row.get(at).map_or(&[], Vec::as_slice), *size))
                .collect()
        };
        let header = wrapped(&table.header);
        let rows: Vec<_> = table.rows.iter().map(|row| wrapped(row)).collect();
        // Once a cell takes several lines, rows can only be told apart by a line between them.
        let tall = rows.iter().flatten().any(|cell| cell.len() > 1);
        self.draw_row(&header, &widths, &table.alignments);
        for (at, row) in rows.iter().enumerate() {
            if at == 0 || tall {
                self.emit(vec![Span::styled(rule.clone(), lines)]);
            }
            self.draw_row(row, &widths, &table.alignments);
        }
    }

    fn draw_row(&mut self, row: &[Vec<Cell>], widths: &[usize], alignments: &[Alignment]) {
        let height = row.iter().map(Vec::len).max().unwrap_or(1);
        for line in 0..height {
            let mut spans = Vec::new();
            for (at, size) in widths.iter().enumerate() {
                if at > 0 {
                    spans.push(Span::styled(" │ ", self.look.theme.lines()));
                }
                let cell = row[at].get(line).cloned().unwrap_or_default();
                let free = size.saturating_sub(line_width(&cell));
                let left = match alignments.get(at) {
                    Some(Alignment::Right) => free,
                    Some(Alignment::Center) => free / 2,
                    _ => 0,
                };
                spans.push(Span::raw(" ".repeat(left)));
                spans.extend(cell);
                spans.push(Span::raw(" ".repeat(free - left)));
            }
            self.emit(spans);
        }
    }

    /// The table for narrow places: each row becomes a group of "column: value" lines.
    fn list_rows(&mut self, table: &Table) {
        let theme = self.look.theme;
        let room = self.inner();
        for (at, row) in table.rows.iter().enumerate() {
            if at > 0 {
                let rule = "─".repeat(room.min(NARROWEST_COLUMN));
                self.emit(vec![Span::styled(rule, theme.lines())]);
            }
            for (at, cell) in row.iter().enumerate().filter(|(_, cell)| !cell.is_empty()) {
                let mut spans = table.header.get(at).cloned().unwrap_or_default();
                if !spans.is_empty() {
                    spans.push(Span::styled(": ", theme.muted()));
                }
                spans.extend(cell.iter().cloned());
                for line in wrap_spans(&spans, room) {
                    self.emit(line);
                }
            }
        }
        if table.rows.is_empty() {
            for cell in &table.header {
                for line in wrap_spans(cell, room) {
                    self.emit(line);
                }
            }
        }
    }
}

/// The width of each column, or `None` if they do not fit side by side.
fn columns(table: &Table, room: usize) -> Option<Vec<usize>> {
    let count = table.header.len();
    let mut left = room.checked_sub(3 * count.checked_sub(1)?)?;
    let natural = |at: usize| {
        let rows = table.rows.iter().filter_map(|row| row.get(at));
        let cells = rows.chain(table.header.get(at));
        let widest = |cell: &Cell| {
            let lines = wrap_spans(cell, usize::MAX);
            lines.iter().map(|line| line_width(line)).max()
        };
        cells.filter_map(widest).max().unwrap_or(0).max(1)
    };
    // The narrowest take what they need, and the others share what remains.
    let mut order: Vec<_> = (0..count).map(|at| (natural(at), at)).collect();
    order.sort_unstable();
    let mut widths = vec![0; count];
    for (done, (natural, at)) in order.into_iter().enumerate() {
        let share = left / (count - done);
        if natural > share && share < NARROWEST_COLUMN {
            return None;
        }
        widths[at] = natural.min(share);
        left -= widths[at];
    }
    Some(widths)
}

fn heading(style: Style, level: HeadingLevel, theme: &Theme) -> Style {
    let style = style.bold();
    match level {
        HeadingLevel::H1 => style.fg(theme.blue).underlined(),
        HeadingLevel::H2 => style.fg(theme.yellow),
        HeadingLevel::H3 => style.fg(theme.green),
        HeadingLevel::H4 => style.fg(theme.teal),
        HeadingLevel::H5 => style.fg(theme.magenta),
        HeadingLevel::H6 => style.fg(theme.purple),
    }
}

fn link(style: Style, theme: &Theme) -> Style {
    style.fg(theme.sky).underlined()
}

/// The first web address in the text, without the punctuation that ends its sentence.
fn address(text: &str) -> Option<(usize, usize)> {
    let starts = text.match_indices("http").map(|(at, _)| at);
    for start in starts {
        let rest = &text[start..];
        let Some(host) = rest
            .strip_prefix("https://")
            .or_else(|| rest.strip_prefix("http://"))
        else {
            continue;
        };
        let inside_word = text[..start].ends_with(|c: char| c.is_alphanumeric());
        if inside_word || !host.starts_with(|c: char| c.is_alphanumeric() || c == '[') {
            continue;
        }
        let end = rest.find([' ', '<']).unwrap_or(rest.len());
        let mut found = &rest[..end];
        let opened = found.matches('(').count();
        let mut closed = found.matches(')').count();
        while let Some(last) = found.chars().next_back() {
            match last {
                ')' if closed > opened => closed -= 1,
                '?' | '!' | '.' | ',' | ':' | ';' | '*' | '_' | '"' | '\'' => {}
                _ => break,
            }
            found = &found[..found.len() - last.len_utf8()];
        }
        return Some((start, start + found.len()));
    }
    None
}

/// Closes what an unfinished message leaves open on its last line, so that it does not show
/// as raw markup until the rest arrives.
fn complete(source: &str) -> Cow<'_, str> {
    let text = source.trim_end();
    let literal = Parser::new_ext(text, options())
        .into_offset_iter()
        .filter(|(event, _)| matches!(event, Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)))
        .last();
    if literal.is_some_and(|(_, range)| range.end >= text.len()) {
        return source.into();
    }
    let start = text.rfind('\n').map_or(0, |at| at + 1);
    let (before, line) = text.split_at(start);
    // `-` or `=` would turn the paragraph above into a heading; the others mean nothing yet.
    let mark = line.trim_start();
    if let Some(first) = mark.chars().next()
        && "-=*`~#".contains(first)
        && mark.chars().all(|c| c == first)
    {
        return before.into();
    }
    if line.len() > LONGEST_REPAIR {
        return source.into();
    }
    let (kept, closers) = open_marks(line);
    if closers.is_empty() && kept == line.len() {
        return text.into();
    }
    format!("{before}{}{closers}", line[..kept].trim_end()).into()
}

/// How much of the line to keep, and what closes the code, link and emphasis open in it.
fn open_marks(line: &str) -> (usize, String) {
    let mut open: Vec<&str> = Vec::new();
    let closing = |open: &[&str]| open.iter().rev().copied().collect::<String>();
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        let run = &rest[..rest.len() - rest.trim_start_matches(c).len()];
        let after = at + run.len();
        match c {
            '\\' => {
                let escaped = line[at + 1..].chars().next();
                at += 1 + escaped.map_or(0, char::len_utf8);
                continue;
            }
            '`' => {
                let Some(end) = find_run(&line[after..], run) else {
                    return if after == line.len() {
                        (at, closing(&open))
                    } else {
                        (line.len(), run.to_string() + &closing(&open))
                    };
                };
                at = after + end + run.len();
                continue;
            }
            ']' if line[after..].starts_with('(') && run.len() == 1 => {
                match line[after..].find(')') {
                    Some(end) => at = after + end + 1,
                    None if line[after..].contains(' ') => at = after,
                    None => return (line.len(), format!("){}", closing(&open))),
                }
                continue;
            }
            '*' | '~' if c == '*' || run.len() == 2 => {
                let spaced = |c: Option<char>| c.is_none_or(char::is_whitespace);
                let previous = line[..at].chars().next_back();
                // `***` opens both kinds, which may then close one at a time.
                let mut left = run.len();
                while !spaced(previous)
                    && let Some(mark) = open
                        .iter()
                        .rposition(|mark| mark.starts_with(c) && mark.len() <= left)
                {
                    left -= open.remove(mark).len();
                }
                if left < run.len() {
                    // It closed something.
                } else if after == line.len() {
                    return (at, closing(&open));
                } else if !spaced(line[after..].chars().next())
                    && !previous.is_some_and(char::is_alphanumeric)
                {
                    let (one, pairs) = run.split_at(run.len() % 2);
                    open.extend((!one.is_empty()).then_some(one));
                    open.extend((0..pairs.len() / 2).map(|_| &pairs[..2]));
                }
            }
            _ => {}
        }
        at = after;
    }
    (line.len(), closing(&open))
}

/// Where a run of exactly these backticks starts.
fn find_run(text: &str, run: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(found) = text[at..].find('`') {
        let start = at + found;
        let rest = &text[start..];
        let size = rest.len() - rest.trim_start_matches('`').len();
        if size == run.len() {
            return Some(start);
        }
        at = start + size;
    }
    None
}
