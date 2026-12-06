//! ソースから C++ を作るまでの流れと、ランタイムの埋め込み。
//!
//! - `compile_program`：字句解析・構文解析 → 名前解決・型検査 → C++ の生成。構文のエラーが
//!   あれば、そこで止める（Python の SyntaxError と同じく、型の誤りは見ない）。
//! - `submission`：提出用の1ファイル（先頭のコメント、`#define POTTO_CHECKED 0`、ランタイム、
//!   プログラム）。
//! - `run_flags`・`run_opt`・`cxx`：`potto run` の g++ とフラグ（cache.rs と `run_capture` が使う）。
//! - `run_capture`：テスト用。キャッシュを使わずに一時ディレクトリで g++ を呼び、実行する。
//! - `run_process`：プログラムに標準入力を渡して動かし、出力を集める（時間の上限つき）。

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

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
    ("object.hpp", include_str!("../runtime/object.hpp")),
    ("list.hpp", include_str!("../runtime/list.hpp")),
    ("dict.hpp", include_str!("../runtime/dict.hpp")),
    ("iter.hpp", include_str!("../runtime/iter.hpp")),
    ("io.hpp", include_str!("../runtime/io.hpp")),
    ("print.hpp", include_str!("../runtime/print.hpp")),
    ("format.hpp", include_str!("../runtime/format.hpp")),
    ("main.hpp", include_str!("../runtime/main.hpp")),
];

/// `potto run` の既定の最適化の段（`-O0`）。docs/measurements.md の測定で決めた。
pub const DEFAULT_RUN_OPT: u8 = 0;

/// `potto run` で生成した C++ をコンパイルするフラグ（`-I` は別に足す）。事前コンパイルする
/// ヘッダーも、同じフラグでコンパイルする。
///
/// `-ffp-contract=off`：core.hpp の `#pragma GCC optimize("fp-contract=off")` は、事前コンパイルした
/// ヘッダーを読み込むと、そのあとのプログラムの部分には効かなくなる（g++ 15.2 で確かめた）。
/// `a * b + c` を FMA にまとめないように（Python と同じ値になるように）、フラグでも指定する。
pub fn run_flags(opt: u8) -> Vec<String> {
    [
        "-std=gnu++23",
        &format!("-O{opt}"),
        "-pthread",
        "-ffp-contract=off",
        "-DPOTTO_CHECKED=1",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// 最適化の段。環境変数 `POTTO_RUN_OPT`（`0`〜`2`）で上書きできる（測定用）。ほかの値は無視する。
pub fn run_opt() -> u8 {
    match std::env::var("POTTO_RUN_OPT").as_deref() {
        Ok("0") => 0,
        Ok("1") => 1,
        Ok("2") => 2,
        _ => DEFAULT_RUN_OPT,
    }
}

/// g++ のコマンド。環境変数 `POTTO_CXX`、なければ `g++`。
pub fn cxx() -> String {
    std::env::var("POTTO_CXX")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "g++".to_string())
}

/// potto.hpp 以外の部品を順につなぐ。`#pragma once` と `#include "..."` の行は除き、コメントを消す
/// （`strip_comments`。提出の長さを AtCoder の上限から遠ざける）。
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
    strip_comments(&out)
}

/// C++ から `//` のコメントを消す。コメントだけの行は行ごと、行末のコメントは前の空白ごと消し、
/// 元の空行は残す。文字列 "…" と文字 '…' の中は消さない。ランタイムが使わない書き方（`/* */`、
/// 前置きのある文字列や文字 `R"(…)"` `u8'a'`、桁区切り `1'000`、行末の `\`）は、消し方を誤らない
/// ように止める（ランタイムは埋め込みなので、テストの `runtime_has_no_comments` で見つかる）。
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        assert!(
            !line.trim_end().ends_with('\\'),
            "ランタイムの行末に \\ があります: {line}"
        );
        let code = code_part(line).trim_end();
        if code.is_empty() && !line.trim().is_empty() {
            continue;
        }
        out.push_str(code);
        out.push('\n');
    }
    out
}

/// 行のうち、`//` のコメントより前の部分。
fn code_part(line: &str) -> &str {
    let b = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match quote {
            Some(_) if c == b'\\' => i += 1,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'"' || c == b'\'' => {
                let prefixed = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
                assert!(
                    !prefixed,
                    "ランタイムに前置きのある文字列か桁区切りがあります: {line}"
                );
                quote = Some(c);
            }
            None if b[i..].starts_with(b"//") => return &line[..i],
            None => assert!(
                !b[i..].starts_with(b"/*"),
                "ランタイムに /* */ のコメントがあります: {line}"
            ),
        }
        i += 1;
    }
    assert!(
        quote.is_none(),
        "ランタイムに閉じていない文字列があります: {line}"
    );
    line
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

/// 提出用の C++。先頭に potto で変換したことと元のソースをコメントで入れる（`source_comment`）。
pub fn submission(src: &SourceFile) -> Result<(String, Vec<Diagnostic>), Vec<Diagnostic>> {
    let (program, warnings) = compile_program(src, Mode::Build)?;
    let out = format!(
        "{}#define POTTO_CHECKED 0\n{}{program}",
        source_comment(src),
        runtime_amalgamated()
    );
    Ok((out, warnings))
}

/// 提出用の C++ の先頭のコメント。1行目に potto で変換したことと版、続けて元のソースの各行に
/// `// ` を付けたもの（空行は `//`）、最後に空行。`/* */` は使わない（ソースの `*/` で壊れないように）。
/// 次の行をコメントに巻き込む行（`continues_line`）には、末尾に `⏎` を足す。
fn source_comment(src: &SourceFile) -> String {
    let mut out = format!("// {}\n", msg::build_banner(env!("CARGO_PKG_VERSION")));
    for line in src.text.lines() {
        if line.is_empty() {
            out.push_str("//\n");
            continue;
        }
        out.push_str("// ");
        for c in line.chars() {
            if is_bidi_control(c) {
                out.push_str(&format!("<U+{:04X}>", c as u32));
            } else {
                out.push(c);
            }
        }
        if continues_line(line) {
            out.push('⏎');
        }
        out.push('\n');
    }
    out.push('\n');
    out
}

/// C++ のコメントで、次の行を巻き込む行。行末が `\`（g++ はあとの空白と NUL を無視して、次の行と
/// つなぐ）か `??/`（`\` の3文字表記。g++ は -Wtrigraphs で警告する）のもの。
fn continues_line(line: &str) -> bool {
    let t = line.trim_end_matches([' ', '\t', '\x0b', '\x0c', '\0']);
    t.ends_with('\\') || t.ends_with("??/")
}

/// 文字の向きを変える制御文字。g++ は対になっていないものを -Wbidi-chars で警告するので、
/// コメントには `<U+202E>` の形で書く（Python はコメントや文字列の中なら受け付ける）。
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

pub struct RunOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: i32,
}

/// テストで動かすプログラムの時間の上限。
pub const RUN_TIMEOUT: Duration = Duration::from_secs(10);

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
            .with_context(|| msg::cannot_create_dir(&path.display().to_string()))?;
        Ok(TempDir(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `potto run` と同じ C++ を、キャッシュなしでコンパイルして実行する（テスト用）。
/// 標準入力に `stdin` を渡し、標準出力・標準エラー・終了コードを返す。`RUN_TIMEOUT` を過ぎたら
/// 止めてエラーにする。g++ は `cxx()`、フラグは `run_flags(run_opt())`。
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
    let cxx = cxx();
    let out = Command::new(&cxx)
        .args(run_flags(run_opt()))
        .arg(format!("-I{}", dir.0.display()))
        .arg(&main)
        .arg("-o")
        .arg(&exe)
        .output()
        .with_context(|| msg::cannot_start(&cxx))?;
    if !out.status.success() {
        bail!(msg::cxx_failed(&String::from_utf8_lossy(&out.stderr)));
    }
    run_process(&mut Command::new(&exe), stdin, RUN_TIMEOUT)
}

/// cmd を動かし、標準入力に `stdin` を渡して、出力と終了コードを集める。`timeout` を過ぎたら
/// 止めてエラーにする。
pub fn run_process(
    cmd: &mut Command,
    stdin: &[u8],
    timeout: Duration,
) -> anyhow::Result<RunOutput> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| msg::cannot_start(&program))?;
    let (Some(mut input), Some(out), Some(err)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        bail!(msg::no_pipe());
    };
    let data = stdin.to_vec();
    // プログラムが入力を読み切らずに終わることもあるので、書き込みの失敗は無視する。
    let writer = std::thread::spawn(move || {
        let _ = input.write_all(&data);
    });
    let stdout = read_all(out);
    let stderr = read_all(err);
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(msg::run_timeout(timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let _ = writer.join();
    Ok(RunOutput {
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
        code: exit_code(&status),
    })
}

/// パイプを別のスレッドで最後まで読む（両方のパイプが詰まらないように）。
fn read_all(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = r.read_to_end(&mut buf);
        buf
    })
}

/// 終了コード。シグナルで終わったときは 128 + シグナルの番号（シェルと同じ）。
pub fn exit_code(status: &std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }
    status.code().unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RUNTIME_FILES は potto.hpp と、potto.hpp が読み込む順の部品。
    #[test]
    fn runtime_files_follow_potto_hpp() {
        let (first, rest) = RUNTIME_FILES
            .split_first()
            .expect("ランタイムのファイルがない");
        assert_eq!(first.0, "potto.hpp");
        let includes: Vec<&str> = first
            .1
            .lines()
            .filter_map(|l| l.trim().strip_prefix("#include \""))
            .map(|l| l.trim_end_matches('"'))
            .collect();
        let names: Vec<&str> = rest.iter().map(|(n, _)| *n).collect();
        assert_eq!(includes, names);
        // 部品が読み込む部品は、それより前にある（つなぐときに #include "..." の行を除くので）。
        for (i, (name, text)) in rest.iter().enumerate() {
            for l in text.lines() {
                if let Some(dep) = l.trim().strip_prefix("#include \"") {
                    let dep = dep.trim_end_matches('"');
                    assert!(
                        names[..i].contains(&dep),
                        "{name} が後ろの {dep} を読み込んでいる"
                    );
                }
            }
        }
    }

    /// 提出用のランタイムにはコメントを入れない（提出の長さを減らす）。元の空行は残す。
    #[test]
    fn runtime_has_no_comments() {
        let rt = runtime_amalgamated();
        let left: Vec<&str> = rt.lines().filter(|l| l.contains("//")).collect();
        assert!(
            left.iter().all(|l| l.contains("\"//") || l.contains("://")),
            "コメントが残っている: {left:?}"
        );
        assert!(rt.lines().any(|l| l.is_empty()));
    }

    /// コメントだけの行は行ごと、行末のコメントは前の空白ごと消す。文字列と文字の中の // は残す。
    #[test]
    fn strip_comments_keeps_code_and_literals() {
        let src = "\
// 先頭のコメント
#pragma GCC optimize(\"fp-contract=off\")
int a = 1;  // 行末のコメント

    // 字下げしたコメント
const char* u = \"https://x // y\";
char q = '\"'; char e = '\\''; char s = '/';
f(\"a\\\"// b\", '/') + 3; // \"閉じない
int あ = 1; // 名前に ASCII 以外の文字
";
        let expected = "\
#pragma GCC optimize(\"fp-contract=off\")
int a = 1;

const char* u = \"https://x // y\";
char q = '\"'; char e = '\\''; char s = '/';
f(\"a\\\"// b\", '/') + 3;
int あ = 1;
";
        assert_eq!(strip_comments(src), expected);
    }

    /// ランタイムが使わない書き方は、消し方を誤らないように止める。
    #[test]
    fn strip_comments_rejects_unsupported() {
        for src in [
            "a /* b */ c\n",
            "auto r = R\"(x // y)\";\n",
            "int n = 1'000;\n",
            "#define X 1 \\\n",
            "auto s = \"閉じない;\n",
        ] {
            let r = std::panic::catch_unwind(|| strip_comments(src));
            assert!(r.is_err(), "止まらなかった: {src:?}");
        }
    }

    #[test]
    fn source_comment_lines() {
        let src = SourceFile::new(
            "a.pto",
            "a \\\n\nb ??/ \t\nc \\x\nd ??/x\ne \u{2066}f\u{2069}\nf \\\0\n",
        );
        let banner = format!("// {}", msg::build_banner(env!("CARGO_PKG_VERSION")));
        let expected = [
            banner.as_str(),
            "// a \\⏎",
            "//",
            "// b ??/ \t⏎",
            "// c \\x",
            "// d ??/x",
            "// e <U+2066>f<U+2069>",
            "// f \\\0⏎",
            "",
        ];
        assert_eq!(source_comment(&src), expected.join("\n") + "\n");
        assert!(source_comment(&SourceFile::new("a.pto", "")).ends_with("potto\n\n"));
    }

    #[test]
    fn timeout_stops_the_program() {
        let t = Instant::now();
        let e = run_process(
            Command::new("sleep").arg("5"),
            b"",
            Duration::from_millis(200),
        )
        .err()
        .expect("止まるはず");
        assert_eq!(e.to_string(), msg::run_timeout(0));
        assert!(t.elapsed() < Duration::from_secs(4));
        let out = run_process(&mut Command::new("cat"), b"abc", RUN_TIMEOUT).expect("cat");
        assert_eq!(
            (out.stdout, out.stderr, out.code),
            (b"abc".to_vec(), vec![], 0)
        );
    }
}
