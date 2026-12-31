use serde_json::{Value, json};
use tucci::shell::{Row, ShellStore};
use tucci::status::{Connection, Status};

fn thread(id: &str, patch: Value) -> Value {
    let mut base = json!({
        "id": id, "projectId": "p1", "title": format!("chat {id}"), "interactionMode": "default",
        "runtimeMode": "approval-required", "worktreePath": null,
        "modelSelection": {"instanceId": "codex", "model": "m"},
        "lineage": {"parentThreadId": null, "relationshipToParent": null, "rootThreadId": id},
        "latestRunId": null, "status": "idle", "pendingRuntimeRequest": null,
        "hasActionableProposedPlan": false, "createdAt": "2026-01-01T09:00:00.000Z",
        "updatedAt": "2026-01-01T10:00:00.000Z",
        "latestUserMessageAt": "2026-01-01T10:00:00.000Z",
        "archivedAt": null, "settledOverride": null, "pinnedAt": null
    });
    for (key, value) in patch.as_object().unwrap() {
        base[key] = value.clone();
    }
    base
}
fn project(id: &str) -> Value {
    json!({"id": id, "title": format!("proj {id}"), "workspaceRoot": format!("/w/{id}"), "defaultModelSelection": null, "archivedAt": null})
}
fn store(projects: Vec<Value>, threads: Vec<Value>) -> ShellStore {
    let mut store = ShellStore::default();
    store.apply(&json!({"kind": "snapshot", "snapshot": {"snapshotSequence": 1, "projects": projects, "threads": threads, "archivedThreads": []}}));
    store
}
fn ids(store: &ShellStore) -> Vec<String> {
    store
        .rows(Connection::Connected)
        .into_iter()
        .map(|row| match row {
            Row::Project { id, .. } | Row::Thread { id, .. } => id,
        })
        .collect()
}
fn status(store: &ShellStore, wanted: &str) -> Status {
    store
        .rows(Connection::Connected)
        .into_iter()
        .find_map(|row| match row {
            Row::Thread { id, status, .. } if id == wanted => Some(status),
            _ => None,
        })
        .unwrap()
}

#[test]
fn groups_by_project_pins_first_then_latest_user_message() {
    let store = store(
        vec![project("p1"), project("p2")],
        vec![
            thread(
                "old",
                json!({"latestUserMessageAt": "2026-01-01T01:00:00.000Z"}),
            ),
            thread(
                "new",
                json!({"latestUserMessageAt": "2026-01-01T12:00:00.000Z"}),
            ),
            thread(
                "pin",
                json!({"latestUserMessageAt": "2025-01-01T12:00:00.000Z", "pinnedAt": "2026-01-01T00:00:00.000Z"}),
            ),
        ],
    );
    // An empty project keeps its row, so a first chat can be started in it.
    assert_eq!(ids(&store), ["p1", "pin", "new", "old", "p2"]);
}

#[test]
fn hides_archived_settled_and_subagent_threads() {
    let store = store(
        vec![project("p1")],
        vec![
            thread("a", json!({})),
            thread("arch", json!({"archivedAt": "2026-01-01T00:00:00.000Z"})),
            thread("done", json!({"settledOverride": "settled"})),
            thread(
                "kid",
                json!({"lineage": {"parentThreadId": "a", "relationshipToParent": "subagent"}}),
            ),
        ],
    );
    assert_eq!(ids(&store), ["p1", "a"]);
}

#[test]
fn live_updates_replace_and_remove_rows() {
    let mut store = store(vec![project("p1")], vec![thread("a", json!({}))]);
    store.apply(&json!({"kind": "thread.updated", "sequence": 2, "location": "active", "thread": thread("a", json!({"latestRunId": "r", "status": "running"}))}));
    assert_eq!(status(&store, "a"), Status::Working);
    store.apply(&json!({"kind": "thread.updated", "sequence": 3, "location": "active", "thread": thread("b", json!({}))}));
    store.apply(&json!({"kind": "thread.updated", "sequence": 4, "location": "archive", "thread": thread("a", json!({}))}));
    assert_eq!(ids(&store), ["p1", "b"]);
    store.apply(
        &json!({"kind": "thread.removed", "sequence": 5, "location": "active", "threadId": "b"}),
    );
    store.apply(&json!({"kind": "future-kind"}));
    assert_eq!(ids(&store), ["p1"]);
}

#[test]
fn a_subagent_approval_rolls_up_to_its_parent() {
    let kid = |kind: &str| {
        thread(
            "kid",
            json!({
                "lineage": {"parentThreadId": "a", "relationshipToParent": "subagent"},
                "latestRunId": "r", "status": "running",
                "pendingRuntimeRequest": {"id": "q", "kind": kind, "createdAt": "2026-01-01T10:00:00.000Z"}
            }),
        )
    };
    let running = json!({"latestRunId": "r", "status": "running"});
    let approval = store(
        vec![project("p1")],
        vec![thread("a", running.clone()), kid("command")],
    );
    assert_eq!(status(&approval, "a"), Status::PendingApproval);
    // A live coordinator can answer its child's question by itself.
    let question = store(
        vec![project("p1")],
        vec![thread("a", running), kid("user_input")],
    );
    assert_eq!(status(&question, "a"), Status::Working);
}

#[test]
fn titles_are_sanitized() {
    let store = store(
        vec![project("p1")],
        vec![thread("a", json!({"title": "x\u{1b}]0;evil\u{7}y\nz"}))],
    );
    assert!(
        matches!(&store.rows(Connection::Connected)[1], Row::Thread { title, .. } if title == "xy z")
    );
}
