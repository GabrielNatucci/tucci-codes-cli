//! What an agent waits on the user for, and the answer being put together.
//! Nothing here ever answers by itself: a draft starts with no choice made.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::sanitize::{clean, clean_line, reveal};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalOption {
    pub decision: String,
    pub label: String,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub description: String,
    /// Sent back exactly as the provider wrote it, so it is never sanitized. Not for drawing.
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub text: String,
    pub choices: Vec<Choice>,
    pub multi: bool,
    pub min: Option<usize>,
    pub max: Option<usize>,
    pub custom: bool,
    pub initial: String,
    pub required: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Approval {
        detail: String,
        options: Vec<ApprovalOption>,
    },
    Questions(Vec<Question>),
    Unsupported(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interaction {
    pub id: String,
    pub kind: Kind,
    /// Why this client cannot answer.
    pub blocked: Option<String>,
}

impl Interaction {
    /// Joins a runtime request with the timeline item that describes it.
    pub fn new(request: &Value, item: Option<&Value>) -> Option<Self> {
        let kind = match item.and_then(|item| Some((item["type"].as_str()?, item))) {
            Some(("approval_request", item)) => approval(item),
            Some(("user_input_request", item)) => {
                let questions = item["questions"].as_array().into_iter().flatten();
                Kind::Questions(questions.filter_map(question).collect())
            }
            _ => Kind::Unsupported(clean_line(
                request["kind"].as_str().unwrap_or("desconhecido"),
            )),
        };
        let capability = &request["responseCapability"];
        let blocked = match capability["type"].as_str() {
            Some("live" | "message") => matches!(kind, Kind::Unsupported(_))
                .then(|| "este tipo de pedido só pode ser respondido no T3 Code".into()),
            _ => Some(clean_line(
                capability["reason"]
                    .as_str()
                    .unwrap_or("pedido indisponível"),
            )),
        };
        Some(Self {
            id: request["id"].as_str()?.into(),
            kind,
            blocked,
        })
    }
}

fn approval(item: &Value) -> Kind {
    let mut detail = vec![reveal(item["requestKind"].as_str().unwrap_or_default())];
    let mut line = |label: &str, value: &Value| {
        if let Some(value) = value.as_str().filter(|value| !value.is_empty()) {
            detail.push(format!("{label}{}", reveal(value)));
        }
    };
    line("", &item["prompt"]);
    line("motivo: ", &item["reason"]);
    line("aplicativo: ", &item["appName"]);
    line("apesar do acesso total: ", &item["fullAccessOverride"]);
    let hooks = &item["pushHooks"];
    line("hooks de push no branch ", &hooks["branch"]);
    for file in hooks["files"].as_array().into_iter().flatten() {
        line("  arquivo: ", file);
    }
    for command in hooks["commands"].as_array().into_iter().flatten() {
        line("  comando: ", &command["command"]);
    }
    let offered = item["options"]
        .as_array()
        .filter(|options| !options.is_empty());
    let options = match offered {
        Some(options) => options
            .iter()
            .filter_map(|option| {
                Some(ApprovalOption {
                    decision: option["decision"].as_str()?.into(),
                    label: clean_line(option["label"].as_str()?),
                    warning: option["warning"].as_str().map(clean_line),
                })
            })
            .collect(),
        // Upstream's defaults, in upstream's order.
        None => [
            ("cancel", "Cancelar"),
            ("decline", "Recusar"),
            ("acceptForSession", "Permitir sempre nesta sessão"),
            ("accept", "Aprovar"),
        ]
        .map(|(decision, label)| ApprovalOption {
            decision: decision.into(),
            label: label.into(),
            warning: None,
        })
        .into(),
    };
    Kind::Approval {
        detail: detail.join("\n"),
        options,
    }
}

fn question(value: &Value) -> Option<Question> {
    let count = |key: &str| {
        value[key]
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
    };
    let shown = |value: &Value| clean(value.as_str().unwrap_or_default());
    Some(Question {
        id: value["id"].as_str()?.into(),
        header: shown(&value["header"]),
        text: shown(&value["question"]),
        choices: value["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|option| {
                let label = option["label"].as_str()?;
                Some(Choice {
                    label: clean_line(label),
                    description: clean_line(option["description"].as_str().unwrap_or_default()),
                    value: option["value"].as_str().unwrap_or(label.trim()).into(),
                })
            })
            .collect(),
        multi: value["multiSelect"] == true,
        min: count("minSelections"),
        max: count("maxSelections"),
        custom: value["allowCustomAnswer"] != false,
        initial: value["initialAnswer"].as_str().unwrap_or_default().into(),
        required: value["required"].as_bool(),
    })
}

pub struct Draft {
    /// The request this draft answers; a newer request never inherits it.
    pub request_id: String,
    pub cursor: Option<usize>,
    pub question: usize,
    pub picked: BTreeSet<usize>,
    pub custom: String,
    kind: Kind,
    answers: Map<String, Value>,
}

impl Draft {
    pub fn new(interaction: &Interaction) -> Self {
        let mut draft = Self {
            request_id: interaction.id.clone(),
            cursor: None,
            question: 0,
            picked: BTreeSet::new(),
            custom: String::new(),
            kind: interaction.kind.clone(),
            answers: Map::new(),
        };
        draft.custom = draft
            .current()
            .map(|q| q.initial.clone())
            .unwrap_or_default();
        draft
    }

    pub fn current(&self) -> Option<&Question> {
        match &self.kind {
            Kind::Questions(questions) => questions.get(self.question),
            _ => None,
        }
    }

    pub fn allows_custom(&self) -> bool {
        self.current().is_some_and(|question| question.custom)
    }

    fn choices(&self) -> usize {
        match &self.kind {
            Kind::Approval { options, .. } => options.len(),
            Kind::Questions(_) => self.current().map_or(0, |question| question.choices.len()),
            Kind::Unsupported(_) => 0,
        }
    }

    /// The first move lands on the first option, or on the last when moving up.
    pub fn move_by(&mut self, delta: isize) {
        let Some(last) = self.choices().checked_sub(1) else {
            return;
        };
        self.cursor = Some(match self.cursor {
            None if delta < 0 => last,
            None => 0,
            Some(at) => at.saturating_add_signed(delta).min(last),
        });
    }

    pub fn toggle(&mut self) {
        let multi = self.current().is_some_and(|question| question.multi);
        if let (true, Some(at)) = (multi, self.cursor)
            && !self.picked.remove(&at)
        {
            self.picked.insert(at);
        }
    }

    pub fn set_custom(&mut self, text: String) {
        self.custom = text;
    }

    /// Settles the current question or approval. Gives the response once all are settled.
    pub fn confirm(&mut self) -> Result<Option<Value>, String> {
        let questions = match &self.kind {
            Kind::Approval { options, .. } => {
                let chosen = self.cursor.and_then(|at| options.get(at));
                let chosen = chosen.ok_or("escolha uma opção com j/k antes de confirmar")?;
                return Ok(Some(json!({"decision": chosen.decision})));
            }
            Kind::Questions(questions) => questions,
            Kind::Unsupported(_) => return Err("responda no T3 Code".into()),
        };
        let total = questions.len();
        let question = questions
            .get(self.question)
            .ok_or("pergunta sem conteúdo")?;
        if let Some(answer) = self.answer(question)? {
            self.answers.insert(question.id.clone(), answer);
        }
        self.question += 1;
        self.cursor = None;
        self.picked.clear();
        self.custom = self
            .current()
            .map(|q| q.initial.clone())
            .unwrap_or_default();
        Ok((self.question == total).then(|| json!({"answers": self.answers})))
    }

    /// Upstream's `resolvePendingUserInputAnswer`. `None` skips an optional question.
    fn answer(&self, question: &Question) -> Result<Option<Value>, String> {
        let needs_choices =
            question.multi && question.required == Some(true) && question.min.is_some();
        let custom = self.custom.trim();
        if question.custom && !custom.is_empty() && !needs_choices {
            return Ok(Some(json!(custom)));
        }
        if question.required == Some(false) && question.choices.is_empty() {
            return Ok(Some(json!("")));
        }
        let skip = question.required == Some(false);
        if question.multi {
            let picked: Vec<_> = self
                .picked
                .iter()
                .filter_map(|at| question.choices.get(*at))
                .map(|choice| choice.value.as_str())
                .collect();
            let (min, max) = (
                question.min.unwrap_or(1),
                question.max.unwrap_or(usize::MAX),
            );
            return match picked.len() {
                0 if skip => Ok(None),
                // Upstream reads this as "none of these"; here it takes a visible choice.
                0 => Err("marque opções com espaço".into()),
                count if count < min || count > max => Err(match question.max {
                    Some(max) => format!("marque de {min} a {max} opções"),
                    None => format!("marque ao menos {min} opções"),
                }),
                _ => Ok(Some(json!(picked))),
            };
        }
        match self.cursor.and_then(|at| question.choices.get(at)) {
            Some(choice) => Ok(Some(json!(choice.value))),
            None if skip => Ok(None),
            None if question.choices.is_empty() => Err("escreva a resposta com i".into()),
            None => Err("escolha uma opção com j/k".into()),
        }
    }
}
