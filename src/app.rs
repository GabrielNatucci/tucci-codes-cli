//! Application state. Events go in, effects come out; nothing here does I/O.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::text::Line;
use serde_json::{Value, json};

use crate::icons::Icons;
use crate::input::Input;
use crate::keys;
use crate::request::{Draft, Interaction, Kind};
use crate::sanitize::clean_line;
use crate::shell::{Row, ShellStore};
use crate::status::Connection;
use crate::term::{TermPane, TermStatus};
use crate::theme::Theme;
use crate::thread::ThreadView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Chat,
    Request,
    Composer,
    Terminal,
}

/// In the terminal pane, `Insert` hands the keyboard to the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Open(String),
    /// Moves T3's read marker, as opening the thread in the web app does.
    Visit(String),
    Send {
        thread: String,
        text: String,
        queue: bool,
    },
    Launch {
        project: String,
        text: String,
        model: Value,
    },
    Respond {
        thread: String,
        request: String,
        response: Value,
    },
    TermOpen {
        thread: String,
        cwd: String,
        rows: u16,
        cols: u16,
    },
    /// `reply` marks the emulator's answer to a query, as opposed to something typed.
    TermWrite {
        thread: String,
        data: String,
        reply: bool,
    },
    TermResize {
        thread: String,
        rows: u16,
        cols: u16,
    },
    Quit,
}

#[derive(Clone, Debug)]
pub enum Event {
    Key(KeyEvent),
    Paste(String),
    Connected,
    Disconnected(String),
    Shell(Value),
    Config(Value),
    Thread {
        id: String,
        update: Value,
    },
    Term {
        thread: String,
        update: Value,
    },
    Sent {
        thread: String,
        text: String,
        error: Option<String>,
    },
    Launched {
        project: String,
        text: String,
        result: Result<String, String>,
    },
    Responded {
        request: String,
        error: Option<String>,
    },
    Notice(String),
}

/// Where the composer's text goes. Each target keeps its own draft.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Thread(String),
    New(String),
}

pub struct App {
    pub focus: Focus,
    pub mode: Mode,
    pub notice: Option<String>,
    pub theme: Theme,
    pub icons: Icons,
    pub connection: Connection,
    pub shell: ShellStore,
    pub selected: Option<String>,
    /// Projects whose threads are folded away in the sidebar.
    collapsed: HashSet<String>,
    pub view: Option<ThreadView>,
    pub target: Option<Target>,
    /// Shown for new threads; the runtime sends the same value.
    pub runtime_mode: String,
    pub draft: Option<Draft>,
    pub answer: Input,
    /// First visible transcript line, or `None` to follow the end.
    pub chat_top: Option<usize>,
    pub request_top: usize,
    // Written while drawing, read by scrolling.
    pub chat_lines: usize,
    pub chat_height: usize,
    pub chat_cache: Option<(u64, u16, Vec<Line<'static>>)>,
    pub revision: u64,
    last_right: Focus,
    drafts: HashMap<Target, Input>,
    /// `None` until T3 has said which providers there are.
    default_model: Option<Option<Value>>,
    answered: HashSet<String>,
    visited: Option<DateTime<Utc>>,
    terms: HashMap<String, TermPane>,
    term_visible: bool,
    term_size: (u16, u16),
    layout_effects: Vec<Effect>,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        Self {
            focus: Focus::Sidebar,
            mode: Mode::Normal,
            notice: None,
            theme: Theme::TRUE_COLOR,
            icons: Icons::default(),
            connection: Connection::Connecting,
            shell: ShellStore::default(),
            selected: None,
            collapsed: HashSet::new(),
            view: None,
            target: None,
            runtime_mode: "approval-required".into(),
            draft: None,
            answer: Input::default(),
            chat_top: None,
            request_top: 0,
            chat_lines: 0,
            chat_height: 0,
            chat_cache: None,
            revision: 0,
            last_right: Focus::Chat,
            drafts: HashMap::new(),
            default_model: None,
            answered: HashSet::new(),
            visited: None,
            terms: HashMap::new(),
            term_visible: false,
            term_size: (10, 80),
            layout_effects: Vec::new(),
        }
    }

    pub fn open_thread(&self) -> Option<&str> {
        self.view.as_ref().map(|view| view.id.as_str())
    }

    pub fn composer(&self) -> Option<&Input> {
        self.drafts.get(self.target.as_ref()?)
    }

    pub fn composer_text(&self) -> &str {
        self.composer().map_or("", |input| &input.text)
    }

    pub fn terminal_visible(&self) -> bool {
        self.term_visible && self.terminal().is_some()
    }

    pub fn terminal(&self) -> Option<&TermPane> {
        self.terms.get(self.open_thread()?)
    }

    /// The sidebar's visible rows.
    pub fn rows(&self) -> Vec<Row> {
        let mut rows = self.shell.rows(self.connection);
        rows.retain(|row| match row {
            Row::Project { .. } => true,
            Row::Thread { project_id, .. } => !self.is_collapsed(project_id),
        });
        rows
    }

    pub fn is_collapsed(&self, project: &str) -> bool {
        self.collapsed.contains(project)
    }

    /// The requests of the open thread this client has not answered yet.
    pub fn pending(&self) -> Vec<Interaction> {
        let pending = self
            .view
            .as_ref()
            .map(ThreadView::pending)
            .unwrap_or_default();
        pending
            .into_iter()
            .filter(|request| !self.answered.contains(&request.id))
            .collect()
    }

    /// Called while drawing with the size a terminal pane has, or would have if opened.
    pub fn set_terminal_size(&mut self, rows: u16, cols: u16) {
        let size = (rows.clamp(1, 500), cols.clamp(1, 1000));
        if size == self.term_size {
            return;
        }
        self.term_size = size;
        if let (true, Some(thread)) = (self.terminal_visible(), self.open_thread()) {
            let resize = Effect::TermResize {
                thread: thread.into(),
                rows: size.0,
                cols: size.1,
            };
            self.layout_effects.push(resize);
        }
    }

    pub fn take_layout_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.layout_effects)
    }

    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => vec![],
            Event::Key(key) => {
                self.notice = None;
                self.key(key)
            }
            Event::Paste(text) => self.paste(&text),
            Event::Connected => {
                self.connection = Connection::Connected;
                self.notice = None;
                vec![]
            }
            Event::Disconnected(reason) => {
                self.connection = Connection::Reconnecting;
                self.notify(format!("sem conexão: {reason}"))
            }
            Event::Shell(update) => self.shell_update(&update),
            Event::Config(config) => {
                // The stream also carries settings and other changes this client does not use.
                let providers = [
                    &config["config"]["providers"],
                    &config["payload"]["providers"],
                ];
                if let Some(providers) = providers.into_iter().find_map(Value::as_array)
                    && matches!(
                        config["type"].as_str(),
                        Some("snapshot" | "providerStatuses")
                    )
                {
                    self.default_model = Some(default_model(providers));
                }
                vec![]
            }
            Event::Thread { id, update } => {
                if let Some(view) = self.view.as_mut().filter(|view| view.id == id) {
                    view.apply(&update);
                    self.revision += 1;
                    self.sync_draft();
                }
                vec![]
            }
            Event::Term { thread, update } => self.term_update(thread, &update),
            Event::Sent {
                thread,
                text,
                error,
            } => match error {
                Some(error) => self.give_back(Target::Thread(thread), text, &error),
                None => vec![],
            },
            Event::Launched {
                project,
                text,
                result,
            } => {
                if result.is_ok() {
                    self.collapsed.remove(&project);
                }
                let target = Target::New(project);
                match result {
                    Err(error) => self.give_back(target, text, &error),
                    Ok(id) if self.target.as_ref() == Some(&target) => self.open(id),
                    Ok(_) => self.notify("conversa criada; ela está na lista"),
                }
            }
            Event::Responded { request, error } => match error {
                Some(error) => {
                    self.answered.remove(&request);
                    self.draft = None;
                    self.sync_draft();
                    self.notify(format!("resposta não enviada: {error}"))
                }
                None => vec![],
            },
            Event::Notice(text) => self.notify(text),
        }
    }

    fn notify(&mut self, text: impl Into<String>) -> Vec<Effect> {
        self.notice = Some(clean_line(&text.into()));
        vec![]
    }

    /// An unsent message returns to its composer, unless something else was typed there since.
    fn give_back(&mut self, target: Target, text: String, error: &str) -> Vec<Effect> {
        let draft = self.drafts.entry(target).or_default();
        if draft.text.is_empty() {
            *draft = Input::new(text);
        }
        self.notify(format!("mensagem não confirmada: {error}"))
    }

    fn shell_update(&mut self, update: &Value) -> Vec<Effect> {
        let before = self.rows();
        self.shell.apply(update);
        let rows = self.rows();
        let kept = self
            .selected
            .as_ref()
            .is_some_and(|id| rows.iter().any(|row| row.id() == id));
        if !kept {
            let old = before
                .iter()
                .position(|row| Some(row.id()) == self.selected.as_deref());
            let at = old.unwrap_or(0).min(rows.len().saturating_sub(1));
            self.selected = rows.get(at).map(|row| row.id().to_string());
        }
        // The user is looking at the thread, so a run that just ended there has been seen.
        let open = self.open_thread().and_then(|id| self.shell.thread(id));
        match open.map(|thread| (thread.id.clone(), thread.latest_run_completed_at)) {
            Some((id, Some(done))) if self.visited != Some(done) => {
                self.visited = Some(done);
                vec![Effect::Visit(id)]
            }
            _ => vec![],
        }
    }

    fn term_update(&mut self, thread: String, update: &Value) -> Vec<Effect> {
        let shown = self.open_thread() == Some(&thread);
        let Some(pane) = self.terms.get_mut(&thread) else {
            return vec![];
        };
        let reply = pane.apply(update);
        if shown && self.focus == Focus::Terminal && matches!(pane.status, TermStatus::Ended(_)) {
            self.mode = Mode::Normal;
        }
        reply
            .map(|data| Effect::TermWrite {
                thread,
                data,
                reply: true,
            })
            .into_iter()
            .collect()
    }

    /// Keeps the draft on the oldest unanswered request, and only on that one.
    fn sync_draft(&mut self) {
        let pending = self.pending();
        let front = pending.first();
        if self.draft.as_ref().map(|draft| &draft.request_id) != front.map(|request| &request.id) {
            self.draft = front.map(Draft::new);
            self.request_top = 0;
            if self.focus == Focus::Request {
                self.mode = Mode::Normal;
            }
        }
        if self.draft.is_none() && self.focus == Focus::Request {
            self.set_focus(Focus::Chat);
        }
    }

    fn open(&mut self, id: String) -> Vec<Effect> {
        self.set_focus(Focus::Chat);
        self.selected = Some(id.clone());
        self.target = Some(Target::Thread(id.clone()));
        if self.open_thread() == Some(&id) {
            return vec![];
        }
        self.visited = self
            .shell
            .thread(&id)
            .and_then(|thread| thread.latest_run_completed_at);
        self.view = Some(ThreadView::new(&id));
        self.chat_top = None;
        self.revision += 1;
        self.sync_draft();
        vec![Effect::Open(id.clone()), Effect::Visit(id)]
    }

    fn set_focus(&mut self, focus: Focus) {
        self.focus = focus;
        self.mode = Mode::Normal;
        if focus != Focus::Sidebar {
            self.last_right = focus;
        }
    }

    fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('t') {
            return self.toggle_terminal();
        }
        if self.focus == Focus::Terminal && self.mode == Mode::Insert {
            // Legacy terminals send Ctrl+] as 0x1d, which crossterm names Ctrl+5.
            if ctrl && matches!(key.code, KeyCode::Char(']' | '5')) {
                self.mode = Mode::Normal;
                return vec![];
            }
            let application = self
                .terminal()
                .is_some_and(|pane| pane.screen().application_cursor());
            return keys::encode(&key, application)
                .map_or(vec![], |data| self.write_terminal(data));
        }
        if ctrl {
            match key.code {
                KeyCode::Char(c @ ('h' | 'j' | 'k' | 'l')) => return self.move_focus(c),
                KeyCode::Char('c') if self.mode == Mode::Normal => {
                    return self.notify("pressione q no modo NORMAL para sair");
                }
                KeyCode::Char('c') => return self.escape(),
                _ => {}
            }
        }
        match self.mode {
            Mode::Insert if key.code == KeyCode::Esc => self.escape(),
            Mode::Insert if self.focus == Focus::Request => self.answer_key(key),
            Mode::Insert => self.composer_key(key),
            Mode::Normal => self.normal_key(key, ctrl),
        }
    }

    fn escape(&mut self) -> Vec<Effect> {
        if let (Focus::Request, Some(draft)) = (self.focus, &mut self.draft) {
            draft.set_custom(self.answer.text.clone());
        }
        self.mode = Mode::Normal;
        vec![]
    }

    fn write_terminal(&self, data: String) -> Vec<Effect> {
        let thread = self.open_thread().map(str::to_string);
        thread
            .map(|thread| Effect::TermWrite {
                thread,
                data,
                reply: false,
            })
            .into_iter()
            .collect()
    }

    fn move_focus(&mut self, direction: char) -> Vec<Effect> {
        let mut stack = vec![Focus::Chat];
        if self.draft.is_some() {
            stack.push(Focus::Request);
        }
        stack.push(Focus::Composer);
        if self.terminal_visible() {
            stack.push(Focus::Terminal);
        }
        let here = stack.iter().position(|focus| *focus == self.focus);
        let next = match (direction, here) {
            ('h', _) => Focus::Sidebar,
            ('l', None) if stack.contains(&self.last_right) => self.last_right,
            ('l', None) => Focus::Chat,
            ('j', Some(at)) => stack[(at + 1).min(stack.len() - 1)],
            ('k', Some(at)) => stack[at.saturating_sub(1)],
            _ => self.focus,
        };
        self.escape();
        self.set_focus(next);
        vec![]
    }

    fn normal_key(&mut self, key: KeyEvent, ctrl: bool) -> Vec<Effect> {
        let half = isize::try_from(self.chat_height / 2).unwrap_or(1).max(1);
        match key.code {
            KeyCode::Char('d') if ctrl => return self.scroll(half),
            KeyCode::Char('u') if ctrl => return self.scroll(-half),
            KeyCode::PageDown => return self.scroll(half),
            KeyCode::PageUp => return self.scroll(-half),
            _ if ctrl => return vec![],
            _ => {}
        }
        match key.code {
            KeyCode::Char('q') => return vec![Effect::Quit],
            KeyCode::Char('i') => return self.insert(),
            KeyCode::Char('n') => return self.new_thread(),
            KeyCode::Char('a') if self.draft.is_some() => self.set_focus(Focus::Request),
            KeyCode::Char('a') => return self.notify("nenhum pedido pendente nesta conversa"),
            KeyCode::Char('j') | KeyCode::Down => return self.step(1),
            KeyCode::Char('k') | KeyCode::Up => return self.step(-1),
            KeyCode::Char('h') | KeyCode::Left if self.focus == Focus::Sidebar => self.fold(),
            KeyCode::Char('l') | KeyCode::Right if self.focus == Focus::Sidebar => {
                return self.unfold();
            }
            KeyCode::Char('g') | KeyCode::Home => return self.jump(false),
            KeyCode::Char('G') | KeyCode::End => return self.jump(true),
            KeyCode::Char(' ') if self.focus == Focus::Request => {
                if let Some(draft) = &mut self.draft {
                    draft.toggle();
                }
            }
            KeyCode::Enter if self.focus == Focus::Request => return self.confirm(),
            KeyCode::Enter if self.focus == Focus::Sidebar => {
                let rows = self.rows();
                return match rows
                    .iter()
                    .find(|row| Some(row.id()) == self.selected.as_deref())
                {
                    Some(Row::Thread { id, .. }) => self.open(id.clone()),
                    _ => self.notify("n cria uma conversa neste projeto"),
                };
            }
            _ => {}
        }
        vec![]
    }

    fn insert(&mut self) -> Vec<Effect> {
        match self.focus {
            Focus::Terminal => {
                if self
                    .terminal()
                    .is_some_and(|pane| matches!(pane.status, TermStatus::Ended(_)))
                {
                    return self.start_terminal();
                }
                self.mode = Mode::Insert;
                vec![]
            }
            Focus::Request => match self.draft.as_ref().filter(|draft| draft.allows_custom()) {
                Some(draft) => {
                    self.answer = Input::new(draft.custom.clone());
                    self.mode = Mode::Insert;
                    vec![]
                }
                None => self.notify("este pedido só aceita as opções listadas"),
            },
            _ if self.target.is_none() => self.notify("abra uma conversa com Enter ou crie com n"),
            _ => {
                self.set_focus(Focus::Composer);
                self.mode = Mode::Insert;
                vec![]
            }
        }
    }

    fn new_thread(&mut self) -> Vec<Effect> {
        let rows = self.rows();
        let project = rows.iter().find_map(|row| match row {
            Row::Project { id, .. } if Some(id) == self.selected.as_ref() => Some(id),
            Row::Thread { id, project_id, .. } if Some(id) == self.selected.as_ref() => {
                Some(project_id)
            }
            _ => None,
        });
        let Some(project) = project.cloned() else {
            return self.notify("nenhum projeto: adicione um com `t3 project add <pasta>`");
        };
        self.target = Some(Target::New(project));
        self.set_focus(Focus::Composer);
        self.mode = Mode::Insert;
        vec![]
    }

    /// Goes from a thread to its project, and folds a project that is already selected.
    fn fold(&mut self) {
        let rows = self.rows();
        match rows
            .iter()
            .find(|row| Some(row.id()) == self.selected.as_deref())
        {
            Some(Row::Thread { project_id, .. }) => self.selected = Some(project_id.clone()),
            Some(Row::Project { id, .. }) => {
                self.collapsed.insert(id.clone());
            }
            None => {}
        }
    }

    /// Unfolds the selected project, or goes to its first thread if it is open.
    fn unfold(&mut self) -> Vec<Effect> {
        let rows = self.rows();
        match rows
            .iter()
            .find(|row| Some(row.id()) == self.selected.as_deref())
        {
            Some(Row::Project { id, threads, .. })
                if !self.collapsed.remove(id) && *threads > 0 =>
            {
                self.step(1)
            }
            _ => vec![],
        }
    }

    fn step(&mut self, delta: isize) -> Vec<Effect> {
        match self.focus {
            Focus::Sidebar => {
                let rows = self.rows();
                let at = rows
                    .iter()
                    .position(|row| Some(row.id()) == self.selected.as_deref());
                let at = at
                    .unwrap_or(0)
                    .saturating_add_signed(delta)
                    .min(rows.len().saturating_sub(1));
                self.selected = rows.get(at).map(|row| row.id().to_string());
                vec![]
            }
            Focus::Request => {
                if let Some(draft) = &mut self.draft {
                    draft.move_by(delta);
                }
                vec![]
            }
            _ => self.scroll(delta),
        }
    }

    fn jump(&mut self, end: bool) -> Vec<Effect> {
        let far = isize::MAX / 2;
        match self.focus {
            Focus::Sidebar | Focus::Request => self.step(if end { far } else { -far }),
            _ => self.scroll(if end { far } else { -far }),
        }
    }

    fn scroll(&mut self, delta: isize) -> Vec<Effect> {
        match self.focus {
            Focus::Terminal => {
                let thread = self.open_thread().map(str::to_string);
                if let Some(pane) = thread.and_then(|thread| self.terms.get_mut(&thread)) {
                    pane.scroll(-delta);
                }
            }
            Focus::Request => self.request_top = self.request_top.saturating_add_signed(delta),
            Focus::Sidebar => return self.step(delta),
            Focus::Chat | Focus::Composer => {
                let last = self.chat_lines.saturating_sub(self.chat_height);
                let top = self.chat_top.unwrap_or(last).saturating_add_signed(delta);
                self.chat_top = (top < last).then_some(top);
            }
        }
        vec![]
    }

    fn composer_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        if key.code == KeyCode::Enter && key.modifiers.is_empty() {
            return self.submit();
        }
        if let Some(target) = self.target.clone() {
            self.drafts.entry(target).or_default().key(&key);
        }
        vec![]
    }

    fn submit(&mut self) -> Vec<Effect> {
        let Some(target) = self.target.clone() else {
            return vec![];
        };
        let text = self.composer_text().trim().to_string();
        if text.is_empty() {
            return vec![];
        }
        if self.connection != Connection::Connected {
            return self.notify("sem conexão com o T3; a mensagem continua aqui");
        }
        let effect = match &target {
            Target::Thread(id) => {
                let working = self
                    .shell
                    .thread(id)
                    .is_some_and(|thread| thread.is_working());
                let busy = self
                    .view
                    .as_ref()
                    .is_some_and(|view| view.id == *id && view.is_busy());
                Effect::Send {
                    thread: id.clone(),
                    text,
                    queue: working || busy,
                }
            }
            Target::New(project) => match self.model_for(project) {
                Some(model) => Effect::Launch {
                    project: project.clone(),
                    text,
                    model,
                },
                None if self.default_model.is_none() => {
                    return self
                        .notify("carregando os provedores do T3; tente de novo em instantes");
                }
                None => {
                    return self.notify("nenhum provedor pronto no T3; veja os provedores no app");
                }
            },
        };
        self.drafts.remove(&target);
        self.chat_top = None;
        vec![effect]
    }

    /// The project's own default, or else that of the first provider that is ready.
    pub fn model_for(&self, project: &str) -> Option<Value> {
        let own = self
            .shell
            .project(project)
            .map(|project| &project.default_model);
        own.filter(|model| model.is_object())
            .cloned()
            .or_else(|| self.default_model.clone().flatten())
    }

    fn answer_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        if key.code == KeyCode::Enter && key.modifiers.is_empty() {
            self.escape();
            return self.confirm();
        }
        self.answer.key(&key);
        vec![]
    }

    fn confirm(&mut self) -> Vec<Effect> {
        let pending = self.pending();
        let (Some(request), Some(draft), Some(thread)) = (
            pending.first(),
            &mut self.draft,
            self.view.as_ref().map(|view| view.id.clone()),
        ) else {
            return vec![];
        };
        if let Some(reason) = &request.blocked {
            return self.notify(reason.clone());
        }
        if self.connection != Connection::Connected {
            return self.notify("sem conexão com o T3; nada foi respondido");
        }
        match draft.confirm() {
            Err(hint) => self.notify(hint),
            Ok(None) => vec![],
            Ok(Some(response)) => {
                let request = request.id.clone();
                self.answered.insert(request.clone());
                self.sync_draft();
                vec![Effect::Respond {
                    thread,
                    request,
                    response,
                }]
            }
        }
    }

    fn paste(&mut self, text: &str) -> Vec<Effect> {
        match (self.focus, self.mode, self.target.clone()) {
            (Focus::Terminal, Mode::Insert, _) => {
                let bracketed = self
                    .terminal()
                    .is_some_and(|pane| pane.screen().bracketed_paste());
                self.write_terminal(keys::paste(text, bracketed))
            }
            (Focus::Request, Mode::Insert, _) => {
                self.answer.insert(text);
                vec![]
            }
            (Focus::Composer, _, Some(target)) => {
                self.drafts.entry(target).or_default().insert(text);
                vec![]
            }
            _ => self.notify("pressione i antes de colar"),
        }
    }

    fn toggle_terminal(&mut self) -> Vec<Effect> {
        if self.terminal_visible() {
            self.term_visible = false;
            if self.focus == Focus::Terminal {
                self.set_focus(Focus::Composer);
            }
            return vec![];
        }
        let Some(pane_ended) = self.view.as_ref().map(|view| {
            self.terms
                .get(&view.id)
                .is_none_or(|pane| matches!(pane.status, TermStatus::Ended(_)))
        }) else {
            return self.notify("abra uma conversa: o terminal do T3 pertence a ela");
        };
        if pane_ended {
            return self.start_terminal();
        }
        self.show_terminal();
        vec![]
    }

    fn show_terminal(&mut self) {
        self.term_visible = true;
        self.set_focus(Focus::Terminal);
        self.mode = Mode::Insert;
    }

    fn start_terminal(&mut self) -> Vec<Effect> {
        if self.connection != Connection::Connected {
            return self.notify("sem conexão com o T3");
        }
        let thread = self.open_thread().and_then(|id| self.shell.thread(id));
        let place = thread.and_then(|thread| {
            let root = || {
                Some(
                    self.shell
                        .project(&thread.project_id)?
                        .workspace_root
                        .clone(),
                )
            };
            Some((
                thread.id.clone(),
                thread.worktree_path.clone().or_else(root)?,
            ))
        });
        let Some((thread, cwd)) = place else {
            return self.notify("a pasta desta conversa ainda não é conhecida");
        };
        let (rows, cols) = self.term_size;
        self.terms.insert(thread.clone(), TermPane::new(rows, cols));
        self.show_terminal();
        vec![Effect::TermOpen {
            thread,
            cwd,
            rows,
            cols,
        }]
    }
}

impl Draft {
    /// Labels for the request's options, with whether each is checked.
    pub fn options(&self, kind: &Kind) -> Vec<(bool, String)> {
        match kind {
            Kind::Approval { options, .. } => options
                .iter()
                .map(|option| {
                    let warning = option
                        .warning
                        .as_ref()
                        .map(|warning| format!("  ⚠ {warning}"));
                    (
                        false,
                        format!("{}{}", option.label, warning.unwrap_or_default()),
                    )
                })
                .collect(),
            Kind::Questions(_) => self
                .current()
                .into_iter()
                .flat_map(|question| {
                    question.choices.iter().enumerate().map(|(at, choice)| {
                        (
                            self.picked.contains(&at),
                            format!("{} — {}", choice.label, choice.description),
                        )
                    })
                })
                .collect(),
            Kind::Unsupported(_) => vec![],
        }
    }
}

fn default_model(providers: &[Value]) -> Option<Value> {
    providers
        .iter()
        .filter(|p| p["enabled"] == true && p["status"] == "ready")
        .find_map(|provider| {
            let models = provider["models"].as_array()?;
            let model = models
                .iter()
                .find(|model| model["isDefault"] == true)
                .or(models.first())?;
            Some(json!({"instanceId": provider["instanceId"], "model": model["slug"]}))
        })
}
