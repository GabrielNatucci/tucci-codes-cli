//! Connects the application state to the T3 server and to the user's terminal.

use std::collections::HashMap;
use std::io::stdout;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, Event as Input, EventStream};
use crossterm::execute;
use futures_util::StreamExt;
use ratatui::DefaultTerminal;
use serde_json::{Value, json};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Mutex, mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::app::{App, Effect, Event};
use crate::auth::{Local, Session};
use crate::icons::Icons;
use crate::rpc::{RpcClient, RpcError, Unauthorized};
use crate::theme::Theme;
use crate::ui;

const RETRY: Duration = Duration::from_secs(2);
/// How long a command waits for a lost connection before it is reported as unconfirmed.
const RESEND_WITHIN: Duration = Duration::from_secs(20);
/// `terminal.write` takes at most 65,536 UTF-16 units; a char is at most two.
const WRITE_CHARS: usize = 32_768;

/// The current connection, or `None` while there is none.
type Link = watch::Receiver<Option<RpcClient>>;
type Events = mpsc::Sender<Event>;

pub struct Options {
    pub local: Local,
    /// A token from the environment, instead of one issued for this run.
    pub token: Option<String>,
    pub runtime_mode: String,
    pub icons: Icons,
}

pub async fn run(options: Options) -> anyhow::Result<()> {
    let session = match options.token {
        Some(token) => Session::supplied(token),
        None => {
            options.local.origin()?;
            options.local.issue().await?
        }
    };
    let session = Arc::new(Mutex::new(session));
    let result = with_session(
        &options.local,
        session.clone(),
        options.runtime_mode,
        options.icons,
    )
    .await;
    let revoked = options.local.revoke(&*session.lock().await).await;
    result?;
    revoked.context("a sessão temporária não foi revogada; ela expira em 12 h")
}

async fn with_session(
    local: &Local,
    session: Arc<Mutex<Session>>,
    runtime_mode: String,
    icons: Icons,
) -> anyhow::Result<()> {
    // The first connection happens before the screen changes, so its errors stay readable.
    let client = RpcClient::connect(&local.origin()?, &session.lock().await.token).await?;
    // Bounded: when drawing falls behind, streams stop acknowledging and the server waits.
    let (events, inbox) = mpsc::channel(256);
    let (connect, link) = watch::channel(None);
    let supervisor = tokio::spawn(supervise(
        local.clone(),
        session,
        client,
        connect,
        events.clone(),
    ));
    let mut server = Server::new(link, events, runtime_mode.clone());
    let mut app = App::new();
    app.runtime_mode = runtime_mode;
    app.icons = icons;
    let variable = |name| std::env::var(name).ok();
    app.theme = Theme::detect(
        variable("COLORTERM").as_deref(),
        variable("TERM").as_deref(),
    );

    // Installs a panic hook that restores the screen too.
    let mut terminal = ratatui::try_init()?;
    let pasting = execute!(stdout(), EnableBracketedPaste);
    let result = event_loop(&mut terminal, &mut app, &mut server, inbox).await;
    let _ = execute!(stdout(), DisableBracketedPaste);
    ratatui::restore();
    let _ = execute!(stdout(), crossterm::cursor::Show);

    server.shut_down().await;
    supervisor.abort();
    pasting?;
    result
}

async fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    server: &mut Server,
    mut inbox: mpsc::Receiver<Event>,
) -> anyhow::Result<()> {
    let mut input = EventStream::new();
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hang_up = signal(SignalKind::hangup())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    loop {
        terminal.draw(|frame| ui::draw(frame, app))?;
        for effect in app.take_layout_effects() {
            server.perform(effect);
        }
        let mut batch = Vec::new();
        tokio::select! {
            typed = input.next() => match typed {
                Some(Ok(Input::Key(key))) => batch.push(Event::Key(key)),
                Some(Ok(Input::Paste(text))) => batch.push(Event::Paste(text)),
                // A resize only needs the redraw every turn of the loop does.
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error.into()),
                None => return Ok(()),
            },
            // One frame shows everything that is already here.
            _ = inbox.recv_many(&mut batch, 256) => {}
            _ = terminate.recv() => return Ok(()),
            _ = hang_up.recv() => return Ok(()),
            _ = interrupt.recv() => return Ok(()),
        }
        for event in batch {
            for effect in app.handle(event) {
                if effect == Effect::Quit {
                    return Ok(());
                }
                server.perform(effect);
            }
        }
    }
}

/// Keeps one connection up, asking for a new session if T3 no longer accepts the old one.
async fn supervise(
    local: Local,
    session: Arc<Mutex<Session>>,
    first: RpcClient,
    connect: watch::Sender<Option<RpcClient>>,
    events: Events,
) {
    let mut client = first;
    loop {
        connect.send_replace(Some(client.clone()));
        let _ = events.send(Event::Connected).await;
        client.closed().await;
        connect.send_replace(None);
        let _ = events
            .send(Event::Disconnected("o servidor fechou a conexão".into()))
            .await;
        client = loop {
            sleep(RETRY).await;
            // A restarted server may have moved to another port.
            let mut session = session.lock().await;
            let connected = match local.origin() {
                Ok(origin) => RpcClient::connect(&origin, &session.token).await,
                Err(error) => Err(error),
            };
            match connected {
                Ok(client) => break client,
                Err(error) => {
                    if error.is::<Unauthorized>()
                        && session.is_ours()
                        && let Ok(renewed) = local.issue().await
                    {
                        *session = renewed;
                    }
                    let _ = events.send(Event::Disconnected(format!("{error:#}"))).await;
                }
            }
        };
    }
}

struct Server {
    link: Link,
    events: Events,
    runtime_mode: String,
    /// The thread list and the server's providers, followed for as long as the client runs.
    always: [JoinHandle<()>; 2],
    thread: Option<JoinHandle<()>>,
    terminals: HashMap<String, Shell>,
    commands: JoinSet<()>,
}

impl Server {
    fn new(link: Link, events: Events, runtime_mode: String) -> Self {
        let always = [
            tokio::spawn(follow(
                link.clone(),
                "orchestration.subscribeShell",
                json!({}),
                events.clone(),
                Event::Shell,
            )),
            tokio::spawn(follow(
                link.clone(),
                "subscribeServerConfig",
                json!({"omitKeybindings": true}),
                events.clone(),
                Event::Config,
            )),
        ];
        Self {
            link,
            events,
            runtime_mode,
            always,
            thread: None,
            terminals: HashMap::new(),
            commands: JoinSet::new(),
        }
    }

    fn perform(&mut self, effect: Effect) {
        match effect {
            Effect::Quit => {}
            Effect::Open(id) => {
                if let Some(previous) = self.thread.take() {
                    previous.abort();
                }
                let input = json!({"threadId": id, "acceptBoundedSnapshot": true});
                self.thread = Some(tokio::spawn(follow(
                    self.link.clone(),
                    "orchestration.subscribeThread",
                    input,
                    self.events.clone(),
                    move |update| Event::Thread {
                        id: id.clone(),
                        update,
                    },
                )));
            }
            Effect::Visit(thread) => {
                let command = json!({
                    "type": "thread.visit", "commandId": new_id(), "threadId": thread,
                    "visitedAt": now(), "opened": true,
                });
                self.dispatch(command, |error| {
                    error.map(|error| Event::Notice(format!("leitura não registrada: {error}")))
                });
            }
            Effect::Send {
                thread,
                text,
                queue,
            } => {
                let mut command = json!({
                    "type": "message.dispatch", "commandId": new_id(), "messageId": new_id(),
                    "createdBy": "user", "creationSource": "web",
                    "threadId": thread, "text": text, "attachments": [],
                });
                if queue {
                    command["dispatchMode"] = json!({"type": "queue_after_active"});
                } else {
                    command["dispatchMode"] = json!({"type": "start_immediately"});
                    command["deliveryIntent"] = json!("auto");
                }
                self.dispatch(command, |error| {
                    Some(Event::Sent {
                        thread,
                        text,
                        error,
                    })
                });
            }
            Effect::Respond {
                thread,
                request,
                response,
            } => {
                let mut command = json!({
                    "type": "runtime-request.respond", "commandId": new_id(),
                    "threadId": thread, "requestId": request,
                });
                for (key, value) in response.as_object().into_iter().flatten() {
                    command[key] = value.clone();
                }
                self.dispatch(command, |error| Some(Event::Responded { request, error }));
            }
            Effect::Launch {
                project,
                text,
                model,
            } => {
                let title: String = text
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(80)
                    .collect();
                let thread = new_id();
                let input = json!({
                    "commandId": new_id(), "creationSource": "web", "threadId": thread,
                    "projectId": project, "title": title.trim(), "modelSelection": model,
                    "runtimeMode": self.runtime_mode, "interactionMode": "default",
                    "workspaceStrategy": {"type": "root"},
                    "initialMessage": {"messageId": new_id(), "text": text, "attachments": []},
                });
                self.command("orchestration.launchThread", input, |error| {
                    let result = error.map_or(Ok(thread), Err);
                    Some(Event::Launched {
                        project,
                        text,
                        result,
                    })
                });
            }
            Effect::TermOpen {
                thread,
                cwd,
                rows,
                cols,
            } => {
                let size = (rows, cols);
                let shell = Shell::open(&self.link, &self.events, &thread, cwd, size);
                if let Some(ended) = self.terminals.insert(thread, shell) {
                    let link = self.link.clone();
                    self.commands.spawn(async move { ended.close(&link).await });
                }
            }
            Effect::TermWrite {
                thread,
                data,
                reply,
            } => {
                if let Some(shell) = self.terminals.get(&thread) {
                    let _ = shell.typed.send((data, reply));
                }
            }
            Effect::TermResize { thread, rows, cols } => {
                if let Some(shell) = self.terminals.get(&thread) {
                    shell.size.send_replace((rows, cols));
                }
            }
        }
    }

    fn dispatch(
        &mut self,
        command: Value,
        done: impl FnOnce(Option<String>) -> Option<Event> + Send + 'static,
    ) {
        self.command("orchestration.dispatchCommand", command, done);
    }

    fn command(
        &mut self,
        tag: &'static str,
        input: Value,
        done: impl FnOnce(Option<String>) -> Option<Event> + Send + 'static,
    ) {
        while self.commands.try_join_next().is_some() {}
        let (link, events) = (self.link.clone(), self.events.clone());
        self.commands.spawn(async move {
            let error = confirmed(link, tag, input)
                .await
                .err()
                .map(|error| error.to_string());
            if let Some(event) = done(error) {
                let _ = events.send(event).await;
            }
        });
    }

    /// Lets commands already on their way finish, then ends the shells this client started.
    async fn shut_down(mut self) {
        for stream in self.always {
            stream.abort();
        }
        if let Some(thread) = self.thread {
            thread.abort();
        }
        // Nobody reads the events any more; they must not hold the commands up.
        drop(self.events);
        let settle = async { while self.commands.join_next().await.is_some() {} };
        let _ = timeout(Duration::from_secs(3), settle).await;
        for (_, shell) in self.terminals {
            shell.close(&self.link).await;
        }
    }
}

/// Sends a command, again if the connection drops before the answer. T3 keeps a receipt per
/// `commandId`, so a command that did arrive the first time is not carried out twice.
async fn confirmed(mut link: Link, tag: &str, input: Value) -> Result<Value, RpcError> {
    let attempts = async {
        loop {
            let Some(client) = connected(&mut link).await else {
                return Err(RpcError::Closed);
            };
            match client.call(tag, input.clone()).await {
                Err(RpcError::Closed) => sleep(Duration::from_millis(200)).await,
                result => return result,
            }
        }
    };
    timeout(RESEND_WITHIN, attempts)
        .await
        .unwrap_or(Err(RpcError::Closed))
}

async fn connected(link: &mut Link) -> Option<RpcClient> {
    link.wait_for(Option::is_some).await.ok()?.clone()
}

/// Forwards a subscription, starting it again after every reconnection. These streams
/// begin with a full snapshot, so nothing is missed in between.
async fn follow(
    mut link: Link,
    tag: &'static str,
    input: Value,
    events: Events,
    wrap: impl Fn(Value) -> Event,
) {
    while let Some(client) = connected(&mut link).await {
        let mut stream = client.subscribe(tag, input.clone());
        while let Some(item) = stream.next().await {
            let event = match item {
                Ok(update) => wrap(update),
                Err(RpcError::Closed) => break,
                Err(error) => Event::Notice(error.to_string()),
            };
            if events.send(event).await.is_err() {
                return;
            }
        }
        sleep(RETRY).await;
    }
}

/// One T3 terminal session, created by this client under an id of its own.
struct Shell {
    key: Value,
    typed: mpsc::UnboundedSender<(String, bool)>,
    size: watch::Sender<(u16, u16)>,
    tasks: [JoinHandle<()>; 3],
}

impl Shell {
    fn open(link: &Link, events: &Events, thread: &str, cwd: String, size: (u16, u16)) -> Self {
        let id = Uuid::new_v4().simple().to_string();
        let key = json!({"threadId": thread, "terminalId": format!("tucci-{}", &id[..12])});
        let (typed, keys) = mpsc::unbounded_channel();
        let (size, sizes) = watch::channel(size);
        // The first keys can be typed before the session exists.
        let (attached, ready) = watch::channel(false);
        let tasks = [
            tokio::spawn(attach(
                link.clone(),
                events.clone(),
                thread.into(),
                key.clone(),
                cwd,
                sizes.clone(),
                attached,
            )),
            tokio::spawn(write(
                link.clone(),
                events.clone(),
                key.clone(),
                keys,
                ready.clone(),
            )),
            tokio::spawn(resize(link.clone(), key.clone(), sizes, ready)),
        ];
        Self {
            key,
            typed,
            size,
            tasks,
        }
    }

    async fn close(self, link: &Link) {
        for task in self.tasks {
            task.abort();
        }
        let client = link.borrow().clone();
        if let Some(client) = client {
            let input = with(&self.key, json!({"deleteHistory": true}));
            let _ = timeout(Duration::from_secs(3), client.call("terminal.close", input)).await;
        }
    }
}

async fn attach(
    mut link: Link,
    events: Events,
    thread: String,
    key: Value,
    cwd: String,
    sizes: watch::Receiver<(u16, u16)>,
    attached: watch::Sender<bool>,
) {
    let mut resume = false;
    while let Some(client) = connected(&mut link).await {
        let (rows, cols) = *sizes.borrow();
        let input = json!({"cwd": cwd, "rows": rows, "cols": cols, "resume": resume});
        let mut stream = client.subscribe("terminal.attach", with(&key, input));
        let mut lost = false;
        while let Some(item) = stream.next().await {
            let update = match item {
                Ok(update) => update,
                Err(RpcError::Closed) => {
                    lost = true;
                    break;
                }
                Err(error) => json!({"type": "error", "message": error.to_string()}),
            };
            resume = true;
            attached.send_replace(true);
            if events
                .send(Event::Term {
                    thread: thread.clone(),
                    update,
                })
                .await
                .is_err()
            {
                return;
            }
        }
        if !lost {
            return;
        }
        attached.send_replace(false);
        sleep(Duration::from_millis(200)).await;
    }
}

/// One write at a time, so keys arrive in the order they were typed.
async fn write(
    link: Link,
    events: Events,
    key: Value,
    mut keys: mpsc::UnboundedReceiver<(String, bool)>,
    mut ready: watch::Receiver<bool>,
) {
    let mut started = false;
    let mut next = None;
    loop {
        let Some((mut data, reply)) = (match next.take() {
            Some(next) => Some(next),
            None => keys.recv().await,
        }) else {
            return;
        };
        if !started {
            started = ready.wait_for(|ready| *ready).await.is_ok();
        }
        // Whatever was typed during the previous write goes out together.
        while let Ok(more) = keys.try_recv() {
            if more.1 != reply {
                next = Some(more);
                break;
            }
            data.push_str(&more.0);
        }
        // Keys typed into a dead connection are dropped: replaying them later would be a surprise.
        let client = link.borrow().clone();
        let characters: Vec<char> = data.chars().collect();
        for part in characters.chunks(WRITE_CHARS) {
            let mut input = json!({"data": part.iter().collect::<String>()});
            if reply {
                input["reply"] = json!(true);
            }
            let result = match &client {
                Some(client) => client.call("terminal.write", with(&key, input)).await,
                None => Err(RpcError::Closed),
            };
            if let Err(error) = result {
                let _ = events
                    .send(Event::Notice(format!("teclas não entregues: {error}")))
                    .await;
                break;
            }
        }
    }
}

async fn resize(
    link: Link,
    key: Value,
    mut sizes: watch::Receiver<(u16, u16)>,
    mut ready: watch::Receiver<bool>,
) {
    while sizes.changed().await.is_ok() && ready.wait_for(|ready| *ready).await.is_ok() {
        let (rows, cols) = *sizes.borrow_and_update();
        let client = link.borrow().clone();
        if let Some(client) = client {
            // A session that has ended cannot be resized, and does not need to be.
            let _ = client
                .call(
                    "terminal.resize",
                    with(&key, json!({"rows": rows, "cols": cols})),
                )
                .await;
        }
    }
}

fn with(key: &Value, mut input: Value) -> Value {
    for (name, value) in key.as_object().into_iter().flatten() {
        input[name] = value.clone();
    }
    input
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
