use serde_json::{Value, json};
use tucci::request::{Draft, Kind};
use tucci::thread::{EntryKind, ThreadView};

fn row(item: Value) -> Value {
    json!({"position": 0, "visibility": "local", "sourceThreadId": "t", "sourceItemId": item["id"], "item": item})
}
fn message(id: &str, ordinal: u64, kind: &str, text: &str) -> Value {
    json!({"id": id, "type": kind, "ordinal": ordinal, "runId": "r1", "messageId": format!("m-{id}"), "status": "completed", "text": text, "streaming": false, "inputIntent": "turn_start"})
}
fn event(kind: &str, payload: Value) -> Value {
    json!({"kind": "event", "sequence": 9, "event": {"type": kind, "payload": payload}})
}
fn view(items: Vec<Value>, requests: Vec<Value>) -> ThreadView {
    let mut view = ThreadView::new("t");
    view.apply(&json!({"kind": "snapshot", "snapshotSequence": 1, "hasMoreHistory": true, "projection": {
        "thread": {"id": "t"}, "runs": [{"id": "r1", "status": "running", "startedAt": "2026-01-01T00:00:00Z"}],
        "messages": [], "turnItems": items.clone(), "runtimeRequests": requests,
        "visibleTurnItems": items.into_iter().map(row).collect::<Vec<_>>()
    }}));
    view
}
fn texts(view: &ThreadView) -> Vec<(EntryKind, String)> {
    view.entries()
        .into_iter()
        .map(|e| (e.kind, e.text))
        .collect()
}
fn request(id: &str, kind: &str, capability: Value) -> Value {
    json!({"id": id, "nodeId": "n", "kind": kind, "status": "pending", "responseCapability": capability, "createdAt": "2026-01-01T00:00:00Z"})
}
fn live() -> Value {
    json!({"type": "live", "providerSessionId": "s"})
}

#[test]
fn snapshot_then_streaming_updates_in_ordinal_order() {
    let mut view = view(vec![message("u", 1, "user_message", "oi")], vec![]);
    assert!(view.has_more && view.is_busy());
    view.apply(&event(
        "turn-item.updated",
        message("late", 5, "assistant_message", "fim"),
    ));
    let mut partial = message("a", 3, "assistant_message", "ol");
    partial["streaming"] = json!(true);
    view.apply(&event("turn-item.updated", partial));
    assert!(view.entries()[1].streaming);
    view.apply(&event(
        "turn-item.updated",
        message("a", 3, "assistant_message", "olá\u{1b}[2J"),
    ));
    assert_eq!(
        texts(&view),
        [
            (EntryKind::User, "oi".into()),
            (EntryKind::Assistant, "olá".into()),
            (EntryKind::Assistant, "fim".into())
        ]
    );
    view.apply(&event(
        "run.updated",
        json!({"id": "r1", "status": "completed", "startedAt": "2026-01-01T00:00:00Z"}),
    ));
    assert!(!view.is_busy());
}

#[test]
fn omitted_bodies_come_from_the_message_record() {
    let mut item = message("a", 1, "assistant_message", "");
    item["textOmitted"] = json!(true);
    let mut view = view(vec![item], vec![]);
    view.apply(&event(
        "message.updated",
        json!({"id": "m-a", "role": "assistant", "text": "corpo", "runId": "r1"}),
    ));
    assert_eq!(texts(&view), [(EntryKind::Assistant, "corpo".into())]);
}

#[test]
fn queued_messages_are_marked_until_their_run_starts_and_rollbacks_disappear() {
    let mut view = view(vec![message("u", 1, "user_message", "oi")], vec![]);
    let mut queued = message("q", 9, "user_message", "depois");
    queued["runId"] = json!("r2");
    queued["inputIntent"] = json!("queued_turn");
    view.apply(&event(
        "run.created",
        json!({"id": "r2", "status": "queued", "startedAt": null}),
    ));
    view.apply(&event("turn-item.updated", queued));
    assert_eq!(texts(&view)[1], (EntryKind::Queued, "depois".into()));
    view.apply(&event(
        "run.updated",
        json!({"id": "r2", "status": "running", "startedAt": "2026-01-01T00:00:00Z"}),
    ));
    assert_eq!(texts(&view)[1], (EntryKind::User, "depois".into()));
    view.apply(&event(
        "run.updated",
        json!({"id": "r2", "status": "rolled_back", "startedAt": "2026-01-01T00:00:00Z"}),
    ));
    assert_eq!(view.entries().len(), 1);
}

/// What t3 0.1.19 sends: the item of a queued message only exists once its run starts.
#[test]
fn a_queued_message_is_shown_before_it_has_an_item() {
    let mut view = view(vec![message("u", 1, "user_message", "oi")], vec![]);
    for (run, ordinal, id, text) in [
        ("r3", 3, "m-z", "terceira"),
        ("r2", 2, "m-q", "segunda\u{1b}[2J"),
    ] {
        view.apply(&event(
            "run.created",
            json!({"id": run, "ordinal": ordinal, "status": "queued", "startedAt": null}),
        ));
        view.apply(&event(
            "message.updated",
            json!({"id": id, "role": "user", "text": text, "runId": run, "attachments": []}),
        ));
    }
    let queued = |text: &str| (EntryKind::Queued, text.to_string());
    assert_eq!(texts(&view)[1..], [queued("segunda"), queued("terceira")]);
    let mut item = message("q", 9, "user_message", "segunda");
    item["runId"] = json!("r2");
    item["inputIntent"] = json!("queued_turn");
    view.apply(&event("turn-item.updated", item));
    assert_eq!(
        texts(&view)[1..],
        [queued("segunda"), queued("terceira")],
        "never twice"
    );
    view.apply(&event(
        "run.updated",
        json!({"id": "r2", "ordinal": 2, "status": "running", "startedAt": "2026-01-01T00:00:00Z"}),
    ));
    view.apply(&event(
        "run.updated",
        json!({"id": "r3", "ordinal": 3, "status": "cancelled", "startedAt": null}),
    ));
    assert_eq!(texts(&view)[1..], [(EntryKind::User, "segunda".into())]);
}

#[test]
fn unknown_items_and_events_are_skipped() {
    let mut view = view(
        vec![json!({"id": "x", "type": "hologram", "ordinal": 1, "runId": "r1"})],
        vec![],
    );
    view.apply(&event("galaxy.created", json!({})));
    view.apply(&json!({"kind": "synchronized"}));
    assert_eq!(view.entries(), []);
}

fn approval(patch: Value) -> ThreadView {
    let mut item = json!({"id": "i", "type": "approval_request", "ordinal": 2, "runId": "r1", "status": "waiting",
        "requestId": "q1", "requestKind": "command", "prompt": "rm\u{202e} -rf x", "reason": "limpar"});
    for (key, value) in patch.as_object().unwrap() {
        item[key] = value.clone();
    }
    view(vec![item], vec![request("q1", "command", live())])
}

#[test]
fn approvals_show_exactly_what_runs_and_nothing_is_preselected() {
    let pending = approval(json!({})).pending();
    let Kind::Approval { detail, options } = &pending[0].kind else {
        panic!("{pending:?}")
    };
    assert!(
        detail.contains("rm<U+202E> -rf x") && detail.contains("limpar"),
        "{detail}"
    );
    assert_eq!(
        options
            .iter()
            .map(|o| o.decision.as_str())
            .collect::<Vec<_>>(),
        ["cancel", "decline", "acceptForSession", "accept"]
    );
    let mut draft = Draft::new(&pending[0]);
    assert_eq!(draft.cursor, None);
    assert!(
        draft.confirm().is_err(),
        "Enter must not answer before a choice is made"
    );
    draft.move_by(-1);
    assert_eq!(
        draft.confirm().unwrap(),
        Some(json!({"decision": "accept"}))
    );
    let mut draft = Draft::new(&pending[0]);
    draft.move_by(1);
    draft.move_by(1);
    assert_eq!(
        draft.confirm().unwrap(),
        Some(json!({"decision": "decline"}))
    );
}

#[test]
fn provider_options_replace_the_default_decisions() {
    let pending = approval(json!({"options": [{"decision": "acceptAlways", "label": "Sempre", "warning": "vale para o projeto"}]})).pending();
    let Kind::Approval { options, .. } = &pending[0].kind else {
        panic!()
    };
    assert_eq!(
        (
            options.len(),
            options[0].decision.as_str(),
            options[0].warning.as_deref()
        ),
        (1, "acceptAlways", Some("vale para o projeto"))
    );
}

#[test]
fn requests_leave_when_resolved_and_say_why_they_cannot_be_answered() {
    let mut view = approval(json!({}));
    let mut done = request("q1", "command", live());
    done["status"] = json!("resolved");
    view.apply(&event("runtime-request.updated", done));
    assert_eq!(view.pending(), []);
    view.apply(&event(
        "runtime-request.updated",
        request(
            "q2",
            "command",
            json!({"type": "not_resumable", "reason": "sessão encerrada"}),
        ),
    ));
    assert_eq!(
        view.pending()[0].blocked.as_deref(),
        Some("sessão encerrada")
    );
    view.apply(&event(
        "runtime-request.updated",
        request("q2", "dynamic_tool_call", live()),
    ));
    assert!(
        matches!(view.pending()[0].kind, Kind::Unsupported(_))
            && view.pending()[0].blocked.is_some()
    );
}

fn questions(list: Value) -> Draft {
    let item = json!({"id": "i", "type": "user_input_request", "ordinal": 2, "runId": "r1", "status": "waiting", "requestId": "q1", "questions": list});
    Draft::new(&view(vec![item], vec![request("q1", "user_input", live())]).pending()[0])
}

#[test]
fn answers_every_question_before_sending() {
    let mut draft = questions(json!([
        {"id": "cor", "header": "Cor", "question": "Qual?", "options": [{"label": "Azul", "description": "d"}, {"label": "Verde", "description": "d", "value": "green"}]},
        {"id": "nome", "header": "Nome", "question": "Como?", "options": []}
    ]));
    assert!(draft.confirm().is_err());
    draft.move_by(1);
    draft.move_by(1);
    assert_eq!(draft.confirm().unwrap(), None, "one question left");
    assert!(draft.confirm().is_err());
    draft.set_custom("  Tucci ".into());
    assert_eq!(
        draft.confirm().unwrap(),
        Some(json!({"answers": {"cor": "green", "nome": "Tucci"}}))
    );
}

#[test]
fn multi_select_respects_limits_and_custom_can_be_disallowed() {
    let ask = |extra: Value| {
        let mut q = json!({"id": "m", "header": "M", "question": "?", "multiSelect": true, "minSelections": 2, "allowCustomAnswer": false,
            "options": [{"label": "A", "description": "a"}, {"label": "B", "description": "b"}, {"label": "C", "description": "c"}]});
        for (key, value) in extra.as_object().unwrap() {
            q[key] = value.clone();
        }
        questions(json!([q]))
    };
    let mut draft = ask(json!({}));
    draft.move_by(1);
    draft.toggle();
    assert!(draft.confirm().is_err(), "needs two");
    draft.move_by(2);
    draft.toggle();
    assert_eq!(
        draft.confirm().unwrap(),
        Some(json!({"answers": {"m": ["A", "C"]}}))
    );
    let mut draft = ask(json!({"required": true}));
    draft.set_custom("texto".into());
    assert!(draft.confirm().is_err());
}
