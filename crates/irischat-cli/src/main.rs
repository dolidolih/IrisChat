use clap::Parser;
use irischat_core::cli::{self, Cli};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut cli = Cli::parse();

    if std::env::var_os("RUST_LOG").is_some() {
        tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .init();
    }

    let Some(command) = cli.command.take() else {
        eprintln!("서브커맨드를 지정해 주세요. 예: irischat-cli status / irischat-cli rooms / irischat-cli --help");
        return ExitCode::FAILURE;
    };

    match cli::run(cli, command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
