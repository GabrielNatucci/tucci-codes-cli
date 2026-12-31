//! Key events to the bytes a terminal application expects (xterm encoding).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub fn encode(key: &KeyEvent, application_cursor: bool) -> Option<String> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let meta = if alt { "\x1b" } else { "" };
    let encoded = match key.code {
        KeyCode::Char(c) if ctrl => format!("{meta}{}", control(c)?),
        KeyCode::Char(c) => format!("{meta}{c}"),
        KeyCode::Enter => format!("{meta}\r"),
        KeyCode::Tab => format!("{meta}\t"),
        KeyCode::Backspace if ctrl => format!("{meta}\x08"),
        KeyCode::Backspace => format!("{meta}\x7f"),
        KeyCode::Esc => format!("{meta}\x1b"),
        KeyCode::BackTab => "\x1b[Z".into(),
        KeyCode::Up => cursor('A', key.modifiers, application_cursor),
        KeyCode::Down => cursor('B', key.modifiers, application_cursor),
        KeyCode::Right => cursor('C', key.modifiers, application_cursor),
        KeyCode::Left => cursor('D', key.modifiers, application_cursor),
        KeyCode::Home => cursor('H', key.modifiers, application_cursor),
        KeyCode::End => cursor('F', key.modifiers, application_cursor),
        KeyCode::Insert => tilde(2, key.modifiers),
        KeyCode::Delete => tilde(3, key.modifiers),
        KeyCode::PageUp => tilde(5, key.modifiers),
        KeyCode::PageDown => tilde(6, key.modifiers),
        KeyCode::F(n @ 1..=4) => {
            let letter = char::from(b'P' + n - 1);
            match modifier(key.modifiers) {
                1 => format!("\x1bO{letter}"),
                modifier => format!("\x1b[1;{modifier}{letter}"),
            }
        }
        KeyCode::F(n @ 5..=12) => tilde(
            [15, 17, 18, 19, 20, 21, 23, 24][usize::from(n) - 5],
            key.modifiers,
        ),
        _ => return None,
    };
    Some(encoded)
}

/// Pasted text for the shell. Line breaks become Enter, and an end marker inside the text
/// is dropped so it cannot close the bracket early and run what follows.
pub fn paste(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\n");
    if bracketed {
        let text = text.replace('\x1b', "").replace("[201~", "");
        format!("\x1b[200~{text}\x1b[201~")
    } else {
        text.replace('\n', "\r")
    }
}

fn control(c: char) -> Option<char> {
    let byte = match c.to_ascii_lowercase() {
        c @ 'a'..='z' => c as u8 - b'a' + 1,
        ' ' | '2' | '@' => 0,
        '3' | '[' => 0x1b,
        '4' | '\\' => 0x1c,
        '5' | ']' => 0x1d,
        '6' | '^' => 0x1e,
        '7' | '_' | '/' => 0x1f,
        '8' | '?' => 0x7f,
        _ => return None,
    };
    Some(byte.into())
}

fn modifier(modifiers: KeyModifiers) -> u8 {
    1 + u8::from(modifiers.contains(KeyModifiers::SHIFT))
        + 2 * u8::from(modifiers.contains(KeyModifiers::ALT))
        + 4 * u8::from(modifiers.contains(KeyModifiers::CONTROL))
}

fn cursor(letter: char, modifiers: KeyModifiers, application: bool) -> String {
    match modifier(modifiers) {
        1 if application => format!("\x1bO{letter}"),
        1 => format!("\x1b[{letter}"),
        modifier => format!("\x1b[1;{modifier}{letter}"),
    }
}

fn tilde(code: u8, modifiers: KeyModifiers) -> String {
    match modifier(modifiers) {
        1 => format!("\x1b[{code}~"),
        modifier => format!("\x1b[{code};{modifier}~"),
    }
}
