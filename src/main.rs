use std::io::{IsTerminal, stdin, stdout};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use tucci::auth::{Local, default_base_dir};
use tucci::icons::Icons;
use tucci::runtime::{Options, run};

/// Cliente de terminal não oficial para o T3 Code.
#[derive(Parser)]
#[command(name = "tucci", version)]
struct Args {
    /// Pasta de dados do T3 [padrão: $T3CODE_HOME ou ~/.t3]
    #[arg(long, value_name = "PASTA")]
    base_dir: Option<PathBuf>,
    /// Executável oficial `t3`, usado para emitir e revogar a sessão
    #[arg(long, value_name = "ARQUIVO", default_value = "t3")]
    t3_bin: PathBuf,
    /// Permissões das conversas criadas aqui
    #[arg(long, value_enum, default_value = "approval-required")]
    runtime_mode: RuntimeMode,
    /// Símbolos da interface
    #[arg(
        long,
        value_name = "CONJUNTO",
        value_enum,
        env = "TUCCI_ICONS",
        default_value_t
    )]
    icons: Icons,
}

/// T3's own names. Nothing above `approval-required` is ever chosen for the user.
#[derive(Clone, Copy, ValueEnum)]
enum RuntimeMode {
    ApprovalRequired,
    AutoAcceptEdits,
    Auto,
    FullAccess,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    if !stdin().is_terminal() || !stdout().is_terminal() {
        eprintln!("tucci: precisa de um terminal interativo");
        return ExitCode::FAILURE;
    }
    let Some(base_dir) = args.base_dir.or_else(default_base_dir) else {
        eprintln!("tucci: HOME não está definido; use --base-dir");
        return ExitCode::FAILURE;
    };
    let mode = args
        .runtime_mode
        .to_possible_value()
        .expect("no mode is hidden");
    let options = Options {
        local: Local {
            base_dir,
            t3_bin: args.t3_bin,
        },
        token: std::env::var("TUCCI_T3_TOKEN")
            .ok()
            .filter(|token| !token.is_empty()),
        runtime_mode: mode.get_name().into(),
        icons: args.icons,
    };
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!(
                "tucci: {}",
                tucci::sanitize::clean_line(&format!("{error:#}"))
            );
            ExitCode::FAILURE
        }
    }
}
