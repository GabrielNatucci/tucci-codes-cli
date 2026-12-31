//! Finds the running T3 server and borrows a short-lived, narrowly scoped session from it.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use serde_json::Value;
use tokio::process::Command;
use tokio::time::timeout;

/// Only what the interface uses. Notably no settings, provider or access management.
const SCOPES: [&str; 4] = [
    "orchestration:read",
    "orchestration:operate",
    "terminal:read",
    "terminal:operate",
];
const LABEL: &str = "tucci-codes-cli";
const T3_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug)]
pub struct Local {
    pub base_dir: PathBuf,
    pub t3_bin: PathBuf,
}

pub struct Session {
    pub token: String,
    /// Absent for a token the user supplied, which is theirs to revoke.
    id: Option<String>,
}

impl Local {
    /// The address the server wrote down when it started.
    pub fn origin(&self) -> anyhow::Result<String> {
        let path = self.base_dir.join("userdata/server-runtime.json");
        let help = "inicie o T3 com `t3 serve` (ou indique outra pasta com --base-dir)";
        let state = std::fs::read_to_string(&path)
            .map_err(|_| anyhow!("nenhum servidor T3 em {}: {help}", self.base_dir.display()))?;
        let state: Value = serde_json::from_str(&state)
            .with_context(|| format!("{} está corrompido", path.display()))?;
        let origin = state["origin"].as_str();
        Ok(origin
            .ok_or_else(|| anyhow!("{} não informa o endereço", path.display()))?
            .into())
    }

    /// Asks the official CLI for a session. The token stays in this process's memory.
    pub async fn issue(&self) -> anyhow::Result<Session> {
        let mut args = vec![
            "auth", "session", "issue", "--json", "--ttl", "12h", "--label", LABEL,
        ];
        for scope in SCOPES {
            args.extend(["--scope", scope]);
        }
        let issued: Value = serde_json::from_str(&self.t3(&args).await?)
            .map_err(|_| anyhow!("`t3 auth session issue` devolveu uma resposta inesperada"))?;
        match (issued["token"].as_str(), issued["sessionId"].as_str()) {
            (Some(token), Some(id)) => Ok(Session {
                token: token.into(),
                id: Some(id.into()),
            }),
            _ => bail!("`t3 auth session issue` não devolveu um token"),
        }
    }

    pub async fn revoke(&self, session: &Session) -> anyhow::Result<()> {
        if let Some(id) = &session.id {
            self.t3(&["auth", "session", "revoke", id]).await?;
        }
        Ok(())
    }

    async fn t3(&self, args: &[&str]) -> anyhow::Result<String> {
        let mut command = Command::new(&self.t3_bin);
        command.args(args).arg("--base-dir").arg(&self.base_dir);
        command.stdin(Stdio::null()).kill_on_drop(true);
        let output = timeout(T3_TIMEOUT, command.output())
            .await
            .map_err(|_| anyhow!("`t3 {}` não terminou a tempo", args[..3].join(" ")))?
            .with_context(|| format!("não foi possível executar {}", self.t3_bin.display()))?;
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            let error = crate::sanitize::clean_line(error.trim());
            bail!("`t3 {}` falhou: {error}", args[..3].join(" "));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Session {
    pub fn supplied(token: String) -> Self {
        Self { token, id: None }
    }

    /// Whether this client issued the token, and so may replace it.
    pub fn is_ours(&self) -> bool {
        self.id.is_some()
    }
}

/// `T3CODE_HOME`, or `~/.t3`, as in the official CLI.
pub fn default_base_dir() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    set("T3CODE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&set("HOME")?).join(".t3")))
}
