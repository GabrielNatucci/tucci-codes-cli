//! Mirrors `resolveThreadStatusPill` in upstream `Sidebar.logic.ts`.
use serde_json::{Value, json};
use tucci::shell::ThreadShell;
use tucci::status::{Connection, Status, SubagentRequest, resolve};

fn shell(patch: Value) -> ThreadShell {
    let mut base = json!({
        "id": "t", "projectId": "p", "title": "T", "interactionMode": "default",
        "runtimeMode": "approval-required", "worktreePath": null,
        "modelSelection": {"instanceId": "codex", "model": "m"},
        "lineage": {"parentThreadId": null, "relationshipToParent": null, "rootThreadId": "t"},
        "latestRunId": "r1", "activeRunId": null, "activityRunStatus": null,
        "status": "completed", "latestRunCompletedAt": "2026-01-01T10:00:00.000Z",
        "lastVisitedAt": "2026-01-01T11:00:00.000Z",
        "pendingRuntimeRequest": null, "hasActionableProposedPlan": false,
        "pendingBackgroundTasks": [], "createdAt": "2026-01-01T09:00:00.000Z",
        "updatedAt": "2026-01-01T10:00:00.000Z", "latestUserMessageAt": null,
        "archivedAt": null, "settledOverride": null, "pinnedAt": null
    });
    for (key, value) in patch.as_object().unwrap() {
        base[key] = value.clone();
    }
    ThreadShell::from_json(&base).expect("valid shell")
}
fn online(patch: Value) -> Status {
    resolve(&shell(patch), None, Connection::Connected)
}
fn request(kind: &str) -> Value {
    json!({"id": "q", "kind": kind, "createdAt": "2026-01-01T10:00:00.000Z"})
}

#[test]
fn approval_beats_everything_even_a_running_offline_thread() {
    let thread = shell(json!({
        "pendingRuntimeRequest": request("command"), "status": "running",
        "activityRunStatus": "running", "pendingGuestMessageCount": 2,
        "pendingBackgroundTasks": [{"kind": "command", "needsUserAction": true}]
    }));
    assert_eq!(
        resolve(&thread, None, Connection::Offline),
        Status::PendingApproval
    );
    let running = shell(json!({"status": "running"}));
    assert_eq!(
        resolve(
            &running,
            Some(SubagentRequest::Approval),
            Connection::Connected
        ),
        Status::PendingApproval
    );
}

#[test]
fn questions_come_before_guests_connection_and_work() {
    let patch = json!({"pendingRuntimeRequest": request("user_input"), "status": "running",
        "pendingGuestMessageCount": 1});
    assert_eq!(
        resolve(&shell(patch), None, Connection::Offline),
        Status::AwaitingInput
    );
    assert_eq!(
        online(json!({"pendingBackgroundTasks": [{"kind": "command", "needsUserAction": true}]})),
        Status::NeedsYou
    );
    assert_eq!(
        online(json!({"pendingGuestMessageCount": 1, "status": "running"})),
        Status::GuestRequest
    );
    assert_eq!(
        online(json!({"pendingRuntimeRequest": request("auth_refresh"), "status": "running"})),
        Status::Working
    );
}

#[test]
fn connection_only_covers_threads_that_are_at_work() {
    let running = shell(json!({"status": "running"}));
    assert_eq!(
        resolve(&running, None, Connection::Reconnecting),
        Status::Reconnecting
    );
    assert_eq!(
        resolve(&running, None, Connection::Offline),
        Status::Offline
    );
    assert_eq!(
        resolve(&shell(json!({})), None, Connection::Offline),
        Status::Idle
    );
}

#[test]
fn running_states_map_like_upstream() {
    for status in ["queued", "starting", "running", "waiting"] {
        assert_eq!(
            online(json!({"status": status})),
            Status::Working,
            "{status}"
        );
    }
    assert_eq!(online(json!({"status": "preparing"})), Status::SettingUp);
    assert_eq!(
        online(json!({"status": "running", "blockedOnThreadWait": true})),
        Status::Waiting
    );
    assert_eq!(
        online(json!({"status": "completed", "activityRunStatus": "running"})),
        Status::Working
    );
    assert_eq!(
        online(json!({"latestRunId": null, "status": "idle"})),
        Status::Idle
    );
    assert_eq!(
        online(json!({"latestRunId": "r1", "status": "idle"})),
        Status::Waiting
    );
}

#[test]
fn background_work_parks_a_finished_thread_at_waiting() {
    let task = |kind: &str, awaited: bool| json!({"pendingBackgroundTasks": [{"kind": kind, "awaited": awaited}]});
    assert_eq!(online(task("subagent", false)), Status::Waiting);
    assert_eq!(online(task("command", false)), Status::Idle);
    assert_eq!(online(task("command", true)), Status::Waiting);
}

#[test]
fn failures_stay_until_seen_and_usage_limits_are_not_failures() {
    let unseen = json!({"status": "failed", "lastVisitedAt": "2026-01-01T09:30:00.000Z"});
    assert_eq!(online(unseen), Status::Failed);
    assert_eq!(online(json!({"status": "failed"})), Status::Idle);
    assert_eq!(
        online(json!({"status": "failed", "lastErrorClass": "usage_limit"})),
        Status::Limited
    );
}

#[test]
fn unseen_results_rank_denial_plan_completed_then_idle() {
    let unseen = "2026-01-01T09:30:00.000Z";
    assert_eq!(
        online(
            json!({"latestRunPermissionDenied": true, "lastVisitedAt": unseen, "interactionMode": "plan", "hasActionableProposedPlan": true})
        ),
        Status::NeedsYou
    );
    assert_eq!(
        online(
            json!({"interactionMode": "plan", "hasActionableProposedPlan": true, "lastVisitedAt": unseen})
        ),
        Status::PlanReady
    );
    assert_eq!(online(json!({"lastVisitedAt": unseen})), Status::Completed);
    assert_eq!(online(json!({"lastVisitedAt": null})), Status::Idle);
    assert_eq!(
        online(json!({"lastVisitedAt": unseen, "status": "interrupted"})),
        Status::Idle
    );
    assert_eq!(
        online(json!({"lastVisitedAt": unseen, "latestRunQuiet": true})),
        Status::Idle
    );
}
