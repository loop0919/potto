//! `potto` コマンドのテスト。
//!
//! `env!("CARGO_BIN_EXE_potto")` を、テストごとの一時ディレクトリを作業ディレクトリにして起動する。
//! キャッシュはその中の `cache`（`POTTO_CACHE_DIR`）で、本物の `~/.cache` は使わない。
//! 一時ディレクトリは `CARGO_TARGET_TMPDIR` の下に作り、テストの終わりに消す。
//! g++ は `$POTTO_CXX`、なければ `g++`（g++ を包むスクリプトも、これを呼ぶ）。

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, mpsc};
use std::time::{Duration, Instant};

use potto::codegen::Mode;
use potto::diag::render_all;
use potto::driver::{RunOutput, compile_program, cxx, run_process};
use potto::source::SourceFile;

const POTTO: &str = env!("CARGO_BIN_EXE_potto");

/// potto を待つ上限。キャッシュが冷えていると、ヘッダーの事前コンパイルに数秒かかる。
const TIMEOUT: Duration = Duration::from_secs(120);

/// AtCoder の C++23 (GCC 15.2.0) に近いフラグ（tests/programs.rs と同じ）。
const BUILD_FLAGS: &[&str] = &[
    "-std=gnu++23",
    "-O2",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-pthread",
    "-march=native",
    "-mtune=native",
    "-DONLINE_JUDGE",
    "-DATCODER",
];

const INTERNAL_ERROR: &str = "potto の内部エラーです。生成した C++ と g++ の出力を保存しました。";
const NO_GXX: &str =
    "g++ が見つかりません。g++ を入れるか、環境変数 POTTO_CXX で場所を指定してください";

/// テストごとの一時ディレクトリ。テストの終わりに消す。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("cli-{}-{n}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("一時ディレクトリを作れません");
        TempDir(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn cache(&self) -> PathBuf {
        self.0.join("cache")
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("ディレクトリを作れません");
        }
        std::fs::write(&path, text).expect("書き込めません");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// potto のコマンド。作業ディレクトリは `dir`、キャッシュは `dir/cache`。テストの結果を変える
/// 環境変数は消しておく（`POTTO_CXX` は残す）。
fn potto(dir: &TempDir, args: &[&str]) -> Command {
    let mut cmd = Command::new(POTTO);
    cmd.args(args)
        .current_dir(dir.path())
        .env("POTTO_CACHE_DIR", dir.cache())
        .env_remove("POTTO_RUN_OPT")
        .env_remove("POTTO_NO_BIN_CACHE")
        .env_remove("POTTO_TEST_BREAK_CPP");
    cmd
}

/// 動かして、標準出力・標準エラー・終了コードを集める。
fn output(cmd: &mut Command, stdin: &[u8]) -> RunOutput {
    run_process(cmd, stdin, TIMEOUT).unwrap_or_else(|e| panic!("{e:#}"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// 終了コードが `code` であること。違えば出力を見せて失敗する。
fn assert_code(out: &RunOutput, code: i32) {
    assert_eq!(
        out.code,
        code,
        "終了コードが違います\n標準出力: {:?}\n標準エラー: {:?}",
        text(&out.stdout),
        text(&out.stderr)
    );
}

/// 実行権限を付けたスクリプトを書く。
fn script(dir: &TempDir, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.write(name, format!("#!/bin/sh\n{body}"));
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("実行権限を付けられません");
    path
}

/// 呼ばれるたびに、引数を `log` に1行足してから本物の g++ を呼ぶスクリプト。
fn logging_cxx(dir: &TempDir, log: &Path) -> PathBuf {
    script(
        dir,
        "logging-g++",
        &format!(
            "echo \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            cxx()
        ),
    )
}

fn log_lines(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

/// ヘッダーの事前コンパイルの行。
fn pch_builds(lines: &[String]) -> usize {
    lines.iter().filter(|l| l.contains("c++-header")).count()
}

#[test]
fn version() {
    let dir = TempDir::new("version");
    let out = output(&mut potto(&dir, &["--version"]), b"");
    assert_code(&out, 0);
    assert_eq!(text(&out.stdout), "potto 0.1.0\n");
}

#[test]
fn check_reports_errors() {
    let dir = TempDir::new("check");
    let source = "x = 1\ny = x + \"a\"\n";
    let file = dir.write("bad.pto", source);
    let name = file.to_str().expect("UTF-8 のパス");
    let out = output(&mut potto(&dir, &["check", name]), b"");
    assert_code(&out, 1);
    // 診断には、コマンドに書いたパスがそのまま出る。
    let src = SourceFile::new(name, source);
    let ds = compile_program(&src, Mode::Run).expect_err("型エラーのはず");
    assert_eq!(text(&out.stderr), render_all(&ds, &src));
    assert!(out.stdout.is_empty());

    dir.write("good.pto", "print(1)\n");
    let out = output(&mut potto(&dir, &["check", "good.pto"]), b"");
    assert_code(&out, 0);
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
}

/// コンパイルエラーのあるファイルは、run も build も診断を出して 1 で終わる（g++ は呼ばない）。
#[test]
fn compile_errors_stop_run_and_build() {
    let dir = TempDir::new("compile-errors");
    let source = "print(undefined_name)\n";
    dir.write("bad.pto", source);
    let src = SourceFile::new("bad.pto", source);
    let ds = compile_program(&src, Mode::Run).expect_err("エラーのはず");
    for cmd in ["run", "build", "check"] {
        let out = output(
            potto(&dir, &[cmd, "bad.pto"]).env("POTTO_CXX", "/nonexistent"),
            b"",
        );
        assert_code(&out, 1);
        assert_eq!(text(&out.stderr), render_all(&ds, &src), "{cmd}");
        assert!(out.stdout.is_empty(), "{cmd}");
    }
}

#[test]
fn build_header() {
    let dir = TempDir::new("build-header");
    dir.write("main.pto", "x = 1 + \\\n    2\n");
    let out = output(&mut potto(&dir, &["build", "main.pto"]), b"");
    assert_code(&out, 0);
    assert!(out.stderr.is_empty());
    let stdout = text(&out.stdout);
    let head: Vec<&str> = stdout.lines().take(5).collect();
    assert_eq!(
        head,
        [
            "// potto v0.1.0 で変換したコードです: https://github.com/loop0919/potto",
            "// x = 1 + \\⏎",
            "//     2",
            "",
            "#define POTTO_CHECKED 0",
        ]
    );
    // -o なら同じものをファイルに書き、標準出力には何も出さない。
    let out = output(
        &mut potto(&dir, &["build", "main.pto", "-o", "out.cpp"]),
        b"",
    );
    assert_code(&out, 0);
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    let written = std::fs::read_to_string(dir.path().join("out.cpp")).expect("out.cpp");
    assert_eq!(written, stdout);
}

/// ソースをコメントにしても、AtCoder と同じフラグ（警告はエラー）で通り、正しく動く。行末の `\\` と
/// `??/`（あとに空白や NUL があっても）、`*/` と `/*`、ASCII 以外の文字、文字の向きを変える制御文字。
#[test]
fn build_comment_compiles() {
    let dir = TempDir::new("build-comment");
    let source = "\
print(\"あいう */ えお /* か\")
# 行末が \\ のコメント \\
# 行末が ??/ のコメント ??/
# 空白のあとの \\ \t
# NUL のあとの \\\0

x = 1 + \\
    2
# */
print(x, \"??/\")
print(\"\u{202E}a\")  # \u{202E} の向き
";
    dir.write("main.pto", source);
    let out = output(
        &mut potto(&dir, &["build", "main.pto", "-o", "main.cpp"]),
        b"",
    );
    assert_code(&out, 0);
    let cpp = std::fs::read_to_string(dir.path().join("main.cpp")).expect("main.cpp");
    let head: Vec<&str> = cpp.lines().take(13).collect();
    assert_eq!(
        head,
        [
            "// potto v0.1.0 で変換したコードです: https://github.com/loop0919/potto",
            "// print(\"あいう */ えお /* か\")",
            "// # 行末が \\ のコメント \\⏎",
            "// # 行末が ??/ のコメント ??/⏎",
            "// # 空白のあとの \\ \t⏎",
            "// # NUL のあとの \\\0⏎",
            "//",
            "// x = 1 + \\⏎",
            "//     2",
            "// # */",
            "// print(x, \"??/\")",
            "// print(\"<U+202E>a\")  # <U+202E> の向き",
            "",
        ]
    );
    let exe = dir.path().join("main");
    let gxx = Command::new(cxx())
        .args(BUILD_FLAGS)
        .arg(dir.path().join("main.cpp"))
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("g++ を起動できません");
    assert!(
        gxx.status.success(),
        "提出用の C++ のコンパイルに失敗しました:\n{}",
        text(&gxx.stderr)
    );
    let run = output(&mut Command::new(&exe), b"");
    assert_code(&run, 0);
    assert_eq!(
        text(&run.stdout),
        "あいう */ えお /* か\n3 ??/\n\u{202E}a\n"
    );
}

/// リスト・辞書・集合・内包表記・無名関数・f 文字列の書式を使うプログラムの提出用の C++ が、AtCoder の
/// ソースの上限（512 KiB）より小さく、AtCoder と同じフラグ（警告はエラー）で通り、正しく動く。
#[test]
fn build_output_fits_atcoder() {
    let dir = TempDir::new("build-fits");
    let source = "\
from dataclasses import dataclass

a = [3, 1, 2]
d = {\"x\": 10}
s = {5, 6, 5}
sq = [x * x for x in a]
print(sorted(a, key=v => -v), d[\"x\"], len(s), sq, f\"{2 / 3:.3f}\")


class UnionFind:
    def __init__(self, n):
        self.parent = list(range(n))

    def find(self, x):
        if self.parent[x] == x:
            return x
        self.parent[x] = self.find(self.parent[x])
        return self.parent[x]

    def union(self, a, b):
        self.parent[self.find(a)] = self.find(b)


@dataclass
class P:
    x: int
    y: int


class S:
    def __init__(self, total, size):
        self.total = total
        self.size = size


def merge(a, b):
    return S(a.total + b.total, a.size + b.size)


uf = UnionFind(4)
uf.union(0, 1)
p = P(1, 2)
m = merge(S(1, 1), S(2, 1))
print(uf.find(0) == uf.find(1), p, m.total, m.size)
";
    dir.write("main.pto", source);
    let out = output(
        &mut potto(&dir, &["build", "main.pto", "-o", "main.cpp"]),
        b"",
    );
    assert_code(&out, 0);
    let cpp = dir.path().join("main.cpp");
    let size = std::fs::metadata(&cpp).expect("main.cpp").len();
    assert!(size < 512 * 1024, "提出用の C++ が {size} バイトあります");
    let exe = dir.path().join("main");
    let gxx = Command::new(cxx())
        .args(BUILD_FLAGS)
        .arg(&cpp)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("g++ を起動できません");
    assert!(
        gxx.status.success() && gxx.stderr.is_empty(),
        "提出用の C++ のコンパイルで警告かエラーが出ました:\n{}",
        text(&gxx.stderr)
    );
    let run = output(&mut Command::new(&exe), b"");
    assert_code(&run, 0);
    // python3 で `=>` を lambda に直して出した結果。
    assert_eq!(
        text(&run.stdout),
        "[3, 2, 1] 10 2 [9, 1, 4] 0.667\nTrue P(x=1, y=2) 3 2\n"
    );
}

#[test]
fn run_passes_stdio_and_exit_code() {
    let dir = TempDir::new("run-stdio");
    dir.write("main.pto", "n = int(input())\nprint(n * 2)\nexit(3)\n");
    let out = output(&mut potto(&dir, &["run", "main.pto"]), b"21\n");
    assert_code(&out, 3);
    assert_eq!(text(&out.stdout), "42\n");
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
}

/// 実行時エラーは標準エラーにそのまま出る。ファイル名はパスを除いた名前になる。
#[test]
fn run_runtime_error() {
    let dir = TempDir::new("run-runtime-error");
    dir.write("sub/zero.pto", "n = int(input())\nprint(10 // n)\n");
    let out = output(&mut potto(&dir, &["run", "sub/zero.pto"]), b"0\n");
    assert_code(&out, 1);
    assert!(out.stdout.is_empty());
    assert_eq!(
        text(&out.stderr),
        "zero.pto:2: 実行時エラー: 0 で割りました\n"
    );
}

/// build の C++ は行を記録しないので、実行時エラーにはファイル名だけを出す（`:0` を付けない）。
#[test]
fn build_runtime_error_has_no_line() {
    let dir = TempDir::new("build-runtime-error");
    dir.write("zero.pto", "n = int(input())\nprint(10 // n)\n");
    let out = output(
        &mut potto(&dir, &["build", "zero.pto", "-o", "zero.cpp"]),
        b"",
    );
    assert_code(&out, 0);
    let exe = dir.path().join("zero");
    let gxx = Command::new(cxx())
        .args(BUILD_FLAGS)
        .arg(dir.path().join("zero.cpp"))
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("g++ を起動できません");
    assert!(gxx.status.success(), "{}", text(&gxx.stderr));
    let run = output(&mut Command::new(&exe), b"0\n");
    assert_code(&run, 1);
    assert!(run.stdout.is_empty());
    assert_eq!(
        text(&run.stderr),
        "zero.pto: 実行時エラー: 0 で割りました\n"
    );
}

/// プログラムがシグナルで終わったら、128 + シグナルの番号で終わる。
#[test]
fn run_signal_exit_code() {
    let dir = TempDir::new("run-signal");
    // g++ の代わりに、自分に SIGTERM を送るスクリプトを「実行ファイル」として書く。
    let fake = script(
        &dir,
        "fake-g++",
        "out=\nprev=\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=$a; fi\n  prev=$a\ndone\n\
         case \"$*\" in\n  *--version*) echo 'fake 1'; exit 0 ;;\n  *c++-header*) : > \"$out\"; exit 0 ;;\nesac\n\
         printf '#!/bin/sh\\nkill -s TERM $$\\n' > \"$out\"\nchmod +x \"$out\"\n",
    );
    dir.write("main.pto", "print(1)\n");
    let out = output(
        potto(&dir, &["run", "main.pto"]).env("POTTO_CXX", &fake),
        b"",
    );
    assert_code(&out, 128 + 15);
}

#[test]
fn run_uses_cache() {
    let dir = TempDir::new("run-cache");
    let log = dir.path().join("g++.log");
    let cxx = logging_cxx(&dir, &log);
    dir.write("main.pto", "print(int(input()) + 1)\n");
    let run = |stdin: &[u8], env: &[(&str, &str)]| {
        let mut cmd = potto(&dir, &["run", "main.pto"]);
        cmd.env("POTTO_CXX", &cxx);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = output(&mut cmd, stdin);
        assert_code(&out, 0);
        assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
        text(&out.stdout)
    };

    assert_eq!(run(b"1\n", &[]), "2\n");
    let first = log_lines(&log);
    assert!(!first.is_empty(), "g++ が呼ばれていません");
    assert_eq!(pch_builds(&first), 1, "{first:?}");
    // 2回目は g++ を呼ばない。
    assert_eq!(run(b"41\n", &[]), "42\n");
    assert_eq!(log_lines(&log), first);

    // 置き場所：v{版}-{16桁}/ に、ランタイム、potto.hpp.gch、bin/{SHA-256}。
    let versions: Vec<PathBuf> = std::fs::read_dir(dir.cache())
        .expect("キャッシュがありません")
        .map(|e| e.expect("read_dir").path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n != "failed"))
        .collect();
    assert_eq!(versions.len(), 1, "{versions:?}");
    let vdir = &versions[0];
    let vname = vdir.file_name().unwrap().to_str().unwrap();
    let hash = vname.strip_prefix("v0.1.0-").expect(vname);
    assert!(
        hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "{vname}"
    );
    for f in ["potto.hpp", "core.hpp", "main.hpp", "potto.hpp.gch"] {
        assert!(vdir.join(f).is_file(), "{f} がありません");
    }
    let bins: Vec<String> = std::fs::read_dir(vdir.join("bin"))
        .expect("bin がありません")
        .map(|e| e.expect("read_dir").file_name().into_string().unwrap())
        .collect();
    assert_eq!(bins.len(), 1, "{bins:?}");
    assert!(bins[0].len() == 64 && bins[0].bytes().all(|b| b.is_ascii_hexdigit()));

    // ソースを変えたらコンパイルし直すが、ヘッダーは作り直さない。
    dir.write("main.pto", "print(int(input()) + 2)\n");
    assert_eq!(run(b"1\n", &[]), "3\n");
    let edited = log_lines(&log);
    assert!(edited.len() > first.len());
    assert_eq!(pch_builds(&edited), 1, "{edited:?}");

    // POTTO_NO_BIN_CACHE=1 なら、同じソースでもコンパイルする。
    assert_eq!(run(b"1\n", &[("POTTO_NO_BIN_CACHE", "1")]), "3\n");
    let nocache = log_lines(&log);
    assert!(nocache.len() > edited.len());
    assert_eq!(pch_builds(&nocache), 1, "{nocache:?}");

    // POTTO_RUN_OPT で最適化の段を変えられる（ヘッダーも同じフラグで作り直す）。
    assert_eq!(run(b"1\n", &[("POTTO_RUN_OPT", "1")]), "3\n");
    let opt1 = log_lines(&log);
    let added = &opt1[nocache.len()..];
    assert!(!added.is_empty());
    assert!(
        added
            .iter()
            .filter(|l| l.contains("-o"))
            .all(|l| l.contains("-O1") && !l.contains("-O0")),
        "{added:?}"
    );
    assert_eq!(pch_builds(&opt1), 2, "{opt1:?}");
}

/// 出力を `flush` しないで入力を待っても、出力は届く（インタラクティブ問題）。
#[test]
fn interactive_flush() {
    let dir = TempDir::new("interactive");
    dir.write("main.pto", "print(\"?\")\nx = int(input())\nprint(x * 2)\n");
    // 先に一度動かして、キャッシュを作っておく。
    let out = output(&mut potto(&dir, &["run", "main.pto"]), b"1\n");
    assert_code(&out, 0);
    assert_eq!(text(&out.stdout), "?\n2\n");

    let mut child = potto(&dir, &["run", "main.pto"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("potto を起動できません");
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let line = recv_line(&rx, &mut child);
    assert_eq!(line, "?");
    stdin.write_all(b"21\n").expect("書き込めません");
    stdin.flush().expect("flush");
    let line = recv_line(&rx, &mut child);
    assert_eq!(line, "42");
    drop(stdin);
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = child.try_wait().expect("wait") {
            break s;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("終わりません");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success());
}

/// 10 秒以内に1行受け取る。来なければ止めて失敗する。
fn recv_line(rx: &mpsc::Receiver<std::io::Result<String>>, child: &mut Child) -> String {
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(line)) => line,
        other => {
            let _ = child.kill();
            panic!("出力が届きません: {other:?}");
        }
    }
}

#[test]
fn internal_error() {
    let dir = TempDir::new("internal-error");
    dir.write("main.pto", "print(1)\n");
    let out = output(
        potto(&dir, &["run", "main.pto"]).env("POTTO_TEST_BREAK_CPP", "1"),
        b"",
    );
    assert_code(&out, 2);
    assert!(out.stdout.is_empty());
    // g++ の出力は見せない。文言と、保存した2つのファイルのパスだけ。
    let stderr = text(&out.stderr);
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 3, "{stderr}");
    assert_eq!(lines[0], INTERNAL_ERROR);
    let saved: Vec<PathBuf> = lines[1..]
        .iter()
        .map(|l| {
            let p = l.strip_prefix("  ").expect("行頭に空白2つ");
            assert!(!p.starts_with(' '), "{l:?}");
            PathBuf::from(p)
        })
        .collect();
    assert_eq!(saved[0].file_name().unwrap(), "main.cpp");
    assert_eq!(saved[1].file_name().unwrap(), "g++.log");
    for p in &saved {
        assert!(p.is_file(), "{} がありません", p.display());
        assert!(p.starts_with(dir.cache().join("failed")), "{}", p.display());
    }
    let cpp = std::fs::read_to_string(&saved[0]).unwrap();
    assert!(cpp.contains("#error potto-test"));
    let log = std::fs::read_to_string(&saved[1]).unwrap();
    assert!(log.contains("potto-test"), "{log}");
}

#[test]
fn missing_gxx() {
    let dir = TempDir::new("missing-gxx");
    dir.write("main.pto", "print(1)\n");
    let out = output(
        potto(&dir, &["run", "main.pto"]).env("POTTO_CXX", "/nonexistent"),
        b"",
    );
    assert_code(&out, 1);
    assert_eq!(text(&out.stderr), format!("{NO_GXX}\n"));
    assert!(out.stdout.is_empty());
}

/// 読めないファイル：ないファイルと、UTF-8 でないファイル。
#[test]
fn unreadable_source() {
    let dir = TempDir::new("unreadable");
    dir.write("latin1.pto", b"print(\"caf\xe9\")\n");
    for cmd in ["run", "build", "check"] {
        let out = output(&mut potto(&dir, &[cmd, "nope.pto"]), b"");
        assert_code(&out, 1);
        assert_eq!(
            text(&out.stderr),
            "nope.pto を読めません：ファイルがありません\n",
            "{cmd}"
        );
        let out = output(&mut potto(&dir, &[cmd, "latin1.pto"]), b"");
        assert_code(&out, 1);
        assert_eq!(
            text(&out.stderr),
            "latin1.pto を読めません：UTF-8 ではありません\n",
            "{cmd}"
        );
        assert!(out.stdout.is_empty());
    }
}

/// 事前コンパイルしたヘッダーを使っても `a * b + c` を FMA にまとめない（Python と同じ値）。
/// `-march=native` と `-O2` でまとめうる条件にし、g++ の `-H` で事前コンパイルしたヘッダーを
/// 使ったことも確かめる。
#[test]
fn run_keeps_fp_contract_off() {
    let dir = TempDir::new("fma");
    let log = dir.path().join("h.log");
    let cxx = script(
        &dir,
        "native-g++",
        &format!(
            "exec '{}' -march=native -H \"$@\" 2>> '{}'\n",
            cxx(),
            log.display()
        ),
    );
    dir.write(
        "main.pto",
        "a = float(input())\nb = float(input())\nc = float(input())\nprint(a * b + c, c + a * b)\n",
    );
    let out = output(
        potto(&dir, &["run", "main.pto"])
            .env("POTTO_CXX", &cxx)
            .env("POTTO_RUN_OPT", "2"),
        b"0.1\n10.0\n-1.0\n",
    );
    assert_code(&out, 0);
    assert_eq!(text(&out.stdout), "0.0 0.0\n");
    let h = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        h.lines()
            .any(|l| l.starts_with("! ") && l.ends_with("potto.hpp.gch")),
        "事前コンパイルしたヘッダーを使っていません:\n{h}"
    );
}

/// 冷えたキャッシュで同じファイルを同時に2つ run しても、どちらも成功する。
#[test]
fn concurrent_cold_runs() {
    let dir = Arc::new(TempDir::new("concurrent"));
    dir.write("main.pto", "n = int(input())\nprint(n * n)\n");
    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|i| {
            let (dir, barrier) = (Arc::clone(&dir), Arc::clone(&barrier));
            std::thread::spawn(move || {
                let mut cmd = potto(&dir, &["run", "main.pto"]);
                barrier.wait();
                (i, output(&mut cmd, format!("{}\n", i + 5).as_bytes()))
            })
        })
        .collect();
    for h in handles {
        let (i, out) = h.join().expect("スレッド");
        assert_code(&out, 0);
        assert_eq!(text(&out.stdout), format!("{}\n", (i + 5) * (i + 5)));
        assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
    }
    // 書きかけのファイルは残らない。
    let cache = dir.cache();
    let leftovers: Vec<_> = walk(&cache)
        .into_iter()
        .filter(|p| {
            let rel = p.strip_prefix(&cache).expect("キャッシュの中");
            rel.components().any(|c| c.as_os_str() == "tmp")
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
    }
    out
}

/// `--help` と `--version` は標準出力に出して 0。説明は日本語で、clap の英語の文言は出さない。
#[test]
fn help_is_japanese() {
    let dir = TempDir::new("help");
    let cases: &[&[&str]] = &[
        &["--help"],
        &["-h"],
        &["run", "--help"],
        &["build", "-h"],
        &["check", "--help"],
    ];
    for args in cases {
        let out = output(&mut potto(&dir, args), b"");
        assert_code(&out, 0);
        assert!(out.stderr.is_empty(), "{args:?}");
        let help = text(&out.stdout);
        assert!(help.contains("使い方：potto"), "{args:?}\n{help}");
        for english in [
            "Usage",
            "Print",
            "Options",
            "Commands",
            "Arguments",
            "OPTIONS",
            "COMMAND",
            "FILE",
        ] {
            assert!(!help.contains(english), "{args:?}: {english}\n{help}");
        }
    }
    let top = text(&output(&mut potto(&dir, &["--help"]), b"").stdout);
    for line in [
        "使い方：potto <コマンド> <ファイル>",
        "  run    コンパイルして実行します（標準入出力はそのまま通します）",
        "  -V, --version  版を表示します",
    ] {
        assert!(top.lines().any(|l| l == line), "{line}\n{top}");
    }
    assert!(!top.lines().any(|l| l.starts_with("  help")), "{top}");
    let build = text(&output(&mut potto(&dir, &["build", "--help"]), b"").stdout);
    for line in [
        "使い方：potto build <ファイル> [-o <出力先>]",
        "  -o <出力先>  出力先のファイル（なければ標準出力）",
        "  -h, --help   この説明を表示します",
    ] {
        assert!(build.lines().any(|l| l == line), "{line}\n{build}");
    }
    let out = output(&mut potto(&dir, &["-V"]), b"");
    assert_code(&out, 0);
    assert_eq!(text(&out.stdout), "potto 0.1.0\n");
}

/// 引数の誤りは、日本語の文言と使い方の1行を標準エラーに出して 1。
#[test]
fn usage_errors() {
    let dir = TempDir::new("usage");
    let top = "使い方：potto <コマンド> <ファイル>\n";
    let run = "使い方：potto run <ファイル>\n";
    let build = "使い方：potto build <ファイル> [-o <出力先>]\n";
    let cases: &[(&[&str], String)] = &[
        (
            &[],
            format!("コマンドを書いてください（run・build・check）\n{top}"),
        ),
        (
            &["rnu", "a.pto"],
            format!("rnu というコマンドはありません（run・build・check）\n{top}"),
        ),
        (
            &["help"],
            format!("help というコマンドはありません（run・build・check）\n{top}"),
        ),
        (&["run"], format!("<ファイル> を書いてください\n{run}")),
        (
            &["run", "a.pto", "b.pto"],
            format!("使えない引数です：b.pto\n{run}"),
        ),
        (
            &["check", "--frob", "a.pto"],
            "使えない引数です：--frob\n使い方：potto check <ファイル>\n".to_string(),
        ),
        (
            &["build", "a.pto", "-o"],
            format!("-o <出力先> の値がありません\n{build}"),
        ),
        (
            &["build", "a.pto", "-o", "x", "-o", "y"],
            format!("引数の書き方が正しくありません\n{build}"),
        ),
    ];
    for (args, expected) in cases {
        let out = output(&mut potto(&dir, args), b"");
        assert_code(&out, 1);
        assert!(out.stdout.is_empty(), "{args:?}");
        assert_eq!(&text(&out.stderr), expected, "{args:?}");
    }
}

/// `potto build x.pto | head` のように読む側が先に終わっても、黙って 0 で終わる。
#[test]
fn build_broken_pipe_is_quiet() {
    let dir = TempDir::new("epipe");
    // 出力がパイプの容量（64 KiB）よりずっと大きくなるように、長いコメントを入れる。
    let mut source = String::from("print(1)\n");
    for i in 0..20000 {
        source.push_str(&format!("# {i:05} {}\n", ".".repeat(60)));
    }
    dir.write("main.pto", &source);
    let mut child = potto(&dir, &["build", "main.pto"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("potto を起動できません");
    let mut stdout = child.stdout.take().unwrap();
    let mut head = [0u8; 16];
    stdout.read_exact(&mut head).expect("読めません");
    drop(stdout);
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
}

/// とても長い式（`1+1+…+1` を 20 000 個）でも、スタックがあふれずに check と build が通る
/// （g++ ではコンパイルしない）。
#[test]
fn long_expression_does_not_overflow() {
    let dir = TempDir::new("long-expr");
    let source = format!("x = {}\nprint(x)\n", vec!["1"; 20000].join("+"));
    dir.write("main.pto", &source);
    let out = output(&mut potto(&dir, &["check", "main.pto"]), b"");
    assert_code(&out, 0);
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
    let out = output(
        &mut potto(&dir, &["build", "main.pto", "-o", "main.cpp"]),
        b"",
    );
    assert_code(&out, 0);
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
    let cpp = std::fs::read_to_string(dir.path().join("main.cpp")).expect("main.cpp");
    assert!(cpp.contains("potto_main"));
}

/// `-o` が元のファイルを指すなら、書かずに 1 で終わる。
#[test]
fn build_refuses_to_overwrite_source() {
    let dir = TempDir::new("same-file");
    let source = "print(1)\n";
    dir.write("main.pto", source);
    std::os::unix::fs::symlink("main.pto", dir.path().join("link.pto")).expect("symlink");
    std::fs::create_dir_all(dir.path().join("sub")).expect("mkdir");
    for target in ["main.pto", "./main.pto", "sub/../main.pto", "link.pto"] {
        let out = output(&mut potto(&dir, &["build", "main.pto", "-o", target]), b"");
        assert_code(&out, 1);
        assert!(out.stdout.is_empty());
        assert_eq!(
            text(&out.stderr),
            format!("{target} は元のファイルです。別の出力先を指定してください\n")
        );
        let now = std::fs::read_to_string(dir.path().join("main.pto")).expect("main.pto");
        assert_eq!(now, source, "{target}");
    }
}

/// `POTTO_CXX` を変えたら、前の g++ で作った実行ファイルは使わない。
#[test]
fn bin_cache_key_includes_cxx() {
    let dir = TempDir::new("cxx-key");
    dir.write("main.pto", "print(7)\n");
    let out = output(&mut potto(&dir, &["run", "main.pto"]), b"");
    assert_code(&out, 0);
    assert_eq!(text(&out.stdout), "7\n");
    let log = dir.path().join("g++.log");
    let wrapper = logging_cxx(&dir, &log);
    let out = output(
        potto(&dir, &["run", "main.pto"]).env("POTTO_CXX", &wrapper),
        b"",
    );
    assert_code(&out, 0);
    assert_eq!(text(&out.stdout), "7\n");
    let lines = log_lines(&log);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("-o") && !l.contains("c++-header")),
        "コンパイルし直していません: {lines:?}"
    );
}

/// run は exec でプログラムに置き換わる。potto の PID にだけ SIGTERM を送っても、プログラムは残らない。
#[cfg(target_os = "linux")]
#[test]
fn run_leaves_no_orphan() {
    use std::os::unix::process::ExitStatusExt;
    let dir = TempDir::new("exec");
    dir.write("spin.pto", "i = 0\nwhile True:\n    i = (i + 1) % 7\n");
    let cache = std::fs::canonicalize(dir.path())
        .expect("canonicalize")
        .join("cache");
    let mut child = potto(&dir, &["run", "spin.pto"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("potto を起動できません");
    let potto_pid = child.id();
    // コンパイルが終わって、プログラムが動き出すのを待つ。
    let deadline = Instant::now() + TIMEOUT;
    let (pid, exe) = loop {
        if let Some(found) = processes_under(&cache).into_iter().next() {
            break found;
        }
        if child.try_wait().expect("wait").is_some() || Instant::now() > deadline {
            let _ = child.kill();
            panic!("プログラムが動き出しません");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let killed = Command::new("kill")
        .args(["-s", "TERM", &potto_pid.to_string()])
        .status()
        .expect("kill");
    assert!(killed.success());
    let status = child.wait().expect("wait");
    let survivors = processes_under(&cache);
    for (p, _) in &survivors {
        let _ = Command::new("kill")
            .args(["-s", "KILL", &p.to_string()])
            .status();
    }
    assert!(
        survivors.is_empty(),
        "potto を止めてもプログラムが残りました: {survivors:?}"
    );
    assert_eq!(
        pid,
        potto_pid,
        "別のプロセスで動いていました: {}",
        exe.display()
    );
    assert_eq!(status.signal(), Some(15));
}

/// 実行ファイルが dir の下にあるプロセス（PID と実行ファイル）。
#[cfg(target_os = "linux")]
fn processes_under(dir: &Path) -> Vec<(u32, PathBuf)> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let exe = std::fs::read_link(e.path().join("exe")).ok()?;
            exe.starts_with(dir).then_some((pid, exe))
        })
        .collect()
}
