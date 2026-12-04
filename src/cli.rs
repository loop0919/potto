//! potto コマンド。main.rs が `main` を呼ぶ。引数は clap で読むが、説明と引数の誤りの文言は
//! すべて msg.rs のもの（clap の英語の文言は出さない）。
//!
//! - 終了コード：コンパイルエラーは 1（診断を標準エラーに出す）、内部エラー（g++ の失敗と、
//!   potto のパニック）は 2、g++ が見つからないとき・ファイルを読み書きできないとき・引数の誤りは
//!   1、`run` はプログラムの終了コード（Unix では exec でプログラムに置き換わるので、シグナルで
//!   終わればシェルには 128 + シグナルの番号に見える）。
//! - 警告は標準エラーに出して続ける。
//! - 診断にはコマンドに書いたパスを出す。生成する C++ にはファイル名だけを入れる（提出用の C++ に
//!   手元のディレクトリ名を残さないため。実行時エラーの `{file}` もファイル名だけになる）。

use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use clap::error::{ContextKind, ContextValue, ErrorKind as ClapErrorKind};
use clap::{ArgAction, Parser, Subcommand};

use crate::cache::{self, Cache};
use crate::codegen::Mode;
use crate::diag::{Diagnostic, render_all};
use crate::driver::{self, compile_program, submission};
use crate::msg;
use crate::source::SourceFile;

#[derive(Parser)]
#[command(
    name = "potto",
    version,
    about = msg::help_about(),
    override_usage = msg::usage_top(),
    help_template = msg::help_template_top(),
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true
)]
struct Args {
    #[command(subcommand)]
    command: Cmd,
    #[arg(short = 'h', long = "help", global = true, action = ArgAction::Help, help = msg::help_help())]
    help: Option<bool>,
    #[arg(short = 'V', long = "version", action = ArgAction::Version, help = msg::help_version())]
    version: Option<bool>,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(
        about = msg::help_run(),
        override_usage = msg::usage_run(),
        help_template = msg::help_template_sub()
    )]
    Run {
        #[arg(value_name = msg::value_file(), help = msg::help_file())]
        file: PathBuf,
    },
    #[command(
        about = msg::help_build(),
        override_usage = msg::usage_build(),
        help_template = msg::help_template_sub()
    )]
    Build {
        #[arg(value_name = msg::value_file(), help = msg::help_file())]
        file: PathBuf,
        #[arg(short = 'o', value_name = msg::value_out(), help = msg::help_out())]
        out: Option<PathBuf>,
    },
    #[command(
        about = msg::help_check(),
        override_usage = msg::usage_check(),
        help_template = msg::help_template_sub()
    )]
    Check {
        #[arg(value_name = msg::value_file(), help = msg::help_file())]
        file: PathBuf,
    },
}

/// コマンドの仕事（字句解析から C++ の生成と、構文木を捨てるところまで）をするスレッドの
/// スタックの大きさ。構文解析・型検査・生成と構文木を捨てる処理は式の深さだけ再帰するので、
/// とても長い式（`1+1+…+1` が何万個）でもあふれないように大きくする。使わない分のメモリは
/// 確保されない。
const STACK_SIZE: usize = 256 << 20;

/// potto コマンドの入り口。`args` はプログラム名から始まる引数。終了コードを返す。
/// 仕事はスタックの大きいスレッドでする（`run` はそのスレッドから exec する）。
/// どこかでパニックしたら（potto の不具合）、日本語の内部エラーを出して 2 で終わる。
pub fn main(args: Vec<OsString>) -> u8 {
    std::panic::set_hook(Box::new(|info| {
        // 文言は1行にまとめる（assert_eq! などは複数行になる）。
        let message = info.payload_as_str().unwrap_or_default();
        let message = message.lines().map(str::trim).collect::<Vec<_>>().join(" ");
        let at = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
        eprintln!("{}", msg::internal_panic(&message, at.as_deref()));
    }));
    let work = || std::panic::catch_unwind(|| command(&args)).unwrap_or(2);
    std::thread::scope(|s| {
        match std::thread::Builder::new()
            .stack_size(STACK_SIZE)
            .spawn_scoped(s, work)
        {
            Ok(worker) => worker.join().unwrap_or(2),
            // スレッドを作れなければ、このスレッドでする。
            Err(_) => work(),
        }
    })
}

fn command(args: &[OsString]) -> u8 {
    let parsed = match Args::try_parse_from(args) {
        Ok(parsed) => parsed,
        Err(e) => return arg_error(&e, args),
    };
    finish(match parsed.command {
        Cmd::Run { file } => run(&file),
        Cmd::Build { file, out } => build(&file, out.as_deref()),
        Cmd::Check { file } => check(&file),
    })
}

/// clap が引数を読めなかったとき。`--help` と `--version` は標準出力に出して 0。
/// ほかは日本語の文言と使い方の1行を標準エラーに出して 1。
fn arg_error(e: &clap::Error, args: &[OsString]) -> u8 {
    let context = |kind| match e.get(kind) {
        Some(ContextValue::String(s)) => s.clone(),
        Some(ContextValue::Strings(v)) => v.join(" "),
        _ => String::new(),
    };
    let message = match e.kind() {
        ClapErrorKind::DisplayHelp | ClapErrorKind::DisplayVersion => {
            let _ = e.print();
            return 0;
        }
        ClapErrorKind::MissingSubcommand
        | ClapErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => msg::arg_missing_command(),
        ClapErrorKind::InvalidSubcommand => {
            msg::arg_unknown_command(&context(ContextKind::InvalidSubcommand))
        }
        ClapErrorKind::MissingRequiredArgument => {
            msg::arg_missing(&context(ContextKind::InvalidArg))
        }
        ClapErrorKind::UnknownArgument => msg::arg_unknown(&context(ContextKind::InvalidArg)),
        ClapErrorKind::InvalidValue if context(ContextKind::InvalidValue).is_empty() => {
            msg::arg_no_value(&context(ContextKind::InvalidArg))
        }
        _ => msg::arg_invalid(),
    };
    let usage = match args.get(1).and_then(|a| a.to_str()) {
        Some("run") => msg::usage_run(),
        Some("build") => msg::usage_build(),
        Some("check") => msg::usage_check(),
        _ => msg::usage_top(),
    };
    eprintln!("{message}\n{}", msg::usage_line(&usage));
    1
}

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

/// `potto check`：診断だけを出す。エラーがあれば 1。
fn check(file: &Path) -> Result<u8, Exit> {
    let src = load(file)?;
    compiled(compile_program(&src.code, Mode::Run), &src)?;
    Ok(0)
}

/// `potto build`：提出用の C++ を `out`（なければ標準出力）に書く。
fn build(file: &Path, out: Option<&Path>) -> Result<u8, Exit> {
    let src = load(file)?;
    if let Some(path) = out
        && same_file(file, path)
    {
        return Err(Exit::fail(
            1,
            msg::out_is_source(&path.display().to_string()),
        ));
    }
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
            match stdout
                .write_all(cpp.as_bytes())
                .and_then(|()| stdout.flush())
            {
                Ok(()) => {}
                // `potto build x.pto | head` のように、読む側が先に終わった。黙って終わる。
                Err(e) if e.kind() == ErrorKind::BrokenPipe => {}
                Err(e) => {
                    return Err(Exit::fail(1, msg::cannot_write_stdout(&msg::io_error(&e))));
                }
            }
        }
    }
    Ok(0)
}

/// 2つのパスが同じファイルを指すか（シンボリックリンクやハードリンクも含む）。どちらかが
/// なければ false。
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
    }
}

/// `potto run`：コンパイルして（キャッシュにあれば使って）、標準入出力をそのまま通して実行する。
fn run(file: &Path) -> Result<u8, Exit> {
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
    start(&exe)
}

/// プログラムを動かす。標準入出力はそのまま渡す（インタラクティブ問題のため、集めずに通す）。
/// Unix では exec で potto をプログラムに置き換える。potto だけにシグナルが送られても、
/// プログラムが残らないようにするため。戻ってくるのは exec に失敗したときだけ。
#[cfg(unix)]
fn start(exe: &Path) -> Result<u8, Exit> {
    use std::os::unix::process::CommandExt;
    let error = Command::new(exe).exec();
    Err(cannot_run(exe, &error))
}

#[cfg(not(unix))]
fn start(exe: &Path) -> Result<u8, Exit> {
    let status = Command::new(exe)
        .status()
        .map_err(|e| cannot_run(exe, &e))?;
    Ok(u8::try_from(driver::exit_code(&status)).unwrap_or(1))
}

fn cannot_run(exe: &Path, error: &std::io::Error) -> Exit {
    Exit::fail(
        1,
        msg::cannot_run(&exe.display().to_string(), &msg::io_error(error)),
    )
}

fn env_is_one(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| v == "1")
}
