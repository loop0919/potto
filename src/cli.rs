//! potto コマンドの動き。main.rs が引数を読んで、ここを呼ぶ。どの関数も終了コードを返す。
//!
//! - 終了コード：コンパイルエラーは 1（診断を標準エラーに出す）、内部エラー（g++ の失敗）は 2、
//!   g++ が見つからないとき・ファイルを読み書きできないときは 1、`run` はプログラムの終了コード
//!   （シグナルで終わったら 128 + シグナルの番号）。
//! - 警告は標準エラーに出して続ける。
//! - 診断にはコマンドに書いたパスを出す。生成する C++ にはファイル名だけを入れる（提出用の C++ に
//!   手元のディレクトリ名を残さないため。実行時エラーの `{file}` もファイル名だけになる）。

use std::io::Write;
use std::path::Path;
use std::process::Command;

use crate::cache::{self, Cache};
use crate::codegen::Mode;
use crate::diag::{Diagnostic, render_all};
use crate::driver::{self, compile_program, submission};
use crate::msg;
use crate::source::SourceFile;

/// 途中で終わるとき。message が None なら、知らせることはもう出してある（診断）。
struct Exit {
    code: u8,
    message: Option<String>,
}

impl Exit {
    fn fail(code: u8, message: String) -> Exit {
        Exit {
            code,
            message: Some(message),
        }
    }
}

fn finish(result: Result<u8, Exit>) -> u8 {
    match result {
        Ok(code) => code,
        Err(exit) => {
            if let Some(m) = exit.message {
                eprintln!("{m}");
            }
            exit.code
        }
    }
}

/// `potto run`：コンパイルして（キャッシュにあれば使って）、標準入出力をそのまま通して実行する。
pub fn run(file: &Path) -> u8 {
    finish(run_inner(file))
}

/// `potto build`：提出用の C++ を `out`（なければ標準出力）に書く。
pub fn build(file: &Path, out: Option<&Path>) -> u8 {
    finish(build_inner(file, out))
}

/// `potto check`：診断だけを出す。エラーがあれば 1。
pub fn check(file: &Path) -> u8 {
    finish(check_inner(file))
}

/// 読み込んだソース。`code` は C++ を作る用（名前はファイル名だけ）、`shown` は診断を出す用
/// （名前はコマンドに書いたパス）。中身は同じ。
struct Source {
    code: SourceFile,
    shown: SourceFile,
}

fn load(file: &Path) -> Result<Source, Exit> {
    let shown = file.display().to_string();
    let fail = |reason: String| Exit::fail(1, msg::cannot_read(&shown, &reason));
    let bytes = std::fs::read(file).map_err(|e| fail(msg::io_error(&e)))?;
    let text = String::from_utf8(bytes).map_err(|_| fail(msg::not_utf8()))?;
    let name = file
        .file_name()
        .map_or_else(|| shown.clone(), |n| n.to_string_lossy().into_owned());
    Ok(Source {
        code: SourceFile::new(&name, &text),
        shown: SourceFile::new(&shown, &text),
    })
}

/// コンパイルの結果。診断を標準エラーに出し、エラーなら終わる（終了コード 1）。
fn compiled<T>(
    result: Result<(T, Vec<Diagnostic>), Vec<Diagnostic>>,
    src: &Source,
) -> Result<T, Exit> {
    let (value, diags) = match result {
        Ok((value, warnings)) => (Some(value), warnings),
        Err(diags) => (None, diags),
    };
    if !diags.is_empty() {
        eprint!("{}", render_all(&diags, &src.shown));
    }
    value.ok_or(Exit {
        code: 1,
        message: None,
    })
}

fn check_inner(file: &Path) -> Result<u8, Exit> {
    let src = load(file)?;
    compiled(compile_program(&src.code, Mode::Run), &src)?;
    Ok(0)
}

fn build_inner(file: &Path, out: Option<&Path>) -> Result<u8, Exit> {
    let src = load(file)?;
    let cpp = compiled(submission(&src.code), &src)?;
    match out {
        Some(path) => std::fs::write(path, &cpp).map_err(|e| {
            Exit::fail(
                1,
                msg::cannot_write(&path.display().to_string(), &msg::io_error(&e)),
            )
        })?,
        None => {
            let mut stdout = std::io::stdout().lock();
            stdout
                .write_all(cpp.as_bytes())
                .and_then(|()| stdout.flush())
                .map_err(|e| Exit::fail(1, msg::cannot_write_stdout(&msg::io_error(&e))))?;
        }
    }
    Ok(0)
}

fn run_inner(file: &Path) -> Result<u8, Exit> {
    let src = load(file)?;
    let mut program = compiled(compile_program(&src.code, Mode::Run), &src)?;
    // テスト専用：g++ が失敗したとき（内部エラー）の動きを確かめるために、C++ を壊す。
    if env_is_one("POTTO_TEST_BREAK_CPP") {
        program.push_str("\n#error potto-test\n");
    }
    let root = cache::root().ok_or_else(|| Exit::fail(1, msg::no_cache_dir()))?;
    let exe = Cache::new(root)
        .executable(
            &program,
            &driver::cxx(),
            driver::run_opt(),
            !env_is_one("POTTO_NO_BIN_CACHE"),
        )
        .map_err(|e| match e {
            cache::Error::NoCompiler => Exit::fail(1, msg::gxx_not_found()),
            cache::Error::CxxFailed { cpp, log } => Exit::fail(
                2,
                msg::internal_error(&cpp.display().to_string(), &log.display().to_string()),
            ),
            cache::Error::Io { path, error } => Exit::fail(
                1,
                msg::cannot_write(&path.display().to_string(), &msg::io_error(&error)),
            ),
        })?;
    // 標準入出力はそのまま渡す（インタラクティブ問題のため、集めずに通す）。
    let status = Command::new(&exe).status().map_err(|e| {
        Exit::fail(
            1,
            msg::cannot_run(&exe.display().to_string(), &msg::io_error(&e)),
        )
    })?;
    Ok(u8::try_from(driver::exit_code(&status)).unwrap_or(1))
}

fn env_is_one(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| v == "1")
}
