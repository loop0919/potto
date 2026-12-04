//! ソースから C++ を作るまでの流れと、ランタイムの埋め込み。
//!
//! - `compile_program`：字句解析・構文解析 → 名前解決・型検査 → C++ の生成。構文のエラーが
//!   あれば、そこで止める（Python の SyntaxError と同じく、型の誤りは見ない）。
//! - `submission`：提出用の1ファイル（`#define POTTO_CHECKED 0`、ランタイム、プログラム）。
//! - `run_capture`：テスト用。キャッシュを使わずに一時ディレクトリで g++ を呼び、実行する。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, anyhow, bail};

use crate::codegen::{Mode, generate};
use crate::diag::{Diagnostic, has_errors, render_all};
use crate::msg;
use crate::sema::check;
use crate::source::{SourceFile, Span};
use crate::syntax::parser::parse;

/// ランタイムのファイル。`potto.hpp` と、それが読み込む部品を読み込む順に。
pub const RUNTIME_FILES: &[(&str, &str)] = &[
    ("potto.hpp", include_str!("../runtime/potto.hpp")),
    ("core.hpp", include_str!("../runtime/core.hpp")),
    ("int.hpp", include_str!("../runtime/int.hpp")),
    ("float.hpp", include_str!("../runtime/float.hpp")),
    ("str.hpp", include_str!("../runtime/str.hpp")),
    ("io.hpp", include_str!("../runtime/io.hpp")),
    ("print.hpp", include_str!("../runtime/print.hpp")),
    ("main.hpp", include_str!("../runtime/main.hpp")),
];

/// `potto run` で生成した C++ をコンパイルするフラグ（`-I` は別に足す）。
pub const RUN_FLAGS: &[&str] = &["-std=gnu++23", "-O1", "-pthread", "-DPOTTO_CHECKED=1"];

/// potto.hpp 以外の部品を順につなぐ。`#pragma once` と `#include "..."` の行は除く。
pub fn runtime_amalgamated() -> String {
    let mut out = String::new();
    for (name, text) in RUNTIME_FILES {
        if *name == "potto.hpp" {
            continue;
        }
        for line in text.lines() {
            let t = line.trim();
            if t == "#pragma once" || t.starts_with("#include \"") {
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// プログラム部分の C++ と警告。エラーがあれば、エラーを含む診断すべて。
pub fn compile_program(
    src: &SourceFile,
    mode: Mode,
) -> Result<(String, Vec<Diagnostic>), Vec<Diagnostic>> {
    let (module, mut diags) = parse(src);
    if has_errors(&diags) {
        return Err(diags);
    }
    let (checked, more) = check(&module, src);
    diags.extend(more);
    if has_errors(&diags) {
        return Err(diags);
    }
    let Some(checked) = checked else {
        diags.push(Diagnostic::error(
            msg::internal_no_diagnostic(),
            Span::default(),
        ));
        return Err(diags);
    };
    Ok((generate(&module, &checked, src, mode), diags))
}

/// 提出用の C++（先頭のコメントは CLI が付ける）。
pub fn submission(src: &SourceFile) -> Result<(String, Vec<Diagnostic>), Vec<Diagnostic>> {
    let (program, warnings) = compile_program(src, Mode::Build)?;
    let out = format!(
        "#define POTTO_CHECKED 0\n{}{program}",
        runtime_amalgamated()
    );
    Ok((out, warnings))
}

pub struct RunOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: i32,
}

/// 一時ディレクトリ。消し忘れないように、drop で消す。
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> anyhow::Result<TempDir> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("potto-run-{}-{nanos}-{n}", std::process::id()));
        std::fs::create_dir_all(&path)
            .with_context(|| format!("{} を作れません", path.display()))?;
        Ok(TempDir(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `potto run` と同じ C++ を、キャッシュなしでコンパイルして実行する（テスト用）。
/// 標準入力に `stdin` を渡し、標準出力・標準エラー・終了コードを返す。
/// g++ は `$POTTO_CXX`、なければ `g++`。
pub fn run_capture(src: &SourceFile, stdin: &[u8]) -> anyhow::Result<RunOutput> {
    let (program, _) =
        compile_program(src, Mode::Run).map_err(|ds| anyhow!("{}", render_all(&ds, src)))?;
    let dir = TempDir::new()?;
    for (name, text) in RUNTIME_FILES {
        std::fs::write(dir.0.join(name), text)?;
    }
    let main = dir.0.join("main.cpp");
    let exe = dir.0.join("main");
    std::fs::write(&main, program)?;
    let cxx = std::env::var("POTTO_CXX").unwrap_or_else(|_| "g++".to_string());
    let out = Command::new(&cxx)
        .args(RUN_FLAGS)
        .arg(format!("-I{}", dir.0.display()))
        .arg(&main)
        .arg("-o")
        .arg(&exe)
        .output()
        .with_context(|| format!("{cxx} を起動できません"))?;
    if !out.status.success() {
        bail!(
            "g++ が失敗しました:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("{} を起動できません", exe.display()))?;
    let mut pipe = child.stdin.take().context("標準入力のパイプがありません")?;
    let data = stdin.to_vec();
    // プログラムが入力を読み切らずに終わることもあるので、書き込みの失敗は無視する。
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(&data);
    });
    let out = child.wait_with_output()?;
    let _ = writer.join();
    Ok(RunOutput {
        stdout: out.stdout,
        stderr: out.stderr,
        code: exit_code(&out.status),
    })
}

/// シグナルで終わったときは 128 + シグナルの番号（シェルと同じ）。
fn exit_code(status: &std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }
    status.code().unwrap_or(-1)
}
