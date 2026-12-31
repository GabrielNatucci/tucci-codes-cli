//! One T3 terminal session, emulated locally. Output is parsed into a grid of cells and
//! only the cells are drawn, so nothing a program prints reaches the outer terminal raw.

use std::num::NonZeroU16;

use serde_json::Value;

use crate::sanitize::clean_line;

const SCROLLBACK: usize = 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermStatus {
    Starting,
    Running,
    Ended(String),
}

/// Answers to the queries shells and editors block on.
#[derive(Default)]
struct Replies(String);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        first: Option<u8>,
        _second: Option<u8>,
        params: &[&[u16]],
        action: char,
    ) {
        let param = params
            .first()
            .and_then(|param| param.first())
            .copied()
            .unwrap_or(0);
        match (first, action, param) {
            (None, 'n', 5) => self.0.push_str("\x1b[0n"),
            (None, 'n', 6) => {
                let (row, col) = screen.cursor_position();
                self.0.push_str(&format!("\x1b[{};{}R", row + 1, col + 1));
            }
            (None, 'c', 0) => self.0.push_str("\x1b[?1;2c"),
            _ => {}
        }
    }
}

pub struct TermPane {
    parser: vt100::Parser<Replies>,
    pub status: TermStatus,
}

fn cells(value: u16) -> NonZeroU16 {
    NonZeroU16::new(value).unwrap_or(NonZeroU16::MIN)
}

fn new_parser(rows: u16, cols: u16) -> vt100::Parser<Replies> {
    vt100::Parser::new_with_callbacks(cells(rows), cells(cols), SCROLLBACK, Replies::default())
}

impl TermPane {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: new_parser(rows, cols),
            status: TermStatus::Starting,
        }
    }

    /// Applies one `terminal.attach` stream item. Returns what the program is owed in reply.
    pub fn apply(&mut self, event: &Value) -> Option<String> {
        match event["type"].as_str()? {
            "snapshot" | "restarted" | "started" => {
                let snapshot = &event["snapshot"];
                let (rows, cols) = self.size();
                let (rows, cols) = grid(snapshot).unwrap_or((rows, cols));
                self.parser = new_parser(rows, cols);
                self.parser
                    .process(snapshot["history"].as_str().unwrap_or_default().as_bytes());
                self.parser.callbacks_mut().0.clear();
                self.status = match snapshot["status"].as_str() {
                    Some("exited") => ended(snapshot),
                    Some("error") => failed(&snapshot["error"]),
                    Some("starting") => TermStatus::Starting,
                    _ => TermStatus::Running,
                };
            }
            "output" => {
                self.parser.process(event["data"].as_str()?.as_bytes());
                let replies = std::mem::take(&mut self.parser.callbacks_mut().0);
                return Some(replies).filter(|replies| !replies.is_empty());
            }
            "activity" => {
                if let Some((rows, cols)) = grid(event) {
                    self.parser.set_size(cells(rows), cells(cols));
                }
            }
            "cleared" => {
                let (rows, cols) = self.size();
                self.parser = new_parser(rows, cols);
            }
            "exited" => self.status = ended(event),
            "closed" if !matches!(self.status, TermStatus::Ended(_)) => {
                self.status = TermStatus::Ended("terminal encerrado".into());
            }
            "error" => self.status = failed(&event["message"]),
            _ => {}
        }
        None
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    /// Rows and columns.
    pub fn size(&self) -> (u16, u16) {
        let (rows, cols) = self.screen().size();
        (rows.get(), cols.get())
    }

    pub fn contents(&self) -> String {
        self.screen().contents()
    }

    /// Moves back into the scrollback for positive deltas, towards live output for negative.
    pub fn scroll(&mut self, delta: isize) {
        let screen = self.parser.screen_mut();
        let target = screen.scrollback().saturating_add_signed(delta);
        screen.set_scrollback(target.min(SCROLLBACK));
    }
}

fn grid(value: &Value) -> Option<(u16, u16)> {
    let side = |key: &str| {
        u16::try_from(value[key].as_u64()?)
            .ok()
            .filter(|side| *side > 0)
    };
    Some((side("rows")?, side("cols")?))
}

fn ended(value: &Value) -> TermStatus {
    TermStatus::Ended(match value["exitCode"].as_i64() {
        Some(code) => format!("processo terminou (código {code})"),
        None => "processo terminou".into(),
    })
}

fn failed(message: &Value) -> TermStatus {
    TermStatus::Ended(format!(
        "erro: {}",
        clean_line(message.as_str().unwrap_or("desconhecido"))
    ))
}
