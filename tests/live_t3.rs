//! End to end: the compiled binary in a pseudo-terminal, against the installed `t3`.
//!
//! Every server here has its own temporary HOME, data directory and loopback port, and a
//! scripted provider (`fixtures/fake_codex.py`), so no model is called and no existing T3
//! state is touched. Run with:
//!
//!     cargo test --locked --test live_t3 -- --ignored --test-threads=1

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, ExitStatus, PtySize, native_pty_system};

const PATIENCE: Duration = Duration::from_secs(25);

struct Server {
    root: PathBuf,
    t3: String,
    port: u16,
    process: Option<Child>,
}

impl Server {
    fn start(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("tucci-live-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["home", "base/userdata", "proj"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let provider = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_codex.py");
        let settings = serde_json::json!({"providerInstances": {
            "codex": {"driver": "codex", "enabled": true, "config": {"binaryPath": provider}},
            "claudeAgent": {"driver": "claudeAgent", "enabled": false}
        }});
        fs::write(
            root.join("base/userdata/settings.json"),
            settings.to_string(),
        )
        .unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let t3 = std::env::var("TUCCI_T3_BIN").unwrap_or_else(|_| {
            let found = Command::new("sh")
                .args(["-c", "command -v t3"])
                .output()
                .unwrap();
            String::from_utf8(found.stdout).unwrap().trim().to_string()
        });
        assert!(!t3.is_empty(), "t3 is not installed");
        let mut server = Self {
            root,
            t3,
            port,
            process: None,
        };
        server.boot();
        server.t3(&[
            "project",
            "add",
            "--title",
            "sandbox",
            server.path("proj").to_str().unwrap(),
        ]);
        server
    }
    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
    fn environment(&self) -> Vec<(&'static str, String)> {
        vec![
            ("HOME", self.path("home").display().to_string()),
            ("PATH", "/usr/local/bin:/usr/bin:/bin".into()),
            ("SHELL", "/bin/bash".into()),
            ("TERM", "xterm-256color".into()),
            ("LANG", "C.UTF-8".into()),
            ("T3CODE_TELEMETRY_ENABLED", "false".into()),
        ]
    }
    fn boot(&mut self) {
        let _ = fs::remove_file(self.path("base/userdata/server-runtime.json"));
        let log = fs::File::create(self.path("server.log")).unwrap();
        let mut command = Command::new(&self.t3);
        command.args([
            "serve",
            "--host",
            "127.0.0.1",
            "--no-browser",
            "--port",
            &self.port.to_string(),
        ]);
        command
            .arg("--base-dir")
            .arg(self.path("base"))
            .arg(self.path("proj"));
        command
            .env_clear()
            .envs(self.environment())
            .stdin(Stdio::null());
        command.stdout(log.try_clone().unwrap()).stderr(log);
        self.process = Some(command.spawn().unwrap());
        let deadline = Instant::now() + PATIENCE;
        while !self.path("base/userdata/server-runtime.json").exists() {
            assert!(Instant::now() < deadline, "t3 did not start");
            sleep(Duration::from_millis(100));
        }
    }
    fn stop(&mut self) {
        if let Some(mut process) = self.process.take() {
            let _ = Command::new("kill").arg(process.id().to_string()).status();
            let deadline = Instant::now() + Duration::from_secs(10);
            while process.try_wait().unwrap().is_none() {
                if Instant::now() > deadline {
                    let _ = process.kill();
                }
                sleep(Duration::from_millis(50));
            }
        }
    }
    fn t3(&self, args: &[&str]) -> String {
        let output = Command::new(&self.t3)
            .args(args)
            .arg("--base-dir")
            .arg(self.path("base"))
            .env_clear()
            .envs(self.environment())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "t3 {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

struct Tui {
    child: Box<dyn portable_pty::Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    screen: Arc<Mutex<vt100::Parser>>,
    raw: Arc<Mutex<Vec<u8>>>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
}

impl Tui {
    fn start(server: &Server) -> Self {
        Self::start_with(server, &[])
    }
    fn start_with(server: &Server, arguments: &[&str]) -> Self {
        let size = PtySize {
            rows: 40,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pty = native_pty_system().openpty(size).unwrap();
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_tucci"));
        command.arg("--base-dir");
        command.arg(server.path("base"));
        command.arg("--t3-bin");
        command.arg(&server.t3);
        command.args(arguments);
        command.env_clear();
        for (key, value) in server.environment() {
            command.env(key, value);
        }
        let child = pty.slave.spawn_command(command).unwrap();
        let mut reader = pty.master.try_clone_reader().unwrap();
        let (rows, cols) = (40.try_into().unwrap(), 120.try_into().unwrap());
        let screen = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 0)));
        let raw = Arc::new(Mutex::new(Vec::new()));
        std::thread::spawn({
            let (screen, raw) = (screen.clone(), raw.clone());
            move || {
                let mut buffer = [0; 8192];
                while let Ok(count @ 1..) = reader.read(&mut buffer) {
                    raw.lock().unwrap().extend_from_slice(&buffer[..count]);
                    screen.lock().unwrap().process(&buffer[..count]);
                }
            }
        });
        Self {
            child,
            writer: pty.master.take_writer().unwrap(),
            screen,
            raw,
            _master: pty.master,
        }
    }
    fn keys(&mut self, keys: &str) -> &mut Self {
        self.writer.write_all(keys.as_bytes()).unwrap();
        self.writer.flush().unwrap();
        // A lone Esc must not merge with the next key into Alt+key.
        sleep(Duration::from_millis(60));
        self
    }
    fn contents(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }
    fn wait(&mut self, what: &str, ready: impl Fn(&str) -> bool) -> &mut Self {
        let deadline = Instant::now() + PATIENCE;
        while !ready(&self.contents()) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}:\n{}",
                self.contents()
            );
            sleep(Duration::from_millis(30));
        }
        self
    }
    fn see(&mut self, text: &str) -> &mut Self {
        self.wait(text, |screen| screen.contains(text))
    }
    fn gone(&mut self, text: &str) -> &mut Self {
        self.wait(&format!("{text:?} to go away"), |screen| {
            !screen.contains(text)
        })
    }
    /// Sends one message from normal mode and goes back to it.
    fn say(&mut self, text: &str) -> &mut Self {
        self.keys("i")
            .see("INSERÇÃO")
            .keys(text)
            .keys("\r")
            .keys("\x1b")
            .see("NORMAL")
    }
    fn exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "did not exit:\n{}",
                self.contents()
            );
            sleep(Duration::from_millis(50));
        }
    }
    fn restored(&self) {
        let raw = String::from_utf8_lossy(&self.raw.lock().unwrap()).into_owned();
        for (sequence, meaning) in [
            ("\x1b[?1049l", "alternate screen"),
            ("\x1b[?2004l", "bracketed paste"),
            ("\x1b[?25h", "cursor"),
        ] {
            assert!(raw.contains(sequence), "{meaning} was not restored");
        }
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

#[test]
#[ignore = "starts an isolated real T3 server"]
fn chats_approvals_and_questions() {
    let server = Server::start("chat");
    let mut tui = Tui::start(&server);
    tui.see("sandbox")
        .keys("n")
        .see("nova conversa em sandbox · fake-model · approval-required");
    tui.keys("olá mundo\r").see("eco: olá mundo").keys("\x1b");

    tui.say("aprovar").see("touch aprovado.txt").see("Aprovar");
    // Enter alone never answers; the second option is "Recusar".
    tui.keys("a\r")
        .see("escolha uma opção")
        .keys("jj\r")
        .see("decisao=decline");
    tui.say("aprovar outra vez")
        .see("[a: pedido pendente]")
        .keys("ak\r")
        .see("decisao=accept");

    tui.say("perguntar")
        .see("Qual cor?")
        .see("aguarda resposta")
        .keys("ajj\r")
        .see(r#"resposta={"cor": {"answers": ["Verde"]}}"#);
    tui.say("perguntar mais")
        .see("[a: pedido pendente]")
        .keys("ai")
        .see("resposta:")
        .keys("Roxo\r")
        .see(r#"["Roxo"]"#);

    tui.say("falhar").see("falha roteirizada");
    tui.say("escape").see("antesdepois fim");
    let raw = String::from_utf8_lossy(&tui.raw.lock().unwrap()).into_owned();
    assert!(
        !raw.contains("SEQUESTRADO"),
        "a message reached the terminal as an escape sequence"
    );

    // T3 delivers this answer whole, so until then only the status says that it is working.
    tui.say("lento")
        .see("trabalhando")
        .say("depois")
        .see("você (na fila)");
    tui.see("trabalhando devagar")
        .see("eco: depois")
        .gone("(na fila)");
    tui.keys("q");
    assert!(tui.exit().success());
    tui.restored();
    let shown = server.t3(&[
        "thread",
        "list",
        "--project",
        server.path("proj").to_str().unwrap(),
    ]);
    assert!(
        shown.contains("olá mundo"),
        "the thread must exist in T3 itself: {shown}"
    );
}

#[test]
#[ignore = "starts an isolated real T3 server"]
fn formats_markdown_in_the_users_terminal() {
    let server = Server::start("markdown");
    let mut tui = Tui::start(&server);
    tui.see("sandbox")
        .keys("n")
        .see("fake-model")
        .keys("formatar\r")
        .see("Entidade  inofensiva. <b>html</b>")
        .keys("\x1b");
    tui.see("Arquivo     │ Linhas │ Nota")
        .see("ui.rs       │    601 │ 🦀 ok");
    tui.keys("\x0b").keys("g").see("Resumo da mudança");
    let screen = tui.contents();
    for wanted in [
        "▌ \u{f007} você",
        "\u{eb08} agente",
        "CommonMark e a documentação, além de texto",
        "2. Mudar o código",
        "   ◦ item aninhado",
        "     ▪ mais fundo",
        "[✓] testes",
        "▎ Citação com ênfase em duas linhas",
        "▎ Aviso",
        "╭─ rust ─",
        r#"│     println!("olá, 世界");"#,
    ] {
        assert!(screen.contains(wanted), "missing {wanted}:\n{screen}");
    }
    tui.keys("q");
    assert!(tui.exit().success());
    tui.restored();
    let raw = String::from_utf8_lossy(&tui.raw.lock().unwrap()).into_owned();
    for unwanted in ["SEQUESTRADO", "example.com", "\x1b]"] {
        assert!(!raw.contains(unwanted), "{unwanted:?} reached the terminal");
    }
}

/// Chats that exist before the client connects, started like an agent or `t3 thread` does.
#[test]
#[ignore = "starts an isolated real T3 server"]
fn lists_finished_mcp_threads_that_already_existed() {
    let server = Server::start("existing");
    let project = server.path("proj").display().to_string();
    let start = |text: &str| {
        let model = ["--provider", "codex", "--model", "fake-model"];
        let id = server.t3(&[&["thread", "start", &project, text][..], &model].concat());
        let id = id.trim().to_string();
        assert!(id.starts_with("mcp:"), "{id}");
        id
    };
    let threads: Vec<_> = (1..=7).map(|n| start(&format!("partida {n}"))).collect();
    let list = || server.t3(&["thread", "list", "--project", &project]);
    let deadline = Instant::now() + PATIENCE;
    while list().matches("completed").count() < 7 {
        assert!(Instant::now() < deadline, "{}", list());
        sleep(Duration::from_millis(200));
    }
    server.t3(&["thread", "settle", &threads[0]]);
    assert_eq!(list().matches("mcp:").count(), 7, "{}", list());

    let mut tui = Tui::start(&server);
    tui.see("sandbox");
    // The server follows its first snapshot with one that only carries project metadata.
    sleep(Duration::from_secs(3));
    for n in 1..=7 {
        tui.see(&format!("partida {n}"));
    }
    tui.see("├ ").see("└ \u{f058} partida 1");
    tui.keys("h").see("\u{f07b} sandbox (7)").gone("partida 1");
    // T3 puts a note before messages sent through its tools, so the echo starts with that.
    tui.keys("ll\r").see("╭ partida 7 ─").see("eco: [T3 Code");
    tui.keys("\x08").keys("G\r").see("╭ partida 1 ─");
    // Once read, nothing outranks its being settled.
    tui.see("encerrada");
    tui.keys("q");
    assert!(tui.exit().success());
}

#[test]
#[ignore = "starts an isolated real T3 server"]
fn terminal_keys_lifecycle_and_clean_exit() {
    let server = Server::start("term");
    let mut tui = Tui::start(&server);
    tui.see("sandbox")
        .keys("n")
        .see("fake-model")
        .keys("olá\r")
        .see("eco: olá")
        .keys("\x1b\x14")
        .see("TERMINAL")
        .see("$ ");
    tui.keys("echo $((6*7))-$PWD\r")
        .see(&format!("42-{}", server.path("proj").display()));
    // Ctrl+H deletes, Ctrl+K cuts the line, Ctrl+L clears: the shell gets them, not the panes.
    tui.keys("echo abX\x08c\r")
        .see("│abc ")
        .keys("lixo\x01\x0b\x0c")
        .gone("42-");
    tui.keys("sleep 300\r")
        .keys("\x03")
        .keys("echo vivo-$?\r")
        .see("vivo-130");
    tui.keys("cat\r")
        .keys("eco do cat\r")
        .see("eco do cat")
        .keys("\x04")
        .keys("echo fim-$?\r")
        .see("fim-0");
    tui.see("╭ \u{f120} terminal ─");
    let size = stty_size(&tui);
    tui.keys("stty size\r").see(&size);
    tui.keys("printf '\\033]0;SEQUESTRADO\\007'\r");
    // Ctrl+] gives the keyboard back; the shell lives on while hidden.
    tui.keys("export SEGREDO=guardado\r")
        .keys("\x1d")
        .see("NORMAL")
        .keys("\x14")
        .gone("terminal ─");
    tui.keys("\x14")
        .keys("echo $SEGREDO-ok\r")
        .see("guardado-ok");
    tui.keys("exit\r")
        .see("processo terminou")
        .see("NORMAL")
        .keys("i")
        .see("TERMINAL")
        .see("$ ");
    let pid_file = server.path("pid");
    tui.keys(&format!("echo $$ > {}\r", pid_file.display()));
    let deadline = Instant::now() + PATIENCE;
    while fs::read_to_string(&pid_file)
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(50));
    }
    let shell = format!("/proc/{}", fs::read_to_string(&pid_file).unwrap().trim());
    assert!(Path::new(&shell).exists());
    assert!(
        server
            .t3(&["auth", "session", "list"])
            .contains("tucci-codes-cli")
    );

    tui.keys("\x1d").see("NORMAL").keys("q");
    assert!(tui.exit().success());
    tui.restored();
    assert!(!Path::new(&shell).exists(), "the shell outlived the client");
    assert!(
        !server
            .t3(&["auth", "session", "list"])
            .contains("tucci-codes-cli"),
        "the token outlived the client"
    );
    let raw = String::from_utf8_lossy(&tui.raw.lock().unwrap()).into_owned();
    assert!(
        !raw.contains("\x1b]0;"),
        "terminal output set the outer title"
    );
}

#[test]
#[ignore = "starts an isolated real T3 server"]
fn works_without_a_nerd_font() {
    let server = Server::start("unicode");
    let mut tui = Tui::start_with(&server, &["--icons", "unicode"]);
    tui.see("▾ sandbox")
        .keys("n")
        .see("╭ nova conversa em sandbox")
        .keys("olá\r")
        .see("▌ você")
        .see("◆ agente")
        .see("eco: olá")
        .keys("\x1b\x14")
        .see("╭ terminal ─")
        .see("$ ");
    let private = |c: char| ('\u{e000}'..='\u{f8ff}').contains(&c);
    let screen = tui.contents();
    assert!(!screen.contains(private), "{screen}");
    // A prompt with its own icons is the user's business.
    tui.keys("printf '\\ue0b0 prompt\\n'\r")
        .see("\u{e0b0} prompt");
    tui.keys("\x1d").see("NORMAL").keys("q");
    assert!(tui.exit().success());
    tui.restored();
}

/// The size the shell should see: the inside of the pane, read off the drawn border.
fn stty_size(tui: &Tui) -> String {
    let contents = tui.contents();
    let lines: Vec<_> = contents.lines().collect();
    let top = lines
        .iter()
        .rposition(|line| line.contains("terminal ─"))
        .expect("terminal pane");
    let bottom = lines.iter().rposition(|line| line.contains('╯')).unwrap();
    let border = lines[top].rsplit('╭').next().unwrap();
    format!("{} {}", bottom - top - 1, border.chars().count() - 1)
}

#[test]
#[ignore = "starts an isolated real T3 server"]
fn reconnects_after_a_restart_and_obeys_sigterm() {
    let mut server = Server::start("restart");
    let mut tui = Tui::start(&server);
    tui.see("sandbox")
        .keys("n")
        .see("fake-model")
        .keys("antes\r")
        .see("eco: antes")
        .keys("\x1b");
    server.stop();
    tui.see("reconectando");
    tui.keys("irascunho\r")
        .see("a mensagem continua aqui")
        .see("rascunho");
    server.boot();
    tui.gone("reconectando").keys("\r").see("eco: rascunho");

    let pid = tui.child.process_id().unwrap().to_string();
    assert!(Command::new("kill").arg(pid).status().unwrap().success());
    tui.exit();
    tui.restored();
    assert!(
        !server
            .t3(&["auth", "session", "list"])
            .contains("tucci-codes-cli")
    );
}

#[test]
#[ignore = "starts an isolated real T3 server"]
fn explains_a_missing_server_without_touching_the_screen() {
    let mut server = Server::start("missing");
    server.stop();
    fs::remove_file(server.path("base/userdata/server-runtime.json")).ok();
    let mut tui = Tui::start(&server);
    assert!(!tui.exit().success());
    tui.see("t3 serve");
    assert!(!String::from_utf8_lossy(&tui.raw.lock().unwrap()).contains("\x1b[?1049h"));
}
