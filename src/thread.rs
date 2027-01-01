//! One open conversation, fed by `orchestration.subscribeThread`.

use std::collections::HashMap;

use serde_json::Value;

use crate::request::Interaction;
use crate::sanitize::clean;
use crate::status::is_active;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    User,
    /// Sent while the agent was busy; it runs next.
    Queued,
    Assistant,
    Reasoning,
    Plan,
    /// The agent's task list, one `[x] step` per line.
    Tasks,
    Tool,
    Notice,
    Error,
}

/// One block of the transcript. The text is already safe to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: EntryKind,
    pub text: String,
    pub streaming: bool,
}

struct Item {
    id: String,
    /// Rows inherited from a parent thread keep the snapshot's order: their ordinals are
    /// from another thread.
    local: bool,
    value: Value,
}

struct Run {
    ordinal: u64,
    status: String,
    started: bool,
}

pub struct ThreadView {
    pub id: String,
    pub loaded: bool,
    /// The server left older history out of the snapshot.
    pub has_more: bool,
    items: Vec<Item>,
    messages: HashMap<String, Value>,
    runs: HashMap<String, Run>,
    requests: Vec<Value>,
}

impl ThreadView {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            loaded: false,
            has_more: false,
            items: Vec::new(),
            messages: HashMap::new(),
            runs: HashMap::new(),
            requests: Vec::new(),
        }
    }

    pub fn apply(&mut self, update: &Value) {
        match update["kind"].as_str() {
            Some("snapshot") => self.load(update),
            Some("event") => {
                let payload = &update["event"]["payload"];
                match update["event"]["type"].as_str() {
                    Some("turn-item.updated") => self.upsert_item(payload),
                    Some("message.updated") => self.upsert_message(payload),
                    Some("run.created" | "run.updated") => self.upsert_run(payload),
                    Some("runtime-request.updated") => self.upsert_request(payload),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn load(&mut self, snapshot: &Value) {
        *self = Self::new(&self.id);
        self.loaded = true;
        self.has_more = snapshot["hasMoreHistory"] == true;
        let projection = &snapshot["projection"];
        let list = |key: &str| projection[key].as_array().into_iter().flatten();
        list("runs").for_each(|run| self.upsert_run(run));
        list("messages").for_each(|message| self.upsert_message(message));
        list("runtimeRequests").for_each(|request| self.upsert_request(request));
        for row in list("visibleTurnItems") {
            if let Some(id) = row["item"]["id"].as_str() {
                self.items.push(Item {
                    id: id.into(),
                    local: row["visibility"] == "local",
                    value: row["item"].clone(),
                });
            }
        }
        // Messages waiting in the queue are not in the visible rows.
        for item in list("turnItems").filter(|item| item["inputIntent"] == "queued_turn") {
            self.upsert_item(item);
        }
    }

    fn upsert_item(&mut self, value: &Value) {
        let Some(id) = value["id"].as_str() else {
            return;
        };
        if let Some(item) = self.items.iter_mut().rev().find(|item| item.id == id) {
            item.value = value.clone();
            return;
        }
        let ordinal = value["ordinal"].as_u64();
        let after = self
            .items
            .iter()
            .rposition(|item| !item.local || item.value["ordinal"].as_u64() <= ordinal);
        let item = Item {
            id: id.into(),
            local: true,
            value: value.clone(),
        };
        self.items.insert(after.map_or(0, |at| at + 1), item);
    }

    fn upsert_message(&mut self, value: &Value) {
        if let Some(id) = value["id"].as_str() {
            self.messages.insert(id.into(), value.clone());
        }
    }

    fn upsert_run(&mut self, value: &Value) {
        if let (Some(id), Some(status)) = (value["id"].as_str(), value["status"].as_str()) {
            let run = Run {
                ordinal: value["ordinal"].as_u64().unwrap_or_default(),
                status: status.into(),
                started: value["startedAt"].is_string(),
            };
            self.runs.insert(id.into(), run);
        }
    }

    fn upsert_request(&mut self, value: &Value) {
        let known = self
            .requests
            .iter()
            .position(|request| request["id"] == value["id"]);
        match (known, value["status"] == "pending") {
            (Some(at), true) => self.requests[at] = value.clone(),
            (Some(at), false) => drop(self.requests.remove(at)),
            (None, true) => self.requests.push(value.clone()),
            (None, false) => {}
        }
    }

    /// Whether a run is under way, so a new message has to wait for its turn.
    pub fn is_busy(&self) -> bool {
        self.runs.values().any(|run| is_active(&run.status))
    }

    pub fn pending(&self) -> Vec<Interaction> {
        self.requests
            .iter()
            .filter_map(|request| {
                let item = self
                    .items
                    .iter()
                    .rev()
                    .find(|item| item.value["requestId"] == request["id"]);
                Interaction::new(request, item.map(|item| &item.value))
            })
            .collect()
    }

    pub fn entries(&self) -> Vec<Entry> {
        let items = self.items.iter().filter_map(|item| self.entry(&item.value));
        items.chain(self.queued()).collect()
    }

    /// Messages whose run has not started. T3 only creates their item when it does.
    fn queued(&self) -> impl Iterator<Item = Entry> {
        let mut waiting: Vec<_> = self
            .messages
            .values()
            .filter_map(|message| {
                let run = self.runs.get(message["runId"].as_str()?)?;
                let has_item = self
                    .items
                    .iter()
                    .any(|item| item.value["messageId"] == message["id"]);
                (run.status == "queued" && message["role"] == "user" && !has_item)
                    .then_some((run.ordinal, message))
            })
            .collect();
        waiting.sort_by_key(|(ordinal, _)| *ordinal);
        waiting.into_iter().map(|(_, message)| Entry {
            kind: EntryKind::Queued,
            text: clean(&self.body(message)).trim_end().to_string(),
            streaming: false,
        })
    }

    fn entry(&self, item: &Value) -> Option<Entry> {
        let run = item["runId"].as_str().and_then(|id| self.runs.get(id));
        let run_status = run.map_or("", |run| run.status.as_str());
        if run_status == "rolled_back" {
            return None;
        }
        let queued = item["inputIntent"] == "queued_turn";
        if queued && run_status == "cancelled" && run.is_some_and(|run| !run.started) {
            return None;
        }
        let field = |key: &str| item[key].as_str().unwrap_or_default();
        let (kind, text) = match field("type") {
            "user_message" if queued && run_status == "queued" => {
                (EntryKind::Queued, self.body(item))
            }
            "user_message" => (EntryKind::User, self.body(item)),
            "assistant_message" => (EntryKind::Assistant, self.body(item)),
            "reasoning" => (EntryKind::Reasoning, field("text").into()),
            "proposed_plan" => (EntryKind::Plan, field("markdown").into()),
            "todo_list" => (EntryKind::Tasks, todo_list(item)),
            "command_execution" => (EntryKind::Tool, command(item)),
            "file_change" => (EntryKind::Tool, file_change(item)),
            "file_search" => (
                EntryKind::Tool,
                format!("busca em arquivos: {}", field("pattern")),
            ),
            "web_search" => (
                EntryKind::Tool,
                format!("busca na web: {}", joined(&item["patterns"])),
            ),
            "dynamic_tool" => (
                EntryKind::Tool,
                format!(
                    "ferramenta: {}",
                    first(item, &["title", "toolName", "name"])
                ),
            ),
            "subagent" => (
                EntryKind::Tool,
                format!("subagente: {}", first(item, &["title", "prompt"])),
            ),
            "approval_request" => (
                EntryKind::Notice,
                format!("aprovação ({}): {}", state(item), field("prompt")),
            ),
            "user_input_request" => {
                let questions = item["questions"].as_array().into_iter().flatten();
                let questions: Vec<_> = questions.filter_map(|q| q["question"].as_str()).collect();
                (
                    EntryKind::Notice,
                    format!("pergunta ({}): {}", state(item), questions.join(" / ")),
                )
            }
            "system_notice" | "run_interrupt_request" | "run_interrupt_result" => {
                (EntryKind::Notice, field("message").into())
            }
            "notification" => (
                EntryKind::Notice,
                first(item, &["summary", "title", "detail"]).into(),
            ),
            "compaction" => (EntryKind::Notice, "contexto compactado".into()),
            "error" => (
                EntryKind::Error,
                item["failure"]["message"]
                    .as_str()
                    .unwrap_or("falha do provedor")
                    .into(),
            ),
            _ => return None,
        };
        let text = clean(&text).trim_end().to_string();
        let streaming = item["streaming"] == true;
        (!text.is_empty() || streaming).then_some(Entry {
            kind,
            text,
            streaming,
        })
    }

    fn body(&self, item: &Value) -> String {
        let own = item["text"].as_str().unwrap_or_default();
        let record = item["messageId"]
            .as_str()
            .and_then(|id| self.messages.get(id));
        let record = record.and_then(|message| message["text"].as_str());
        let mut text = match record {
            Some(text)
                if item["textOmitted"] == true
                    || (item["streaming"] == true && text.len() > own.len()) =>
            {
                text.to_string()
            }
            _ => own.to_string(),
        };
        let attachments = item["attachments"].as_array().map_or(0, Vec::len);
        if attachments > 0 {
            text.push_str(&format!("\n[{attachments} anexo(s): abra no T3 Code]"));
        }
        text
    }
}

fn first<'a>(item: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| item[*key].as_str())
        .unwrap_or_default()
}

fn joined(list: &Value) -> String {
    let list: Vec<_> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    list.join(", ")
}

fn state(item: &Value) -> &'static str {
    match item["status"].as_str() {
        Some("waiting" | "pending" | "running") => "pendente",
        Some("completed") => "respondida",
        Some("cancelled" | "interrupted") => "cancelada",
        _ => "encerrada",
    }
}

fn command(item: &Value) -> String {
    let input = first(item, &["title", "input"]);
    let input = item["input"]
        .as_str()
        .filter(|input| !input.is_empty())
        .unwrap_or(input);
    match (item["status"].as_str(), item["exitCode"].as_i64()) {
        (_, Some(code)) if code != 0 => format!("$ {input}  [código {code}]"),
        (Some("running" | "pending" | "waiting"), _) => format!("$ {input}  …"),
        (Some("failed"), _) => format!("$ {input}  [falhou]"),
        _ => format!("$ {input}"),
    }
}

fn file_change(item: &Value) -> String {
    let count = |key: &str| item[key].as_u64().unwrap_or(0);
    let name = item["fileName"].as_str().unwrap_or_default();
    format!(
        "arquivo: {name}  +{} -{}",
        count("additions"),
        count("deletions")
    )
}

fn todo_list(item: &Value) -> String {
    let steps = item["steps"].as_array().into_iter().flatten().map(|step| {
        let mark = match step["status"].as_str() {
            Some("completed") => "[x]",
            Some("running") => "[~]",
            _ => "[ ]",
        };
        format!("{mark} {}", step["text"].as_str().unwrap_or_default())
    });
    steps.collect::<Vec<_>>().join("\n")
}
