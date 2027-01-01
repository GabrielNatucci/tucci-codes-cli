use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use tucci::markdown::{Look, render};
use tucci::text::{fit, width, wrap};
use tucci::theme::Theme;

const THEME: Theme = Theme::TRUE_COLOR;

fn look() -> Look {
    Look {
        theme: THEME,
        base: Style::new().fg(THEME.fg),
        breaks: false,
        streaming: false,
    }
}
fn rows(lines: &[Line]) -> Vec<String> {
    let text = |line: &Line| line.spans.iter().map(|s| s.content.as_ref()).collect();
    lines
        .iter()
        .map(|line| -> String { text(line) })
        .map(|line| line.trim_end().to_string())
        .collect()
}
fn plain(source: &str, room: u16) -> Vec<String> {
    rows(&render(source, room, look()))
}
fn streamed(source: &str) -> Vec<String> {
    let look = Look {
        streaming: true,
        ..look()
    };
    rows(&render(source, 60, look))
}
fn span(source: &str, text: &str) -> Span<'static> {
    let lines = render(source, 60, look());
    let mut spans = lines.into_iter().flat_map(|line| line.spans);
    spans
        .find(|span| span.content == text)
        .unwrap_or_else(|| panic!("no span {text:?} in {source:?}"))
}

#[test]
fn headings_and_inline_styles_lose_their_markup() {
    assert_eq!(
        plain("# Um\n## Dois\ntexto **forte** *leve* ~~fora~~ `a  b`", 60),
        ["Um", "", "Dois", "", "texto forte leve fora a  b"]
    );
    let has = |source, text, modifier| span(source, text).style.add_modifier.contains(modifier);
    assert!(has("# Um", "Um", Modifier::BOLD));
    assert!(has("**forte**", "forte", Modifier::BOLD));
    assert!(has("*leve*", "leve", Modifier::ITALIC));
    assert!(has("~~fora~~", "fora", Modifier::CROSSED_OUT));
    assert!(has(
        "***os dois***",
        "os dois",
        Modifier::BOLD | Modifier::ITALIC
    ));
    assert_ne!(span("# a", "a").style.fg, span("## a", "a").style.fg);
    assert_eq!(span("`x`", "x").style.fg, Some(THEME.blue));
    assert_eq!(span("`x`", "x").style.bg, Some(THEME.bg_raised));
}

#[test]
fn lists_nest_count_and_align_their_continuation_lines() {
    let source =
        "9. nove\n10. dez palavras aqui\n    - dentro\n      - fundo\n- [x] feito\n- [ ] falta";
    assert_eq!(
        plain(source, 18),
        [
            "9. nove",
            "10. dez palavras",
            "    aqui",
            "    ◦ dentro",
            "      ▪ fundo",
            "",
            "[✓] feito",
            "[ ] falta",
        ]
    );
    assert_eq!(plain("- a\n\n- b\n-", 20), ["• a", "", "• b", "", "•"]);
    assert_eq!(
        plain("- a\n  ```\n  x\n  ```\n", 12)[..3],
        ["• a", "  ╭─────────", "  │ x"]
    );
}

#[test]
fn quotes_keep_their_bar_on_every_line() {
    assert_eq!(
        plain("> um dois tres\n>\n> - item\n> > mais\n\nfora", 10),
        [
            "▎ um dois",
            "▎ tres",
            "▎",
            "▎ • item",
            "▎",
            "▎ ▎ mais",
            "",
            "fora"
        ]
    );
    assert_eq!(plain("> [!NOTE]\n> oi", 20), ["▎ Nota", "▎ oi"]);
}

#[test]
fn links_show_labels_and_bare_addresses_stay_readable() {
    let lines = plain(
        "veja [o *guia*](https://example.com/muito/longo?a=b \"t\") e ![foto](https://x.y/z.png)",
        80,
    );
    assert_eq!(lines, ["veja o guia e imagem: foto"]);
    assert_eq!(
        plain("[](https://example.com/a)", 60),
        ["https://example.com/a"]
    );
    let bare = "(https://example.com/a_(b)_c). fim";
    assert_eq!(plain(bare, 60), [bare]);
    let address = span(bare, "https://example.com/a_(b)_c");
    assert!(address.style.add_modifier.contains(Modifier::UNDERLINED));
}

#[test]
fn code_blocks_name_their_language_and_keep_every_character() {
    assert_eq!(
        plain("```rust,ignore\nfn  a() {\n\n    **b**\n}\n```", 16),
        [
            "╭─ rust ────────",
            "│ fn  a() {",
            "│",
            "│     **b**",
            "│ }",
            "╰───────────────",
        ]
    );
    assert_eq!(
        plain("```\nabcdefghijklmnop\n```", 12)[1..3],
        ["│ abcdefghi", "┆ jklmnop"]
    );
    assert_eq!(plain("    recuado", 20)[1], "│ recuado");
}

const TABLE: &str =
    "| Nome | Qtd | Meio |\n|:--|--:|:-:|\n| `a` | 1 | x |\n| 漢字 | 200 | **yy** |";

#[test]
fn tables_align_wrap_and_become_lists_when_narrow() {
    assert_eq!(
        plain(TABLE, 40),
        [
            "Nome │ Qtd │ Meio",
            "─────┼─────┼─────",
            "a    │   1 │  x",
            "漢字 │ 200 │  yy",
        ]
    );
    assert_eq!(
        plain(TABLE, 12),
        [
            "Nome: a",
            "Qtd: 1",
            "Meio: x",
            "────────────",
            "Nome: 漢字",
            "Qtd: 200",
            "Meio: yy",
        ]
    );
    let long = "| A | B |\n|-|-|\n| 1 | uma frase bem comprida |\n| 2 | c<br>d |";
    assert_eq!(
        plain(long, 18),
        [
            "A │ B",
            "──┼───────────────",
            "1 │ uma frase bem",
            "  │ comprida",
            "──┼───────────────",
            "2 │ c",
            "  │ d",
        ]
    );
    assert_eq!(plain("| só |\n|-|", 20), ["só"]);
}

#[test]
fn line_breaks_follow_who_wrote_them() {
    assert_eq!(plain("a\nb  \nc", 20), ["a b", "c"]);
    let typed = Look {
        breaks: true,
        ..look()
    };
    assert_eq!(rows(&render("a\nb", 20, typed)), ["a", "b"]);
}

#[test]
fn entities_cannot_bring_control_characters_back() {
    let source = "a&#27;]0;MAL&#7;b &#x1b;[2J &#x202e;x [l&#27;[1m](u) `&#27;`\n\n\
        ```r&#27;[2Jb&#10;c\n\u{1b}[2Jcorpo\n```\n\n<b\u{1b}[2J>\n\n| &#27;[2J |\n|-|\n| &#155;5n |\n\n[](&#27;]0;MAL)";
    for room in [1, 7, 60] {
        for line in render(source, room, look()) {
            for span in &line.spans {
                let bad = |c: char| c.is_control() || c == '\u{202e}';
                assert!(!span.content.contains(bad), "{span:?}");
                assert!(!span.content.contains("MAL"), "{span:?}");
            }
        }
    }
    assert_eq!(
        plain("<script>x</script> <!-- y -->", 60),
        ["<script>x</script> <!-- y -->"]
    );
}

#[test]
fn an_unfinished_message_does_not_flash_raw_markup() {
    for (source, shown) in [
        ("um **dois", "um dois▍"),
        ("um **dois*", "um dois▍"),
        ("um **", "um▍"),
        ("um ***dois** tres", "um dois tres▍"),
        ("um ***dois* tres", "um dois tres▍"),
        ("um `dois", "um dois▍"),
        ("um `", "um▍"),
        ("veja **[guia](https://exa", "veja guia▍"),
        ("2 * 3 e a*b", "2 * 3 e a*b▍"),
        ("`**` e \\*", "** e *▍"),
        ("", "▍"),
    ] {
        assert_eq!(streamed(source), [shown], "{source:?}");
    }
    // A dash below a paragraph is a list about to start, not a heading.
    assert_eq!(streamed("Itens:\n-"), ["Itens:▍"]);
    assert_eq!(span("Itens:\n-", "Itens:").style.fg, Some(THEME.yellow));
    let code = streamed("```py\nx = '**a\n-");
    assert_eq!(code[1..3], ["│ x = '**a", "│ -"], "code is left alone");
}

/// Every prefix of a message, at every width: no panic, no line too long.
#[test]
fn any_prefix_fits_any_width() {
    let source = format!(
        "# T 👩‍👩‍👧 é\n\n> 1. a **b `c`\n>    - [x] 漢字漢字 [l](http://a.b/c)\n\n```rust\nlet x = \"世界\";\n```\n\n{TABLE}\n\n- - - x\n\n***\n<b>q</b> https://a.b/c"
    );
    for (end, _) in source.char_indices() {
        for room in [1, 2, 3, 5, 8, 9, 13, 24, 80] {
            for streaming in [false, true] {
                let look = Look {
                    streaming,
                    ..look()
                };
                for line in render(&source[..end], room, look) {
                    let used: usize = line.spans.iter().map(|s| width(&s.content)).sum();
                    // A wide character cannot be cut in two.
                    assert!(used <= usize::from(room.max(2)), "{room} {line:?}");
                }
            }
        }
    }
}

#[test]
fn hostile_nesting_stays_cheap() {
    let started = std::time::Instant::now();
    let deep = format!("{} fim", ">".repeat(20_000));
    assert!(rows(&render(&deep, 40, look())).concat().contains("fim"));
    for source in [
        "*a ".repeat(20_000),
        "[".repeat(20_000),
        "- ".repeat(5_000) + "x",
        format!(
            "|{}\n|{}\n{}",
            "a|".repeat(500),
            "-|".repeat(500),
            "|\n".repeat(5_000)
        ),
    ] {
        render(&source, 40, look());
        render(
            &source,
            40,
            Look {
                streaming: true,
                ..look()
            },
        );
    }
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

#[test]
fn closers_after_an_address_stay_cheap() {
    let count = 100_000;
    let started = std::time::Instant::now();
    for tail in [")".repeat(count), ").".repeat(count / 2)] {
        let source = format!("https://a.b/c(d){tail}");
        let lines = render(&source, 80, look());
        assert_eq!(lines[0].spans[0].content, "https://a.b/c(d)");
        assert_eq!(rows(&lines).concat(), source);
    }
    // Paired ones belong to the address, however many there are.
    let paired = format!("https://a.b/{}{}", "(".repeat(count), ")".repeat(count));
    let lines = render(&format!("{paired})."), 80, look());
    let linked = lines.iter().flat_map(|line| &line.spans);
    let linked = linked.filter(|span| span.style.fg == Some(THEME.sky));
    let linked: String = linked.map(|span| span.content.as_ref()).collect();
    assert_eq!(linked, paired);
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

#[test]
fn graphemes_are_measured_and_cut_whole() {
    let family = "👩‍👩‍👧";
    assert_eq!(width(family), 2);
    assert_eq!(
        wrap(&family.repeat(3), 4),
        [family.repeat(2), family.into()]
    );
    assert_eq!(fit(&format!("{family}abc"), 4), format!("{family}a…"));
    assert_eq!(wrap("e\u{301}e\u{301}", 1), ["e\u{301}", "e\u{301}"]);
}

#[test]
fn true_color_is_used_only_where_it_is_announced() {
    assert_eq!(Theme::detect(Some("truecolor"), None), Theme::TRUE_COLOR);
    assert_eq!(Theme::detect(None, Some("xterm-direct")), Theme::TRUE_COLOR);
    assert_eq!(Theme::detect(None, Some("xterm-256color")), Theme::INDEXED);
    assert_eq!(Theme::detect(Some(""), None), Theme::INDEXED);
}
