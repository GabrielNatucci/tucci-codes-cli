//! The project and thread list, fed by `orchestration.subscribeShell`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::sanitize::clean_line;
use crate::status::{Connection, Status, SubagentRequest, is_active, resolve};

type Time = Option<DateTime<Utc>>;

pub fn text(value: &Value, key: &str) -> Option<String> {
    value[key].as_str().map(str::to_string)
}

fn time(value: &Value, key: &str) -> Time {
    let parsed = DateTime::parse_from_rfc3339(value[key].as_str()?).ok()?;
    Some(parsed.with_timezone(&Utc))
}

#[derive(Clone, Debug, Default)]
struct BackgroundTask {
    kind: String,
    awaited: bool,
    needs_user: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ThreadShell {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub runtime_mode: String,
    pub worktree_path: Option<String>,
    pub model_selection: Value,
    pub latest_run_completed_at: Time,
    pub(crate) request_kind: Option<String>,
    pub(crate) pending_guest_messages: u64,
    pub(crate) blocked_on_thread_wait: bool,
    pub(crate) last_error_class: Option<String>,
    interaction_mode: String,
    status: String,
    has_run: bool,
    latest_run_id: Option<String>,
    active_run_id: Option<String>,
    /// `None` when an older server leaves the field out, `Some(None)` when nothing runs.
    activity: Option<Option<String>>,
    requested_at: Time,
    started_at: Time,
    updated_at: Time,
    last_visited_at: Time,
    last_result_at: Time,
    latest_user_message_at: Time,
    quiet: bool,
    denied: bool,
    actionable_plan: bool,
    tasks: Vec<BackgroundTask>,
    running_subagents: u64,
    request_user_only: bool,
    request_at: Time,
    parent_id: Option<String>,
    is_subagent: bool,
    is_side_chat: bool,
    is_workflow_step: bool,
    provider_native: bool,
    archived: bool,
    deleted: bool,
    settled: bool,
    pinned: bool,
}

impl ThreadShell {
    pub fn from_json(value: &Value) -> Option<Self> {
        let request = &value["pendingRuntimeRequest"];
        let lineage = &value["lineage"];
        let status = text(value, "status")?;
        let updated_at = time(value, "updatedAt");
        let has_run = value["latestRunId"].is_string();
        let latest_run_completed_at = if value.get("latestRunCompletedAt").is_some() {
            time(value, "latestRunCompletedAt")
        } else if has_run && !is_active(&status) {
            updated_at
        } else {
            None
        };
        let tasks = value["pendingBackgroundTasks"].as_array();
        Some(Self {
            id: text(value, "id")?,
            project_id: text(value, "projectId")?,
            title: clean_line(value["title"].as_str().unwrap_or_default()),
            runtime_mode: text(value, "runtimeMode").unwrap_or_default(),
            worktree_path: text(value, "worktreePath"),
            model_selection: value["modelSelection"].clone(),
            latest_run_completed_at,
            request_kind: text(request, "kind"),
            pending_guest_messages: value["pendingGuestMessageCount"].as_u64().unwrap_or(0),
            blocked_on_thread_wait: value["blockedOnThreadWait"] == true,
            last_error_class: text(value, "lastErrorClass"),
            interaction_mode: text(value, "interactionMode").unwrap_or_default(),
            status,
            has_run,
            latest_run_id: text(value, "latestRunId"),
            active_run_id: text(value, "activeRunId"),
            activity: value
                .get("activityRunStatus")
                .map(|v| v.as_str().map(str::to_string)),
            requested_at: time(value, "latestRunRequestedAt"),
            started_at: time(value, "latestRunStartedAt"),
            updated_at,
            last_visited_at: time(value, "lastVisitedAt"),
            last_result_at: time(value, "lastResultAt"),
            latest_user_message_at: time(value, "latestUserMessageAt"),
            quiet: value["latestRunQuiet"] == true,
            denied: value["latestRunPermissionDenied"] == true,
            actionable_plan: value["hasActionableProposedPlan"] == true,
            tasks: tasks
                .into_iter()
                .flatten()
                .map(|task| BackgroundTask {
                    kind: text(task, "kind").unwrap_or_default(),
                    awaited: task["awaited"] == true,
                    needs_user: task["needsUserAction"] == true,
                })
                .collect(),
            running_subagents: value["runningSubagentCount"].as_u64().unwrap_or(0),
            request_user_only: request["userOnly"] == true,
            request_at: time(request, "createdAt"),
            parent_id: text(lineage, "parentThreadId"),
            is_subagent: lineage["relationshipToParent"] == "subagent",
            is_side_chat: lineage["sideChat"] == true,
            is_workflow_step: lineage["workflowStep"] == true,
            provider_native: value["creationSource"] == "provider",
            archived: value["archivedAt"].is_string(),
            deleted: value["deletedAt"].is_string(),
            settled: value["settledOverride"] == "settled",
            pinned: value["pinnedAt"].is_string(),
        })
    }

    pub(crate) fn has_pending_approval(&self) -> bool {
        self.asks() == Some(SubagentRequest::Approval)
    }

    pub(crate) fn waits_on_user(&self) -> bool {
        self.tasks.iter().any(|task| task.needs_user)
    }

    pub(crate) fn background_holds_completion(&self) -> bool {
        self.tasks.iter().any(|task| {
            task.awaited || matches!(task.kind.as_str(), "subagent" | "background_task")
        })
    }

    /// Upstream's `shellRuntime`: what the thread is doing, as opposed to how its last run ended.
    pub(crate) fn runtime_status(&self) -> Option<String> {
        let parked = self.background_holds_completion()
            && self.status != "failed"
            && !self.has_unseen_denial();
        if parked {
            return Some("idle".into());
        }
        let activity = self.activity.clone().flatten();
        if !self.has_run && activity.is_none() {
            return None;
        }
        Some(activity.unwrap_or_else(|| self.status.clone()))
    }

    pub fn is_working(&self) -> bool {
        self.runtime_status().as_deref().is_some_and(is_active)
    }

    pub(crate) fn has_unseen_failure(&self) -> bool {
        if self.status != "failed" {
            return true;
        }
        let failed_at = self
            .latest_run_completed_at
            .or(self.started_at)
            .or(self.requested_at);
        match (failed_at, self.last_visited_at) {
            (Some(failed), Some(visited)) => failed > visited,
            _ => true,
        }
    }

    pub(crate) fn has_unseen_denial(&self) -> bool {
        self.denied
            && !matches!((self.last_visited_at, self.latest_run_completed_at),
                (Some(visited), Some(ended)) if visited >= ended)
    }

    pub(crate) fn plan_ready(&self) -> bool {
        self.interaction_mode == "plan"
            && self.actionable_plan
            && self.has_run
            && !is_active(&self.status)
            && self.active_run_id != self.latest_run_id
    }

    pub(crate) fn has_unseen_completion(&self) -> bool {
        let done = if self.quiet {
            self.last_result_at
        } else {
            self.latest_run_completed_at
        };
        self.has_run
            && !matches!(self.status.as_str(), "interrupted" | "cancelled")
            && matches!((done, self.last_visited_at), (Some(d), Some(v)) if d > v)
    }

    fn asks(&self) -> Option<SubagentRequest> {
        match self.request_kind.as_deref()? {
            "auth_refresh" => None,
            "user_input" => Some(SubagentRequest::UserInput),
            _ => Some(SubagentRequest::Approval),
        }
    }

    fn is_live(&self) -> bool {
        match &self.activity {
            Some(activity) => activity.is_some(),
            None => matches!(
                self.status.as_str(),
                "preparing" | "starting" | "running" | "waiting"
            ),
        }
    }

    /// What this child asks of its parent's row.
    fn asks_parent(&self) -> Option<SubagentRequest> {
        let on_user = self.waits_on_user().then_some(SubagentRequest::UserInput);
        if self.is_side_chat {
            return self.asks().or(on_user);
        }
        if !self.is_subagent || self.provider_native {
            return None;
        }
        let outlives_run = self.request_kind.is_some()
            && (self.request_user_only
                || (self.request_kind.as_deref() != Some("user_input")
                    && self.running_subagents > 0));
        let asked = if self.is_live() || outlives_run {
            self.asks()
        } else {
            None
        };
        match asked.or(on_user) {
            Some(SubagentRequest::UserInput) if self.request_user_only || self.waits_on_user() => {
                Some(SubagentRequest::UserOnlyInput)
            }
            request => request,
        }
    }

    /// An idle parent is about to be woken to answer a question asked at `asked`.
    fn wake_is_pending(&self, asked: DateTime<Utc>) -> bool {
        let after = |at: Time| at.is_some_and(|at| at >= asked);
        self.status == "queued"
            || !(after(self.requested_at)
                || (matches!(self.status.as_str(), "interrupted" | "cancelled")
                    && after(self.latest_run_completed_at)))
    }

    /// Settled threads are listed too: T3 settles finished chats by itself, and they stay valid.
    fn is_listed(&self) -> bool {
        let nested = self.is_subagent || self.is_side_chat || self.is_workflow_step;
        !self.archived && !self.deleted && !nested
    }
}

#[derive(Clone, Debug)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub workspace_root: String,
    pub default_model: Value,
    archived: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Project {
        id: String,
        title: String,
        threads: usize,
        /// The strongest status among its threads, for when they are not shown.
        status: Status,
    },
    Thread {
        id: String,
        project_id: String,
        title: String,
        status: Status,
        pinned: bool,
        settled: bool,
        /// The last thread of its project, which closes the tree guide.
        last: bool,
    },
}

impl Row {
    pub fn id(&self) -> &str {
        match self {
            Self::Project { id, .. } | Self::Thread { id, .. } => id,
        }
    }
}

#[derive(Default)]
pub struct ShellStore {
    projects: Vec<Project>,
    threads: BTreeMap<String, ThreadShell>,
    pub loaded: bool,
}

impl ShellStore {
    pub fn thread(&self, id: &str) -> Option<&ThreadShell> {
        self.threads.get(id)
    }

    pub fn project(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|project| project.id == id)
    }

    /// Applies one item of the shell stream. Kinds this client does not know are skipped.
    pub fn apply(&mut self, item: &Value) {
        match item["kind"].as_str() {
            // Marked snapshots only carry what T3 found out about some projects' repositories.
            // Their thread list is always empty and says nothing about the threads.
            Some("snapshot") if item["resolvedRepositoryIdentityRoots"].is_array() => {}
            Some("snapshot") => {
                let snapshot = &item["snapshot"];
                let list = |key: &str| snapshot[key].as_array().cloned().unwrap_or_default();
                self.projects = list("projects").iter().filter_map(parse_project).collect();
                self.threads = list("threads")
                    .iter()
                    .filter_map(ThreadShell::from_json)
                    .map(|thread| (thread.id.clone(), thread))
                    .collect();
                self.loaded = true;
            }
            Some("thread.updated") => {
                if let Some(thread) = ThreadShell::from_json(&item["thread"]) {
                    if item["location"] == "archive" {
                        self.threads.remove(&thread.id);
                    } else {
                        self.threads.insert(thread.id.clone(), thread);
                    }
                }
            }
            Some("thread.removed") if item["location"] != "archive" => {
                self.threads
                    .remove(item["threadId"].as_str().unwrap_or_default());
            }
            Some("project.updated") => {
                if let Some(project) = parse_project(&item["project"]) {
                    match self
                        .projects
                        .iter_mut()
                        .find(|known| known.id == project.id)
                    {
                        Some(known) => *known = project,
                        None => self.projects.push(project),
                    }
                }
            }
            Some("project.removed") => {
                let id = item["projectId"].as_str().unwrap_or_default();
                self.projects.retain(|project| project.id != id);
            }
            _ => {}
        }
    }

    pub fn rows(&self, connection: Connection) -> Vec<Row> {
        let requests = self.subagent_requests();
        let mut rows = Vec::new();
        for project in self.projects.iter().filter(|project| !project.archived) {
            let mut threads: Vec<_> = self
                .threads
                .values()
                .filter(|thread| thread.project_id == project.id && thread.is_listed())
                .collect();
            threads.sort_by_key(|thread| {
                let recent = thread.latest_user_message_at.or(thread.updated_at);
                (
                    thread.settled,
                    Reverse(thread.pinned),
                    Reverse(recent),
                    Reverse(thread.id.clone()),
                )
            });
            let statuses: Vec<_> = threads
                .iter()
                .map(|thread| {
                    let request = requests.get(thread.id.as_str()).copied();
                    resolve(thread, request, connection)
                })
                .collect();
            rows.push(Row::Project {
                id: project.id.clone(),
                title: project.title.clone(),
                threads: threads.len(),
                status: statuses.iter().copied().min().unwrap_or(Status::Idle),
            });
            let count = threads.len();
            rows.extend(threads.into_iter().zip(statuses).enumerate().map(
                |(at, (thread, status))| Row::Thread {
                    id: thread.id.clone(),
                    project_id: project.id.clone(),
                    title: thread.title.clone(),
                    status,
                    pinned: thread.pinned,
                    settled: thread.settled,
                    last: at + 1 == count,
                },
            ));
        }
        rows
    }

    /// Upstream's `pendingSubagentRequestsByThread`.
    fn subagent_requests(&self) -> HashMap<&str, SubagentRequest> {
        let mut flags: HashMap<&str, SubagentRequest> = HashMap::new();
        for child in self.threads.values() {
            let (Some(request), Some(parent_id)) = (child.asks_parent(), &child.parent_id) else {
                continue;
            };
            let question = request == SubagentRequest::UserInput && !child.is_side_chat;
            if let (true, Some(parent), Some(asked)) =
                (question, self.threads.get(parent_id), child.request_at)
                && parent.wake_is_pending(asked)
            {
                continue;
            }
            let mut seen = HashSet::from([child.id.as_str()]);
            let mut next = Some(parent_id.as_str());
            while let Some(id) = next.filter(|id| seen.insert(id)) {
                let parent = self.threads.get(id);
                // A live coordinator can answer child questions; an idle one needs the user.
                if question && parent.is_none_or(ThreadShell::is_live) {
                    break;
                }
                let flag = flags.entry(id).or_insert(request);
                *flag = (*flag).max(request);
                next = parent
                    .filter(|parent| {
                        !child.is_side_chat && (parent.is_subagent || parent.is_side_chat)
                    })
                    .and_then(|parent| parent.parent_id.as_deref());
            }
        }
        flags
    }
}

fn parse_project(value: &Value) -> Option<Project> {
    Some(Project {
        id: text(value, "id")?,
        title: clean_line(value["title"].as_str().unwrap_or_default()),
        workspace_root: text(value, "workspaceRoot")?,
        default_model: value["defaultModelSelection"].clone(),
        archived: value["archivedAt"].is_string(),
    })
}
