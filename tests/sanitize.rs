use tucci::sanitize::{clean, reveal};

#[test]
fn strips_escape_sequences_whole_so_no_payload_leaks() {
    assert_eq!(clean("a\x1b[2J\x1b[31mb\x1b[0m"), "ab");
    assert_eq!(clean("a\x1b]0;PWNED\x07b\x1b]52;c;ZXZpbA==\x1b\\c"), "abc");
    assert_eq!(
        clean("a\x1bPq#0;2\x1b\\b\x1b_apc\x1b\\c\x1b^pm\x1b\\d"),
        "abcd"
    );
    assert_eq!(clean("a\u{9b}5nb\u{9d}0;x\u{9c}c"), "abc");
}

#[test]
fn an_unterminated_sequence_does_not_hide_later_lines() {
    assert_eq!(clean("a\x1b]0;sem fim\nvisivel"), "a\nvisivel");
    assert_eq!(clean("fim\x1b"), "fim");
}

#[test]
fn keeps_newlines_and_unicode_but_drops_other_controls() {
    assert_eq!(clean("olá\tmundo\r\n🦀\x07\x08\x7f"), "olá    mundo\n🦀");
}

#[test]
fn drops_bidi_overrides_and_invisible_characters() {
    assert_eq!(
        clean("a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{e0041}f"),
        "abcdef"
    );
}

#[test]
fn reveal_names_every_hidden_character_for_approvals() {
    assert_eq!(
        reveal("rm\u{202e} -rf\x1b[8m /\u{200b}x"),
        "rm<U+202E> -rf<U+001B>[8m /<U+200B>x"
    );
    assert_eq!(reveal("linha 1\nlinha 2\tok"), "linha 1\nlinha 2<U+0009>ok");
}
