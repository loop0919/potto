//! potto コマンドの入り口。引数の読み取りと各コマンドは cli.rs にある。

use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(potto::cli::main(std::env::args_os().collect()))
}
