//! potto のプログラムを動かすテスト（libtest-mimic）。
//!
//! - `tests/programs/<名前>.pto` ごとに `run::<名前>` と `build::<名前>` を作る。
//!   - 期待する標準出力は、`.pto` の1行目が `# expect: python` なら `python3 -I <名前>.pto < <名前>.in`
//!     の出力、そうでなければ `<名前>.out`。`.in` がなければ空の入力。
//!   - `run::` は `run_capture` で実行する。`<名前>.err` があれば、終了コードが 1 で、標準エラーが
//!     その内容と一致すること。なければ終了コードが 0 で、標準エラーが空であること。
//!   - `build::` は `submission` の出力を AtCoder と同じフラグ（警告をエラーにする）でコンパイルして
//!     実行する。`.err` のあるプログラム（検査で止まるもの）には作らない。
//! - `tests/errors/<名前>.pto` ごとに `errors::<名前>` を作り、`compile_program` の診断を
//!   `render_all` したものが `<名前>.err` と一致することを確かめる。
//!
//! `SourceFile` の名前はファイル名だけにする（実行時エラーの `{file}` がこれになる）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use libtest_mimic::{Arguments, Failed, Trial};
use potto::codegen::Mode;
use potto::diag::render_all;
use potto::driver::{compile_program, run_capture, submission};
use potto::source::SourceFile;

const BUILD_FLAGS: &[&str] = &[
    "-std=gnu++23",
    "-O2",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-pthread",
];

fn main() {
    let args = Arguments::from_args();
    let mut trials = Vec::new();
    let programs = test_dir("programs");
    for name in pto_names(&programs) {
        let has_err = programs.join(format!("{name}.err")).exists();
        let (dir, n) = (programs.clone(), name.clone());
        trials.push(Trial::test(format!("run::{name}"), move || {
            run_test(&dir, &n)
        }));
        if !has_err {
            let (dir, n) = (programs.clone(), name.clone());
            trials.push(Trial::test(format!("build::{name}"), move || {
                build_test(&dir, &n)
            }));
        }
    }
    let errors = test_dir("errors");
    for name in pto_names(&errors) {
        let dir = errors.clone();
        trials.push(Trial::test(format!("errors::{name}"), move || {
            error_test(&dir, &name)
        }));
    }
    libtest_mimic::run(&args, trials).exit();
}

fn test_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(name)
}

/// ディレクトリの `.pto` の名前（拡張子なし）を、名前の順に。
fn pto_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{} を読めません：{e}", dir.display()))
        .filter_map(|e| {
            let path = e.ok()?.path();
            (path.extension()? == "pto").then(|| path.file_stem()?.to_str().map(String::from))?
        })
        .collect();
    names.sort();
    names
}

fn read_text(path: &Path) -> Result<String, Failed> {
    std::fs::read_to_string(path)
        .map_err(|e| format!("{} を読めません：{e}", path.display()).into())
}

fn read_opt(path: &Path) -> Result<Option<Vec<u8>>, Failed> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} を読めません：{e}", path.display()).into()),
    }
}

/// `tests/programs/<name>.pto` を SourceFile にする（名前はファイル名だけ）。
fn source(dir: &Path, name: &str) -> Result<SourceFile, Failed> {
    let file = format!("{name}.pto");
    let text = read_text(&dir.join(&file))?;
    Ok(SourceFile::new(&file, &text))
}

fn input(dir: &Path, name: &str) -> Result<Vec<u8>, Failed> {
    Ok(read_opt(&dir.join(format!("{name}.in")))?.unwrap_or_default())
}

/// 期待する標準出力。
fn expected_stdout(dir: &Path, name: &str) -> Result<Vec<u8>, Failed> {
    let pto = dir.join(format!("{name}.pto"));
    let text = read_text(&pto)?;
    if text.lines().next() == Some("# expect: python") {
        let out = run_process(
            Command::new("python3").arg("-I").arg(&pto),
            &input(dir, name)?,
        )?;
        if out.code != Some(0) {
            return Err(format!(
                "python3 が失敗しました（終了コード {:?}）:\n{}",
                out.code,
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
        return Ok(out.stdout);
    }
    let path = dir.join(format!("{name}.out"));
    read_opt(&path)?.ok_or_else(|| format!("{} がありません", path.display()).into())
}

struct Output {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    code: Option<i32>,
}

fn run_process(cmd: &mut Command, stdin: &[u8]) -> Result<Output, Failed> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd:?} を起動できません：{e}"))?;
    let mut pipe = child.stdin.take().expect("標準入力のパイプがない");
    let data = stdin.to_vec();
    // プログラムが入力を読み切らずに終わることもあるので、書き込みの失敗は無視する。
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(&data);
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    Ok(Output {
        stdout: out.stdout,
        stderr: out.stderr,
        code: out.status.code(),
    })
}

/// 一時ディレクトリ。テストの終わりに消す。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Result<TempDir, Failed> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("potto-programs-{}-{n}-{tag}", std::process::id()));
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        Ok(TempDir(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn show(bytes: &[u8]) -> String {
    format!("{:?}", String::from_utf8_lossy(bytes))
}

fn check_eq(what: &str, expected: &[u8], actual: &[u8]) -> Result<(), Failed> {
    if expected == actual {
        return Ok(());
    }
    Err(format!(
        "{what}が違います\n期待: {}\n実際: {}",
        show(expected),
        show(actual)
    )
    .into())
}

/// 終了コード・標準出力・標準エラーを確かめる。`err` があれば終了コード 1 でその標準エラー。
fn check_output(out: &Output, stdout: &[u8], err: Option<&[u8]>) -> Result<(), Failed> {
    let want_code = if err.is_some() { 1 } else { 0 };
    if out.code != Some(want_code) {
        return Err(format!(
            "終了コードが {:?} です（期待は {want_code}）\n標準出力: {}\n標準エラー: {}",
            out.code,
            show(&out.stdout),
            show(&out.stderr)
        )
        .into());
    }
    check_eq("標準出力", stdout, &out.stdout)?;
    check_eq("標準エラー", err.unwrap_or_default(), &out.stderr)
}

fn render_err(ds: &[potto::diag::Diagnostic], src: &SourceFile) -> Failed {
    format!("コンパイルエラー:\n{}", render_all(ds, src)).into()
}

fn run_test(dir: &Path, name: &str) -> Result<(), Failed> {
    let src = source(dir, name)?;
    let expected = expected_stdout(dir, name)?;
    let err = read_opt(&dir.join(format!("{name}.err")))?;
    let out = run_capture(&src, &input(dir, name)?).map_err(|e| format!("{e:#}"))?;
    let out = Output {
        stdout: out.stdout,
        stderr: out.stderr,
        code: Some(out.code),
    };
    check_output(&out, &expected, err.as_deref())
}

fn build_test(dir: &Path, name: &str) -> Result<(), Failed> {
    let src = source(dir, name)?;
    let expected = expected_stdout(dir, name)?;
    let (cpp, _) = submission(&src).map_err(|ds| render_err(&ds, &src))?;
    let tmp = TempDir::new(name)?;
    let main = tmp.0.join("main.cpp");
    let exe = tmp.0.join("main");
    std::fs::write(&main, cpp).map_err(|e| e.to_string())?;
    let gxx = Command::new("g++")
        .args(BUILD_FLAGS)
        .arg(&main)
        .arg("-o")
        .arg(&exe)
        .output()
        .map_err(|e| format!("g++ を起動できません：{e}"))?;
    if !gxx.status.success() {
        return Err(format!(
            "提出用の C++ のコンパイルに失敗しました:\n{}",
            String::from_utf8_lossy(&gxx.stderr)
        )
        .into());
    }
    let out = run_process(&mut Command::new(&exe), &input(dir, name)?)?;
    check_output(&out, &expected, None)
}

fn error_test(dir: &Path, name: &str) -> Result<(), Failed> {
    let src = source(dir, name)?;
    let expected = read_text(&dir.join(format!("{name}.err")))?;
    match compile_program(&src, Mode::Run) {
        Ok(_) => Err("コンパイルが通りました（エラーを期待しています）".into()),
        Err(ds) => check_eq(
            "診断",
            expected.as_bytes(),
            render_all(&ds, &src).as_bytes(),
        ),
    }
}
