use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};
use tucci::keys::{encode, paste};
use tucci::term::{TermPane, TermStatus};

fn key(code: KeyCode, modifiers: KeyModifiers) -> Option<String> {
    encode(&KeyEvent::new(code, modifiers), false)
}
const NONE: KeyModifiers = KeyModifiers::NONE;
const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const ALT: KeyModifiers = KeyModifiers::ALT;

#[test]
fn shell_keys_use_the_bytes_a_terminal_sends() {
    let cases = [
        (KeyCode::Char('a'), NONE, "a"),
        (KeyCode::Char('ç'), NONE, "ç"),
        (KeyCode::Char('A'), KeyModifiers::SHIFT, "A"),
        (KeyCode::Enter, NONE, "\r"),
        (KeyCode::Backspace, NONE, "\x7f"),
        (KeyCode::Tab, NONE, "\t"),
        (KeyCode::BackTab, KeyModifiers::SHIFT, "\x1b[Z"),
        (KeyCode::Esc, NONE, "\x1b"),
        (KeyCode::Char('c'), CTRL, "\x03"),
        (KeyCode::Char('d'), CTRL, "\x04"),
        (KeyCode::Char('h'), CTRL, "\x08"),
        (KeyCode::Char('j'), CTRL, "\n"),
        (KeyCode::Char('l'), CTRL, "\x0c"),
        (KeyCode::Char('z'), CTRL, "\x1a"),
        (KeyCode::Char(' '), CTRL, "\0"),
        (KeyCode::Char('4'), CTRL, "\x1c"),
        (KeyCode::Char('7'), CTRL, "\x1f"),
        (KeyCode::Char('b'), ALT, "\x1bb"),
        (KeyCode::Up, NONE, "\x1b[A"),
        (KeyCode::Left, CTRL, "\x1b[1;5D"),
        (KeyCode::Home, NONE, "\x1b[H"),
        (KeyCode::Delete, NONE, "\x1b[3~"),
        (KeyCode::PageUp, NONE, "\x1b[5~"),
        (KeyCode::F(1), NONE, "\x1bOP"),
        (KeyCode::F(5), NONE, "\x1b[15~"),
        (KeyCode::F(12), NONE, "\x1b[24~"),
    ];
    for (code, modifiers, wanted) in cases {
        assert_eq!(
            key(code, modifiers).as_deref(),
            Some(wanted),
            "{code:?} {modifiers:?}"
        );
    }
    assert_eq!(
        encode(&KeyEvent::new(KeyCode::Up, NONE), true).as_deref(),
        Some("\x1bOA")
    );
}

#[test]
fn a_paste_cannot_break_out_of_its_brackets() {
    assert_eq!(paste("a\nb", false), "a\rb");
    assert_eq!(paste("a\x1b[201~\nrm", true), "\x1b[200~a\nrm\x1b[201~");
}

fn snapshot(history: &str) -> Value {
    json!({"type": "snapshot", "snapshot": {"status": "running", "history": history, "cols": 20, "rows": 4, "exitCode": null}})
}
fn output(data: &str) -> Value {
    json!({"type": "output", "data": data})
}

#[test]
fn draws_history_then_live_output_on_the_shared_grid() {
    let mut pane = TermPane::new(10, 40);
    assert_eq!(pane.apply(&snapshot("$ ls\r\n")), None);
    assert_eq!((pane.size(), &pane.status), ((4, 20), &TermStatus::Running));
    pane.apply(&output("\x1b[32mverde\x1b[0m"));
    assert_eq!(pane.contents(), "$ ls\nverde");
    pane.apply(&json!({"type": "activity", "hasRunningSubprocess": false, "label": "x", "cols": 30, "rows": 6}));
    assert_eq!(pane.size(), (6, 30));
    pane.apply(&json!({"type": "cleared"}));
    assert_eq!(pane.contents(), "");
}

#[test]
fn answers_terminal_queries_from_live_output_only() {
    let mut pane = TermPane::new(4, 20);
    assert_eq!(
        pane.apply(&snapshot("ab\x1b[6n")),
        None,
        "replayed queries were answered long ago"
    );
    assert_eq!(
        pane.apply(&output("\x1b[6n\x1b[c")).as_deref(),
        Some("\x1b[1;3R\x1b[?1;2c")
    );
    assert_eq!(pane.apply(&output("x")), None);
}

#[test]
fn scrollback_and_exit() {
    let mut pane = TermPane::new(4, 20);
    pane.apply(&snapshot("1\r\n2\r\n3\r\n4\r\n5\r\n6"));
    assert_eq!(pane.contents(), "3\n4\n5\n6");
    pane.scroll(2);
    assert_eq!(pane.contents(), "1\n2\n3\n4");
    pane.scroll(-99);
    assert_eq!(pane.contents(), "3\n4\n5\n6");
    pane.apply(&json!({"type": "exited", "exitCode": 3, "exitSignal": null}));
    assert_eq!(
        pane.status,
        TermStatus::Ended("processo terminou (código 3)".into())
    );
}
