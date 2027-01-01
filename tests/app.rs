use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::{Buffer, Cell};
use ratatui::style::Color;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};
use tucci::app::{App, Effect, Event, Focus, Mode};
use tucci::icons::Icons;
use tucci::ui;

struct Driver {
    app: App,
    effects: Vec<Effect>,
}

fn thread(id: &str, minute: u32, patch: Value) -> Value {
    let mut base = json!({
        "id": id, "projectId": "p1", "title": format!("conversa {id}"), "interactionMode": "default",
        "runtimeMode": "approval-required", "worktreePath": null,
        "modelSelection": {"instanceId": "codex", "model": "m"},
        "lineage": {"parentThreadId": null, "relationshipToParent": null},
        "latestRunId": null, "status": "idle", "pendingRuntimeRequest": null, "hasActionableProposedPlan": false,
        "updatedAt": "2026-01-01T10:00:00.000Z", "latestUserMessageAt": format!("2026-01-01T10:{minute:02}:00.000Z"),
        "archivedAt": null, "settledOverride": null, "pinnedAt": null
    });
    for (key, value) in patch.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}
fn updated(thread: Value) -> Event {
    Event::Shell(
        json!({"kind": "thread.updated", "sequence": 2, "location": "active", "thread": thread}),
    )
}

impl Driver {
    /// Sidebar rows: p1, b, a, p2.
    fn new() -> Self {
        let mut driver = Self {
            app: App::new(),
            effects: vec![],
        };
        let project = |id: &str| json!({"id": id, "title": format!("projeto {id}"), "workspaceRoot": format!("/w/{id}"), "defaultModelSelection": null, "archivedAt": null});
        driver.on(Event::Connected);
        driver.on(Event::Config(json!({"type": "snapshot", "config": {"providers": [
            {"instanceId": "off", "enabled": false, "status": "disabled", "models": [{"slug": "x", "isDefault": true}]},
            {"instanceId": "codex", "enabled": true, "status": "ready", "models": [{"slug": "a"}, {"slug": "padrao", "isDefault": true}]}
        ]}})));
        driver.on(Event::Shell(json!({"kind": "snapshot", "snapshot": {
            "projects": [project("p1"), project("p2")], "threads": [thread("a", 1, json!({})), thread("b", 2, json!({}))]
        }})));
        driver.screen();
        driver.effects.clear();
        driver
    }
    fn on(&mut self, event: Event) -> &mut Self {
        self.effects.extend(self.app.handle(event));
        self
    }
    fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> &mut Self {
        self.on(Event::Key(KeyEvent::new(code, modifiers)))
    }
    fn ctrl(&mut self, c: char) -> &mut Self {
        self.key(KeyCode::Char(c), KeyModifiers::CONTROL)
    }
    fn typed(&mut self, text: &str) -> &mut Self {
        for c in text.chars() {
            self.key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        self
    }
    fn press(&mut self, code: KeyCode) -> &mut Self {
        self.key(code, KeyModifiers::NONE)
    }
    fn take(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }
    fn at(&self) -> (Focus, Mode) {
        (self.app.focus, self.app.mode)
    }
    fn open_b(&mut self) -> &mut Self {
        self.typed("j").press(KeyCode::Enter);
        self.thread("b", vec![], vec![], "completed");
        self.effects.clear();
        self
    }
    fn thread(
        &mut self,
        id: &str,
        items: Vec<Value>,
        requests: Vec<Value>,
        run: &str,
    ) -> &mut Self {
        let rows: Vec<_> = items
            .iter()
            .map(|item| json!({"visibility": "local", "item": item}))
            .collect();
        self.on(Event::Thread { id: id.into(), update: json!({"kind": "snapshot", "projection": {
            "runs": [{"id": "r1", "status": run, "startedAt": "2026-01-01T00:00:00Z"}], "messages": [],
            "turnItems": items, "visibleTurnItems": rows, "runtimeRequests": requests}}) })
    }
    fn approval(&mut self, id: &str) -> &mut Self {
        let item = json!({"id": format!("i{id}"), "type": "approval_request", "ordinal": 2, "runId": "r1", "status": "waiting", "requestId": id, "requestKind": "command", "prompt": "touch x"});
        let request = json!({"id": id, "kind": "command", "status": "pending", "responseCapability": {"type": "live"}});
        self.thread("b", vec![item], vec![request], "waiting")
    }
    fn buffer(&mut self, width: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, 30)).unwrap();
        terminal
            .draw(|frame| ui::draw(frame, &mut self.app))
            .unwrap();
        self.effects.extend(self.app.take_layout_effects());
        terminal.backend().buffer().clone()
    }
    fn screen(&mut self) -> String {
        self.screen_of(100)
    }
    fn screen_of(&mut self, width: u16) -> String {
        let buffer = self.buffer(width);
        let rows = buffer
            .content
            .chunks(width.into())
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>());
        rows.collect::<Vec<_>>().join("\n")
    }
}

#[test]
fn selects_and_opens_a_chat() {
    let mut d = Driver::new();
    d.typed("jj").press(KeyCode::Enter);
    assert_eq!(
        d.take(),
        [Effect::Open("a".into()), Effect::Visit("a".into())]
    );
    assert_eq!((d.app.open_thread(), d.app.focus), (Some("a"), Focus::Chat));
}

#[test]
fn selection_follows_the_thread_when_rows_move() {
    let mut d = Driver::new();
    d.typed("jj");
    d.on(updated(thread("a", 30, json!({}))));
    d.press(KeyCode::Enter);
    assert_eq!(d.app.open_thread(), Some("a"));
}

#[test]
fn a_project_metadata_refresh_keeps_the_chats_and_the_selection() {
    let mut d = Driver::new();
    d.typed("jj");
    d.on(Event::Shell(json!({
        "kind": "snapshot", "resolvedRepositoryIdentityRoots": ["/w/p1"],
        "snapshot": {"projects": [{"id": "p1", "title": "projeto p1", "workspaceRoot": "/w/p1"}], "threads": []}
    })));
    assert_eq!(d.app.selected.as_deref(), Some("a"));
    let screen = d.screen();
    for wanted in ["conversa a", "conversa b", "projeto p2"] {
        assert!(screen.contains(wanted), "missing {wanted}:\n{screen}");
    }
}

#[test]
fn chats_are_drawn_as_children_of_their_project() {
    let mut d = Driver::new();
    d.on(updated(thread(
        "a",
        1,
        json!({"settledOverride": "settled"}),
    )));
    let screen = d.screen();
    for wanted in [
        "\u{f07c} projeto p1",
        "├ \u{f0e5} conversa b",
        "└ \u{f0e5} conversa a",
        "encerrada",
        "\u{f07c} projeto p2",
    ] {
        assert!(screen.contains(wanted), "missing {wanted}:\n{screen}");
    }
}

#[test]
fn h_and_l_walk_the_tree_without_leaving_the_sidebar() {
    let mut d = Driver::new();
    let selected = |d: &Driver| d.app.selected.clone().unwrap();
    d.typed("jjh");
    assert_eq!(selected(&d), "p1", "h goes to the parent first");
    d.typed("h");
    let screen = d.screen();
    assert!(
        screen.contains("\u{f07b} projeto p1 (2)") && !screen.contains("conversa a"),
        "{screen}"
    );
    d.typed("j");
    assert_eq!(selected(&d), "p2", "hidden chats are skipped");
    d.typed("kl");
    assert_eq!(selected(&d), "p1", "l only expands");
    assert!(d.screen().contains("conversa a"));
    d.typed("l");
    assert_eq!(selected(&d), "b", "then it goes to the first chat");
    d.typed("l");
    assert_eq!(selected(&d), "b");
    assert_eq!((d.at(), d.take()), ((Focus::Sidebar, Mode::Normal), vec![]));
    // Elsewhere the keys keep doing nothing.
    d.open_b().typed("hl");
    assert_eq!(
        (d.app.focus, selected(&d)),
        (Focus::Chat, d.app.open_thread().unwrap().to_string())
    );
}

#[test]
fn a_collapsed_project_still_shows_what_needs_attention() {
    let mut d = Driver::new();
    d.typed("h");
    let request = json!({"id": "q", "kind": "command", "createdAt": "2026-01-01T10:00:00.000Z"});
    d.on(updated(thread(
        "a",
        1,
        json!({"latestRunId": "r", "status": "running", "pendingRuntimeRequest": request}),
    )));
    let screen = d.screen();
    assert!(
        screen.contains("\u{f07b} projeto p1 (2)") && screen.contains("aprovação pendente"),
        "{screen}"
    );
    assert_eq!(d.app.selected.as_deref(), Some("p1"));
}

#[test]
fn a_new_chat_opens_its_collapsed_project() {
    let mut d = Driver::new();
    d.typed("hnoi").press(KeyCode::Enter);
    d.on(Event::Launched {
        project: "p1".into(),
        text: "oi".into(),
        result: Ok("novo".into()),
    });
    d.on(updated(thread("novo", 9, json!({}))));
    assert_eq!(d.app.selected.as_deref(), Some("novo"));
    assert!(d.screen().contains("conversa novo"));
}

#[test]
fn ctrl_hjkl_moves_between_panes() {
    let mut d = Driver::new();
    d.open_b();
    d.ctrl('j');
    assert_eq!(d.at(), (Focus::Composer, Mode::Normal));
    d.ctrl('h');
    assert_eq!(d.app.focus, Focus::Sidebar);
    d.ctrl('l');
    assert_eq!(d.app.focus, Focus::Composer, "returns to the pane it left");
    d.ctrl('k').ctrl('k');
    assert_eq!(d.app.focus, Focus::Chat);
    d.typed("i").ctrl('h');
    assert_eq!(
        d.at(),
        (Focus::Sidebar, Mode::Normal),
        "also leaves insert mode"
    );
}

#[test]
fn composes_in_insert_mode_and_sends_on_enter() {
    let mut d = Driver::new();
    d.open_b();
    d.typed("iqj");
    assert_eq!(
        (d.at(), d.app.composer_text()),
        ((Focus::Composer, Mode::Insert), "qj")
    );
    d.key(KeyCode::Enter, KeyModifiers::ALT)
        .typed("olá")
        .press(KeyCode::Enter);
    assert_eq!(
        d.take(),
        [Effect::Send {
            thread: "b".into(),
            text: "qj\nolá".into(),
            queue: false
        }]
    );
    assert_eq!(d.app.composer_text(), "");
    d.press(KeyCode::Enter);
    assert_eq!(d.take(), [], "empty messages are not sent");
    d.press(KeyCode::Esc);
    assert_eq!(d.app.mode, Mode::Normal);
    d.on(Event::Paste("a\nb".into()));
    assert_eq!(d.app.composer_text(), "a\nb");
    assert_eq!(d.take(), [], "a paste never submits");
}

#[test]
fn a_busy_thread_queues_and_a_failed_send_gives_the_text_back() {
    let mut d = Driver::new();
    d.open_b().thread("b", vec![], vec![], "running");
    d.typed("ioi").press(KeyCode::Enter);
    assert_eq!(
        d.take(),
        [Effect::Send {
            thread: "b".into(),
            text: "oi".into(),
            queue: true
        }]
    );
    d.on(Event::Sent {
        thread: "b".into(),
        text: "oi".into(),
        error: Some("recusado".into()),
    });
    assert_eq!(d.app.composer_text(), "oi");
    assert!(d.app.notice.as_deref().unwrap().contains("recusado"));
    d.on(Event::Disconnected("queda".into()))
        .press(KeyCode::Enter);
    assert_eq!(d.take(), []);
    assert_eq!(d.app.composer_text(), "oi", "offline keeps the draft");
}

#[test]
fn drafts_stay_with_their_thread() {
    let mut d = Driver::new();
    d.open_b()
        .typed("irascunho")
        .ctrl('h')
        .typed("j")
        .press(KeyCode::Enter);
    assert_eq!(
        (d.app.open_thread(), d.app.composer_text()),
        (Some("a"), "")
    );
    d.ctrl('h').typed("k").press(KeyCode::Enter);
    assert_eq!(d.app.composer_text(), "rascunho");
}

#[test]
fn creates_a_thread_in_the_selected_project() {
    let mut d = Driver::new();
    d.typed("Gn");
    assert_eq!(d.at(), (Focus::Composer, Mode::Insert));
    d.typed("oi").press(KeyCode::Enter);
    assert_eq!(
        d.take(),
        [Effect::Launch {
            project: "p2".into(),
            text: "oi".into(),
            model: json!({"instanceId": "codex", "model": "padrao"})
        }]
    );
    d.on(Event::Launched {
        project: "p2".into(),
        text: "oi".into(),
        result: Ok("novo".into()),
    });
    assert_eq!(
        d.take(),
        [Effect::Open("novo".into()), Effect::Visit("novo".into())]
    );
}

#[test]
fn providers_are_followed_live() {
    let mut d = Driver {
        app: App::new(),
        effects: vec![],
    };
    let project = json!({"id": "p", "title": "P", "workspaceRoot": "/w", "defaultModelSelection": null, "archivedAt": null});
    d.on(Event::Connected).on(Event::Shell(
        json!({"kind": "snapshot", "snapshot": {"projects": [project], "threads": []}}),
    ));
    d.typed("noi").press(KeyCode::Enter);
    assert!(
        d.app.notice.as_deref().unwrap().contains("carregando"),
        "{:?}",
        d.app.notice
    );
    d.on(Event::Config(
        json!({"type": "snapshot", "config": {"providers": []}}),
    ))
    .press(KeyCode::Enter);
    assert!(d.app.notice.as_deref().unwrap().contains("nenhum provedor"));
    d.on(Event::Config(
        json!({"type": "providerStatuses", "payload": {"providers": [
        {"instanceId": "c", "enabled": true, "status": "ready", "models": [{"slug": "m"}]}]}}),
    ));
    d.on(Event::Config(
        json!({"type": "settingsUpdated", "payload": {"settings": {}}}),
    ))
    .press(KeyCode::Enter);
    assert!(
        matches!(&d.take()[..], [Effect::Launch { text, .. }] if text == "oi"),
        "the text was kept"
    );
}

#[test]
fn approvals_need_an_explicit_choice_and_a_new_request_resets_it() {
    let mut d = Driver::new();
    d.open_b().approval("q1");
    assert_eq!(
        (d.app.focus, d.take()),
        (Focus::Chat, vec![]),
        "a request never steals focus"
    );
    let screen = d.screen();
    assert!(
        screen.contains("touch x") && screen.contains("Aprovar"),
        "{screen}"
    );
    d.typed("a").press(KeyCode::Enter);
    assert_eq!((d.app.focus, d.take()), (Focus::Request, vec![]));
    d.typed("jj").approval("q2").press(KeyCode::Enter);
    assert_eq!(d.take(), [], "the choice belonged to the previous request");
    d.typed("k").press(KeyCode::Enter);
    assert_eq!(
        d.take(),
        [Effect::Respond {
            thread: "b".into(),
            request: "q2".into(),
            response: json!({"decision": "accept"})
        }]
    );
    d.press(KeyCode::Enter).typed("a").press(KeyCode::Enter);
    assert_eq!(d.take(), [], "answered once");
    d.on(Event::Responded {
        request: "q2".into(),
        error: Some("caiu".into()),
    });
    assert!(
        d.screen().contains("touch x"),
        "a failed answer can be retried"
    );
}

#[test]
fn answers_a_question_with_custom_text() {
    let mut d = Driver::new();
    d.open_b();
    let item = json!({"id": "i", "type": "user_input_request", "ordinal": 2, "runId": "r1", "status": "waiting", "requestId": "q", "questions": [{"id": "cor", "header": "Cor", "question": "Qual cor?", "options": [{"label": "Azul", "description": "fria"}]}]});
    d.thread("b", vec![item], vec![json!({"id": "q", "kind": "user_input", "status": "pending", "responseCapability": {"type": "live"}})], "waiting");
    d.typed("aiRoxo");
    assert_eq!(d.at(), (Focus::Request, Mode::Insert));
    d.press(KeyCode::Enter);
    assert_eq!(
        d.take(),
        [Effect::Respond {
            thread: "b".into(),
            request: "q".into(),
            response: json!({"answers": {"cor": "Roxo"}})
        }]
    );
    assert_eq!(d.app.mode, Mode::Normal);
}

fn with_terminal(d: &mut Driver) {
    d.open_b().ctrl('t');
    d.on(Event::Term { thread: "b".into(), update: json!({"type": "snapshot", "snapshot": {"status": "running", "history": "$ ", "cols": 40, "rows": 8}}) });
}

#[test]
fn ctrl_t_opens_a_shell_in_the_workspace_that_gets_every_key() {
    let mut d = Driver::new();
    d.ctrl('t');
    assert_eq!(d.take(), [], "a T3 terminal belongs to a thread");
    d.open_b();
    d.screen();
    d.take();
    d.ctrl('t');
    let effects = d.take();
    assert!(
        matches!(&effects[..], [Effect::TermOpen { thread, cwd, rows, cols }] if thread == "b" && cwd == "/w/p1" && *rows > 3 && *cols > 20),
        "{effects:?}"
    );
    d.on(Event::Term { thread: "b".into(), update: json!({"type": "snapshot", "snapshot": {"status": "running", "history": "", "cols": 40, "rows": 8}}) });
    d.typed("q")
        .ctrl('h')
        .ctrl('c')
        .ctrl('l')
        .press(KeyCode::Esc)
        .press(KeyCode::Up);
    let sent: Vec<_> = d
        .take()
        .into_iter()
        .map(|effect| match effect {
            Effect::TermWrite {
                data, reply: false, ..
            } => data,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(sent, ["q", "\x08", "\x03", "\x0c", "\x1b", "\x1b[A"]);
}

#[test]
fn leaving_the_terminal_keeps_the_shell_alive() {
    let mut d = Driver::new();
    with_terminal(&mut d);
    d.take();
    // Terminals send Ctrl+] as 0x1d, which crossterm reports as Ctrl+5.
    d.ctrl('5');
    assert_eq!(d.at(), (Focus::Terminal, Mode::Normal));
    d.ctrl('k');
    assert_eq!(d.app.focus, Focus::Composer);
    d.ctrl('j').typed("i").ctrl('t');
    assert!(!d.app.terminal_visible());
    assert_eq!(d.at(), (Focus::Composer, Mode::Normal));
    d.ctrl('t');
    assert!(d.app.terminal_visible());
    assert_eq!(d.take(), [], "the same session is shown again");
    d.on(Event::Term {
        thread: "b".into(),
        update: json!({"type": "output", "data": "\u{1b}[6n"}),
    });
    assert_eq!(
        d.take(),
        [Effect::TermWrite {
            thread: "b".into(),
            data: "\x1b[1;3R".into(),
            reply: true
        }]
    );
}

#[test]
fn an_ended_shell_returns_to_normal_mode_and_can_be_reopened() {
    let mut d = Driver::new();
    with_terminal(&mut d);
    d.on(Event::Term {
        thread: "b".into(),
        update: json!({"type": "exited", "exitCode": 0}),
    });
    assert_eq!(d.at(), (Focus::Terminal, Mode::Normal));
    d.take();
    d.typed("i");
    assert!(matches!(d.take()[..], [Effect::TermOpen { .. }]));
}

#[test]
fn quits_only_from_normal_mode() {
    let mut d = Driver::new();
    d.open_b().typed("iq").ctrl('c');
    assert_eq!((d.take(), d.app.mode), (vec![], Mode::Normal));
    d.ctrl('c');
    assert_eq!(d.take(), [], "Ctrl+C only explains how to quit");
    d.typed("q");
    assert_eq!(d.take(), [Effect::Quit]);
}

#[test]
fn seeing_a_run_finish_marks_it_as_read_once() {
    let mut d = Driver::new();
    d.open_b();
    let done = thread(
        "b",
        2,
        json!({"latestRunId": "r", "status": "completed", "latestRunCompletedAt": "2026-01-01T11:00:00.000Z"}),
    );
    d.on(updated(done.clone())).on(updated(done));
    assert_eq!(d.take(), [Effect::Visit("b".into())]);
}

#[test]
fn draws_statuses_messages_and_no_control_characters() {
    let mut d = Driver::new();
    d.on(updated(thread(
        "a",
        1,
        json!({"latestRunId": "r", "status": "running", "title": "x\u{1b}]0;mal\u{7}y"}),
    )));
    let request = json!({"id": "q", "kind": "command", "createdAt": "2026-01-01T10:00:00.000Z"});
    d.on(updated(thread(
        "b",
        2,
        json!({"latestRunId": "r", "status": "running", "pendingRuntimeRequest": request}),
    )));
    d.typed("j").press(KeyCode::Enter);
    let long = format!("início\u{1b}[2J {} final", "palavra ".repeat(200));
    d.thread("b", vec![json!({"id": "m", "type": "assistant_message", "ordinal": 1, "runId": "r1", "status": "completed", "text": long})], vec![], "running");
    let screen = d.screen();
    for wanted in ["trabalhando", "aprovação pendente", "xy", "final", "NORMAL"] {
        assert!(screen.contains(wanted), "missing {wanted}:\n{screen}");
    }
    assert!(!screen.contains("início"), "follows the end of the chat");
    d.typed("g");
    assert!(d.screen().contains("início"));
    d.typed("G");
    assert!(d.screen().contains("final"));
    assert!(!screen.chars().any(|c| c.is_control() && c != '\n'));
}

fn item(id: &str, ordinal: u32, kind: &str, patch: Value) -> Value {
    let mut base =
        json!({"id": id, "type": kind, "ordinal": ordinal, "runId": "r1", "status": "completed"});
    for (key, value) in patch.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}
/// The cell where a text starts.
fn cell(buffer: &Buffer, text: &str) -> Cell {
    for row in buffer.content.chunks(buffer.area.width.into()) {
        for at in 0..row.len() {
            let rest: String = row[at..].iter().map(|cell| cell.symbol()).collect();
            if rest.starts_with(text) {
                return row[at].clone();
            }
        }
    }
    panic!("{text:?} is not on the screen");
}

#[test]
fn a_chat_reads_as_roles_with_formatted_text() {
    let mut d = Driver::new();
    d.open_b();
    let items = vec![
        item("u", 1, "user_message", json!({"text": "faça\n**isto**"})),
        item("a", 2, "assistant_message", json!({"text": "Vou *ver*."})),
        item(
            "c",
            3,
            "command_execution",
            json!({"input": "ls **", "exitCode": 0}),
        ),
        item(
            "d",
            4,
            "command_execution",
            json!({"input": "pwd", "exitCode": 0}),
        ),
        item(
            "t",
            5,
            "todo_list",
            json!({"steps": [{"status": "completed", "text": "um"}, {"status": "running", "text": "dois"}, {"text": "três"}]}),
        ),
        item(
            "b",
            6,
            "assistant_message",
            json!({"text": "| Coluna A | Coluna B |\n|-|-|\n| valor | [guia](https://example.com/longo) |\n\nFim **quase", "streaming": true}),
        ),
    ];
    d.thread("b", items, vec![], "running");
    let screen = d.screen();
    let column = |line: &str| {
        let line = line.split("││").nth(1).unwrap_or_default();
        line.trim_end_matches('│').trim().to_string()
    };
    let chat: Vec<_> = screen.lines().skip(1).map(column).collect();
    let expected = [
        "▌ \u{f007} você",
        "▌ faça",
        "▌ isto",
        "",
        "\u{eb08} agente",
        "Vou ver.",
        "",
        "┊ $ ls **",
        "┊ $ pwd",
        "",
        "▌ \u{f0ae} plano",
        "▌ ✓ um",
        "▌ ● dois",
        "▌ ○ três",
        "",
        "\u{eb08} agente",
        "Coluna A │ Coluna B",
        "─────────┼─────────",
        "valor    │ guia",
        "",
        "Fim quase▍",
    ];
    assert_eq!(chat[..expected.len()], expected, "{screen}");
    let buffer = d.buffer(100);
    let theme = d.app.theme;
    assert_eq!(cell(&buffer, "faça").bg, theme.bg_raised);
    assert_eq!(cell(&buffer, "Vou").bg, theme.bg);
    let narrow = d.screen_of(34);
    assert!(
        narrow.contains("Coluna B: guia") && !narrow.contains("─┼─"),
        "{narrow}"
    );
}

#[test]
fn a_hidden_status_leaves_its_room_to_the_chat_title() {
    let mut d = Driver::new();
    d.open_b();
    let request = json!({"id": "q", "kind": "command", "createdAt": "2026-01-01T10:00:00.000Z"});
    d.on(updated(thread(
        "b",
        2,
        json!({"title": "um título comprido", "latestRunId": "r", "status": "running", "pendingRuntimeRequest": request}),
    )));
    let title = |screen: String| {
        let top = screen.lines().next().unwrap();
        top.rsplit_once('╭').unwrap().1.to_string()
    };
    let narrow = title(d.screen_of(48));
    assert!(narrow.starts_with(" um título comprido ─"), "{narrow}");
    assert!(!narrow.contains("aprovação"), "{narrow}");
    // With room for both, the title still makes way for the status.
    let wide = title(d.screen_of(70));
    assert!(wide.starts_with(" um título com… ─"), "{wide}");
    assert!(wide.contains(" aprovação pendente "), "{wide}");
}

#[test]
fn approvals_are_never_formatted() {
    let mut d = Driver::new();
    d.open_b();
    let prompt = "rm `x` [a](b) **c** &#27;";
    let item = item(
        "i",
        2,
        "approval_request",
        json!({"status": "waiting", "requestId": "q", "requestKind": "command", "prompt": prompt}),
    );
    let request = json!({"id": "q", "kind": "command", "status": "pending", "responseCapability": {"type": "live"}});
    d.thread("b", vec![item], vec![request], "waiting");
    let screen = d.screen();
    assert_eq!(screen.matches(prompt).count(), 2, "{screen}");
}

#[test]
fn focus_mode_and_selection_are_visible() {
    let mut d = Driver::new();
    let theme = d.app.theme;
    let buffer = d.buffer(100);
    assert_eq!(buffer[(0, 0)].fg, theme.blue);
    assert_eq!(cell(&buffer, "▌\u{f07c} projeto p1").bg, theme.bg_selected);
    d.open_b();
    let buffer = d.buffer(100);
    assert_eq!(buffer[(0, 0)].fg, theme.line);
    assert_eq!(cell(&buffer, "╭ conversa b").fg, theme.blue);
    assert_eq!(cell(&buffer, "▌├ \u{f0e5} conversa b").bg, theme.bg_raised);
    d.typed("i");
    let buffer = d.buffer(100);
    assert_eq!(cell(&buffer, "╭ \u{f040} mensagem").fg, theme.green);
    assert_eq!(cell(&buffer, "INSERÇÃO  \u{f040} mensagem").bg, theme.green);
    d.on(Event::Disconnected("queda".into()));
    let screen = d.screen();
    assert!(
        screen.contains(" \u{f127} reconectando… ") && screen.contains("sem conexão: queda"),
        "{screen}"
    );
}

#[test]
fn scrolling_back_says_how_much_is_below() {
    let mut d = Driver::new();
    d.open_b();
    let text = vec!["linha"; 60].join("\n\n");
    let items = vec![item("a", 1, "assistant_message", json!({"text": text}))];
    d.thread("b", items, vec![], "completed");
    assert!(!d.screen().contains('↓'));
    d.typed("kkk");
    assert!(d.screen().contains("↓ 3 linha(s) · G"));
    d.typed("G");
    assert!(!d.screen().contains('↓'));
}

#[test]
fn the_shell_keeps_the_users_own_colors() {
    let mut d = Driver::new();
    with_terminal(&mut d);
    d.on(Event::Term {
        thread: "b".into(),
        update: json!({"type": "output", "data": "normal \u{1b}[31;44mcores\u{1b}[38;2;1;2;3mrgb"}),
    });
    let buffer = d.buffer(100);
    let colors = |text| {
        let cell = cell(&buffer, text);
        (cell.fg, cell.bg)
    };
    assert_eq!(colors("normal"), (Color::Reset, Color::Reset));
    assert_eq!(colors("cores"), (Color::Indexed(1), Color::Indexed(4)));
    assert_eq!(colors("rgb"), (Color::Rgb(1, 2, 3), Color::Indexed(4)));
}

fn is_private(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}')
}

/// A pinned chat with a request and a plan and a lost connection, with the terminal and without.
fn busy(icons: Icons) -> String {
    let mut d = Driver::new();
    d.app.icons = icons;
    d.on(updated(thread(
        "a",
        1,
        json!({"pinnedAt": "2026-01-01T10:00:00.000Z", "title": "fixada"}),
    )));
    d.typed("j").press(KeyCode::Enter);
    assert_eq!(d.app.open_thread(), Some("a"), "pinned chats come first");
    let request = json!({"id": "q", "kind": "command", "status": "pending", "responseCapability": {"type": "live"}});
    let steps = json!({"steps": [{"status": "completed", "text": "um"}]});
    let items = vec![
        item("u", 1, "user_message", json!({"text": "faça"})),
        item("m", 2, "assistant_message", json!({"text": "Feito."})),
        item("t", 3, "todo_list", steps),
        item(
            "i",
            4,
            "approval_request",
            json!({"status": "waiting", "requestId": "q", "requestKind": "command", "prompt": "touch x"}),
        ),
    ];
    d.thread("a", items, vec![request], "waiting");
    d.ctrl('t').ctrl('5').ctrl('h');
    d.on(Event::Disconnected("queda".into()));
    let with_terminal = d.screen();
    d.ctrl('t');
    with_terminal + "\n" + &d.screen()
}

#[test]
fn without_a_nerd_font_only_common_symbols_are_drawn() {
    let (nerd, plain) = (busy(Icons::Nerd), busy(Icons::Unicode));
    assert!(!plain.chars().any(is_private), "{plain}");
    for wanted in [
        "▾ projeto p1",
        "· ^fixada",
        "▌ você",
        "◆ agente",
        "! aprovação pendente",
        "╭ conversas ─",
        "╭ mensagem ",
        "╭ terminal ",
        " reconectando… ",
    ] {
        assert!(plain.contains(wanted), "missing {wanted}:\n{plain}");
    }
    for wanted in [
        "\u{f0e5} \u{f08d} fixada",
        "\u{eb08} agente",
        "\u{f071} aprovação pendente",
        "╭ \u{f086} conversas ─",
        "╭ \u{f040} mensagem ",
        "╭ \u{f120} terminal ",
        " \u{f127} reconectando… ",
    ] {
        assert!(nerd.contains(wanted), "missing {wanted}:\n{nerd}");
    }
    // Words never depend on the font: both sets say the same things, in the same rows. Only
    // the footer may leave out a key that no longer fits.
    let words = |screen: &str| -> Vec<String> {
        let letters = |line: &str| line.chars().filter(|c| c.is_alphanumeric()).collect();
        let panes = screen
            .lines()
            .filter(|line| line.starts_with(['╭', '│', '╰']));
        panes.map(letters).collect()
    };
    assert_eq!(words(&nerd), words(&plain), "{nerd}\n{plain}");
}

#[test]
fn icons_do_not_move_the_borders_or_the_titles_in_the_tree() {
    let column = |screen: &str, text: &str| {
        let found = screen.lines().find_map(|line| line.split_once(text));
        found.expect("on the screen").0.chars().count()
    };
    let [nerd, plain] = [Icons::Nerd, Icons::Unicode].map(|icons| {
        let mut d = Driver::new();
        d.app.icons = icons;
        d.screen()
    });
    for text in ["projeto p1", "conversa b", "conversa a", "projeto p2"] {
        assert_eq!(column(&nerd, text), column(&plain, text), "{nerd}");
    }
    for screen in [&nerd, &plain] {
        for line in screen.lines().take(29) {
            assert_eq!(line.chars().count(), 100, "{screen}");
            assert!(line.ends_with(['│', '╮', '╯']), "{screen}");
        }
    }
}

#[test]
fn the_footer_still_tells_how_to_write_in_80_columns() {
    let mut d = Driver::new();
    for _ in 0..2 {
        let screen = d.screen_of(80);
        let footer = screen.lines().last().unwrap();
        assert!(footer.contains("i escreve"), "{footer}");
        d.open_b();
    }
}

#[test]
fn the_icon_set_does_not_touch_what_the_shell_draws() {
    for icons in [Icons::Nerd, Icons::Unicode] {
        let mut d = Driver::new();
        d.app.icons = icons;
        with_terminal(&mut d);
        d.on(Event::Term {
            thread: "b".into(),
            update: json!({"type": "output", "data": "\u{e0b0} \u{f0a9e} main ▸ x"}),
        });
        let screen = d.screen();
        assert!(screen.contains("$ \u{e0b0} \u{f0a9e} main ▸ x"), "{screen}");
    }
}

#[test]
fn survives_tiny_windows() {
    let mut d = Driver::new();
    with_terminal(&mut d);
    d.approval("q");
    for (width, height) in [(1, 1), (5, 3), (20, 6), (300, 5)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| ui::draw(frame, &mut d.app)).unwrap();
    }
}
