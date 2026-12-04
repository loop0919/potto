//! potto コマンドの入り口。引数を読んで、cli.rs を呼ぶ。

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use potto::{cli, msg};

#[derive(Parser)]
#[command(name = "potto", version, about = msg::help_about())]
struct Args {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(about = msg::help_run())]
    Run {
        #[arg(help = msg::help_file())]
        file: PathBuf,
    },
    #[command(about = msg::help_build())]
    Build {
        #[arg(help = msg::help_file())]
        file: PathBuf,
        #[arg(short = 'o', value_name = "OUT", help = msg::help_out())]
        out: Option<PathBuf>,
    },
    #[command(about = msg::help_check())]
    Check {
        #[arg(help = msg::help_file())]
        file: PathBuf,
    },
}

fn main() -> ExitCode {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(e) => {
            let _ = e.print();
            // 引数の誤りは 1（2 は内部エラーに使う）。--help と --version は 0。
            return ExitCode::from(u8::from(e.use_stderr()));
        }
    };
    ExitCode::from(match args.command {
        Cmd::Run { file } => cli::run(&file),
        Cmd::Build { file, out } => cli::build(&file, out.as_deref()),
        Cmd::Check { file } => cli::check(&file),
    })
}
