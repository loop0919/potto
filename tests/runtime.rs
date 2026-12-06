//! ランタイム（runtime/*.hpp）のテスト。runtime/tests の C++ を g++ でコンパイルして動かす。
//!
//! - `runtime_test.cpp`、`containers_test.cpp`：単体テスト。POTTO_CHECKED=1 と 0、-O0 と -O2 の4通りと、
//!   UBSan をつけた2通りで、終了コード 0 になること。
//! - `overflow_message.cpp`：桁あふれの文言と終了コード。
//! - `cases.cpp`：実行時エラー・入出力の小さなプログラム。run（POTTO_CHECKED=1、-O0）と
//!   build（POTTO_CHECKED=0、-O2）の2通りで、標準出力・標準エラー・終了コードを確かめる。
//! - `deep_recursion.cpp`：深さ 10^6 の再帰。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

const FLAGS: &[&str] = &["-std=gnu++23", "-Wall", "-Wextra", "-Werror", "-pthread"];

fn runtime_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime")
}

/// `runtime/tests/{name}.cpp` をコンパイルし、実行ファイルのパスを返す。
fn compile(name: &str, opt: &str, checked: bool) -> PathBuf {
    compile_with(name, opt, checked, &[], "")
}

/// `compile` に g++ のフラグ `extra` を足したもの。`tag` は実行ファイルの名前を分けるために使う。
fn compile_with(name: &str, opt: &str, checked: bool, extra: &[&str], tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("runtime");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(format!("{name}-{opt}-checked{}{tag}", u8::from(checked)));
    let out = Command::new("g++")
        .args(FLAGS)
        .args(extra)
        .arg(format!("-{opt}"))
        .arg(format!("-DPOTTO_CHECKED={}", u8::from(checked)))
        .arg(format!("-I{}", runtime_dir().display()))
        .arg(runtime_dir().join("tests").join(format!("{name}.cpp")))
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("g++ を起動できません");
    assert!(
        out.status.success(),
        "{name}.cpp（-{opt}、POTTO_CHECKED={}）のコンパイルに失敗しました:\n{}",
        u8::from(checked),
        String::from_utf8_lossy(&out.stderr)
    );
    exe
}

struct Output {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

fn run(exe: &Path, args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let input = stdin.to_vec();
    // プログラムが入力を読み切らずに終わることもあるので、書き込みの失敗は無視する。
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(&input);
    });
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    Output {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code(),
    }
}

/// 単体テスト `runtime/tests/{name}.cpp` が、終了コード 0 で終わること。
fn unit(name: &str, opt: &str, checked: bool) {
    let exe = compile(name, opt, checked);
    let out = run(&exe, &[], b"");
    assert_eq!(
        out.code,
        Some(0),
        "{name} が失敗しました:\n{}{}",
        out.stdout,
        out.stderr
    );
}

/// 未定義動作（符号つきの桁あふれ、範囲外のシフト、__builtin_clz(0) など）がないことを UBSan で確かめる。
fn unit_ubsan(name: &str, checked: bool) {
    let exe = compile_with(
        name,
        "O1",
        checked,
        &["-fsanitize=undefined,builtin", "-fno-sanitize-recover=all"],
        "-ubsan",
    );
    let out = run(&exe, &[], b"");
    assert_eq!(
        out.code,
        Some(0),
        "{name}（UBSan）が失敗しました:\n{}{}",
        out.stdout,
        out.stderr
    );
    assert_eq!(out.stderr, "");
}

/// 単体テストの名前ごとに、4通りと UBSan の2通りのテストを作る。
macro_rules! unit_tests {
    ($file:literal, $checked_o0:ident, $unchecked_o0:ident, $checked_o2:ident, $unchecked_o2:ident, $ubsan_checked:ident, $ubsan_unchecked:ident) => {
        #[test]
        fn $checked_o0() {
            unit($file, "O0", true);
        }
        #[test]
        fn $unchecked_o0() {
            unit($file, "O0", false);
        }
        #[test]
        fn $checked_o2() {
            unit($file, "O2", true);
        }
        #[test]
        fn $unchecked_o2() {
            unit($file, "O2", false);
        }
        #[test]
        fn $ubsan_checked() {
            unit_ubsan($file, true);
        }
        #[test]
        fn $ubsan_unchecked() {
            unit_ubsan($file, false);
        }
    };
}

unit_tests!(
    "runtime_test",
    unit_checked_o0,
    unit_unchecked_o0,
    unit_checked_o2,
    unit_unchecked_o2,
    unit_ubsan_checked,
    unit_ubsan_unchecked
);
unit_tests!(
    "containers_test",
    containers_checked_o0,
    containers_unchecked_o0,
    containers_checked_o2,
    containers_unchecked_o2,
    containers_ubsan_checked,
    containers_ubsan_unchecked
);

unit_tests!(
    "object_test",
    object_checked_o0,
    object_unchecked_o0,
    object_checked_o2,
    object_unchecked_o2,
    object_ubsan_checked,
    object_ubsan_unchecked
);

#[test]
fn overflow_message() {
    let exe = compile("overflow_message", "O0", true);
    let out = run(&exe, &[], b"");
    assert_eq!(out.stderr, "x.pto:7: 実行時エラー: 整数があふれました\n");
    assert_eq!(out.code, Some(1));
    assert_eq!(out.stdout, "");
}

/// cases.cpp の実行ファイル。run は POTTO_CHECKED=1 と -O0、build は POTTO_CHECKED=0 と -O2。
fn cases(checked: bool) -> &'static Path {
    static RUN: OnceLock<PathBuf> = OnceLock::new();
    static BUILD: OnceLock<PathBuf> = OnceLock::new();
    if checked {
        RUN.get_or_init(|| compile("cases", "O0", true))
    } else {
        BUILD.get_or_init(|| compile("cases", "O2", false))
    }
}

#[derive(Clone, Copy, Debug)]
enum Want {
    /// `c.pto:3: 実行時エラー: {0}` で止まる。標準出力はそれまでに出した `{1}`。
    Fail(&'static str, &'static str),
    /// 行がわからない（`cur_line` が 0）ので、`c.pto: 実行時エラー: {0}` で止まる。
    FailNoLine(&'static str),
    /// 終了コード 0 で終わり、標準出力が `{0}` になる。
    Out(&'static str),
    /// 終了コード `{0}` で終わり、標準出力が `{1}` になる。
    Exit(i32, &'static str),
    /// この組み合わせでは動かさない（検査を外した範囲外の添字は未定義動作）。
    Skip,
}
use Want::{Exit, Fail, FailNoLine, Out, Skip};

const ZERO: &str = "0 で割りました";
const OVERFLOW: &str = "整数があふれました";
const EOF: &str = "入力が足りません";
const NO_MEMORY: &str = "メモリが足りません";

/// (ケース名, 標準入力, run での結果, build での結果)
const CASES: &[(&str, &str, Want, Want)] = &[
    // 0 での割り算は、build でも止まる。
    ("floordiv_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("zero_div_no_line", "", FailNoLine(ZERO), FailNoLine(ZERO)),
    ("mod_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("truediv_int_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("truediv_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("truediv_neg_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("ffloordiv_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("fmod_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("fpow_zero_negative", "", Fail(ZERO, ""), Fail(ZERO, "")),
    ("pow_mod_zero", "", Fail(ZERO, ""), Fail(ZERO, "")),
    // Python で例外になるものは、build でも止まる。
    (
        "pow_mod_no_inverse",
        "",
        Fail("pow の逆元がありません", ""),
        Fail("pow の逆元がありません", ""),
    ),
    (
        "ipow_negative",
        "",
        Fail("int の負の指数は使えません（float にしてください）", ""),
        Fail("int の負の指数は使えません（float にしてください）", ""),
    ),
    (
        "range_step_zero",
        "",
        Fail("range の step に 0 は使えません", ""),
        Fail("range の step に 0 は使えません", ""),
    ),
    (
        "lshift_negative",
        "",
        Fail("負の数でシフトできません", ""),
        Fail("負の数でシフトできません", ""),
    ),
    (
        "rshift_negative",
        "",
        Fail("負の数でシフトできません", ""),
        Fail("負の数でシフトできません", ""),
    ),
    (
        "int_from_str_bad",
        "",
        Fail("\"x\" は整数として読めません", ""),
        Fail("\"x\" は整数として読めません", ""),
    ),
    (
        "int_from_str_spaces",
        "",
        Fail("\" 1 2 \" は整数として読めません", ""),
        Fail("\" 1 2 \" は整数として読めません", ""),
    ),
    (
        "int_base_bad",
        "",
        Fail(
            "int の基数 37 が範囲外です（0 か 2 から 36 にしてください）",
            "",
        ),
        Fail(
            "int の基数 37 が範囲外です（0 か 2 から 36 にしてください）",
            "",
        ),
    ),
    (
        "float_from_str_bad",
        "",
        Fail("\"1e\" は小数として読めません", ""),
        Fail("\"1e\" は小数として読めません", ""),
    ),
    (
        "int_from_nan",
        "",
        Fail("nan は整数にできません", ""),
        Fail("nan は整数にできません", ""),
    ),
    (
        "int_from_inf",
        "",
        Fail("inf は整数にできません", ""),
        Fail("inf は整数にできません", ""),
    ),
    (
        "int_from_neg_inf",
        "",
        Fail("-inf は整数にできません", ""),
        Fail("-inf は整数にできません", ""),
    ),
    (
        "fpow_complex",
        "",
        Fail("負の数を小数で累乗できません", ""),
        Fail("負の数を小数で累乗できません", ""),
    ),
    (
        "fpow_overflow",
        "",
        Fail("小数があふれました", ""),
        Fail("小数があふれました", ""),
    ),
    (
        "ord_two",
        "",
        Fail("ord には1文字の文字列を渡してください", ""),
        Fail("ord には1文字の文字列を渡してください", ""),
    ),
    (
        "ord_empty",
        "",
        Fail("ord には1文字の文字列を渡してください", ""),
        Fail("ord には1文字の文字列を渡してください", ""),
    ),
    (
        "ord_broken",
        "",
        Fail("ord には1文字の文字列を渡してください", ""),
        Fail("ord には1文字の文字列を渡してください", ""),
    ),
    (
        "chr_big",
        "",
        Fail("chr の引数 1114112 が範囲外です", ""),
        Fail("chr の引数 1114112 が範囲外です", ""),
    ),
    (
        "chr_negative",
        "",
        Fail("chr の引数 -1 が範囲外です", ""),
        Fail("chr の引数 -1 が範囲外です", ""),
    ),
    // 桁あふれは run だけ止まる。build では 2**64 を法として巻き戻る。
    (
        "add_overflow",
        "",
        Fail(OVERFLOW, ""),
        Out("-9223372036854775808\n"),
    ),
    (
        "sub_overflow",
        "",
        Fail(OVERFLOW, ""),
        Out("9223372036854775807\n"),
    ),
    ("mul_overflow", "", Fail(OVERFLOW, ""), Out("0\n")),
    (
        "neg_overflow",
        "",
        Fail(OVERFLOW, ""),
        Out("-9223372036854775808\n"),
    ),
    (
        "abs_overflow",
        "",
        Fail(OVERFLOW, ""),
        Out("-9223372036854775808\n"),
    ),
    (
        "floordiv_overflow",
        "",
        Fail(OVERFLOW, ""),
        Out("-9223372036854775808\n"),
    ),
    ("mod_min_minus_one", "", Out("0\n"), Out("0\n")),
    (
        "ipow_overflow",
        "",
        Fail(OVERFLOW, ""),
        Out("-9223372036854775808\n"),
    ),
    (
        "lshift_overflow",
        "",
        Fail(OVERFLOW, ""),
        Out("-4611686018427387904\n"),
    ),
    ("lshift_overflow_big", "", Fail(OVERFLOW, ""), Out("0\n")),
    // 入力や float から int に変えた値があふれるときは、build でも止まる（黙って違う値を読まない）。
    (
        "int_from_str_overflow",
        "",
        Fail(OVERFLOW, ""),
        Fail(OVERFLOW, ""),
    ),
    (
        "int_from_float_overflow",
        "",
        Fail(OVERFLOW, ""),
        Fail(OVERFLOW, ""),
    ),
    (
        "input",
        "9223372036854775808 1",
        Fail(OVERFLOW, ""),
        Fail(OVERFLOW, ""),
    ),
    // 範囲外の添字と assert は run だけ検査する。
    (
        "index_out_of_range",
        "",
        Fail("添字 3 は長さ 3 の文字列の範囲外です", ""),
        Skip,
    ),
    (
        "index_negative_out_of_range",
        "",
        Fail("添字 -4 は長さ 3 の文字列の範囲外です", ""),
        Skip,
    ),
    (
        "assert_plain",
        "",
        Fail("assert が失敗しました", ""),
        Out("ok\n"),
    ),
    (
        "assert_msg",
        "",
        Fail("assert が失敗しました：x は 0 です", ""),
        Out("ok\n"),
    ),
    (
        "assert_lazy",
        "",
        Fail("assert が失敗しました：後で作る", ""),
        Out("ok\n"),
    ),
    // 出力は、失敗・exit・終わりの前に送り出す。
    (
        "flush_on_fail",
        "",
        Fail(ZERO, "partial\n"),
        Fail(ZERO, "partial\n"),
    ),
    ("exit_code", "", Exit(3, "bye\n"), Exit(3, "bye\n")),
    ("exit_wrap", "", Exit(3, ""), Exit(3, "")),
    // C++ の例外（メモリの確保の失敗など）は、異常終了ではなく実行時エラーにする。
    ("repeat_huge", "", Fail(NO_MEMORY, ""), Fail(NO_MEMORY, "")),
    // 何も指さない変数のフィールドは、検査を外した build では読めない（未定義動作）ので動かさない。
    (
        "unset_object",
        "",
        Fail("オブジェクトを入れる前の変数を使いました", ""),
        Skip,
    ),
    (
        "throw_bad_alloc",
        "",
        Fail(NO_MEMORY, ""),
        Fail(NO_MEMORY, ""),
    ),
    ("print", "", Out(PRINT_OUT), Out(PRINT_OUT)),
    // 入力。CRLF の行、最後に改行がない行、トークンの後の行。
    (
        "input",
        "3 4\r\nhello\r\nlast",
        Out("3\n4\nhello\nlast\n"),
        Out("3\n4\nhello\nlast\n"),
    ),
    ("input", "3", Fail(EOF, ""), Fail(EOF, "")),
    ("input", "", Fail(EOF, ""), Fail(EOF, "")),
    (
        "input",
        "x 4\n",
        Fail("\"x\" は整数として読めません", ""),
        Fail("\"x\" は整数として読めません", ""),
    ),
    (
        "input_repr",
        "a\r\n\r\n\n  x \nlast",
        Fail(EOF, INPUT_REPR_OUT),
        Fail(EOF, INPUT_REPR_OUT),
    ),
    (
        "input_token_then_lines",
        "5 \t\r\n  y\r\n",
        Fail(EOF, "5\n'  y'\n"),
        Fail(EOF, "5\n'  y'\n"),
    ),
    (
        "input_token_then_lines",
        "1 rest \nnext",
        Fail(EOF, "1\n' rest '\n'next'\n"),
        Fail(EOF, "1\n' rest '\n'next'\n"),
    ),
    (
        "input_token_then_lines",
        "7",
        Fail(EOF, "7\n"),
        Fail(EOF, "7\n"),
    ),
    (
        "input_token_then_lines",
        "7\n\nz",
        Fail(EOF, "7\n''\n'z'\n"),
        Fail(EOF, "7\n''\n'z'\n"),
    ),
    (
        "input_tokens",
        "1.5 -0.0\tinf\n\n 1_0 abc\r\n-7",
        Out("1.5\n-0.0\ninf\n10\nabc\n-7\n"),
        Out("1.5\n-0.0\ninf\n10\nabc\n-7\n"),
    ),
    ("input_mixed", MIXED_IN, Out(MIXED_OUT), Out(MIXED_OUT)),
];

/// input_mixed の入力と出力。トークンと行を交互に読む。
const MIXED_IN: &str = "12 \r\nab c\r\n 3\n4 x y\n\nlast";
const MIXED_OUT: &str = "12\n'ab c'\n3\n4\n' x y'\n''\n'last'\n";

/// python3 -c 'print(1, 2.5, True, None, "s", (1, "a")); ...' と同じ出力。
const PRINT_OUT: &str = "1 2.5 True None s (1, 'a')\n\
0, -0.0, 1e+16, 1e-05!\n\
\n\
a-bc\n\
() | ((),) | (1, (2.5, 'x')) | (True, None, -0.0) | (\"it's\",)\n\
-9223372036854775808 9223372036854775807 False\n";

const INPUT_REPR_OUT: &str = "'a'\n''\n''\n'  x '\n'last'\n";

fn check_cases(checked: bool) {
    let exe = cases(checked);
    let mut errors = Vec::new();
    for &(name, stdin, run_want, build_want) in CASES {
        let want = if checked { run_want } else { build_want };
        let (code, stdout, stderr) = match want {
            Fail(msg, stdout) => (1, stdout, format!("c.pto:3: 実行時エラー: {msg}\n")),
            FailNoLine(msg) => (1, "", format!("c.pto: 実行時エラー: {msg}\n")),
            Out(stdout) => (0, stdout, String::new()),
            Exit(code, stdout) => (code, stdout, String::new()),
            Skip => continue,
        };
        let out = run(exe, &[name], stdin.as_bytes());
        if out.code != Some(code) || out.stdout != stdout || out.stderr != stderr {
            errors.push(format!(
                "{name}（入力 {stdin:?}）: 終了コード {:?}、標準出力 {:?}、標準エラー {:?}（期待は {code}、{stdout:?}、{stderr:?}）",
                out.code, out.stdout, out.stderr
            ));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn cases_run() {
    check_cases(true);
}

#[test]
fn cases_build() {
    check_cases(false);
}

/// 入力と出力のバッファの境目をまたぐ大きな入出力。
#[test]
fn big_input_and_output() {
    for checked in [true, false] {
        let n = 40000;
        let mut stdin = format!("{n}\n");
        for _ in 0..n {
            stdin.push_str("12 ");
        }
        stdin.push('\n');
        stdin.push_str(&"y".repeat(100000));
        stdin.push_str("\r\nlast\n");
        let out = run(cases(checked), &["input_big"], stdin.as_bytes());
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        assert_eq!(out.stdout, format!("{}\n100000\nlast\n", 12 * n));

        let out = run(cases(checked), &["print_many"], b"");
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        let mut want = String::new();
        for i in 0..100000 {
            want.push_str(&format!("{i}\n"));
        }
        want.push_str(&"x".repeat(200000));
        want.push_str("\nend\n");
        assert!(out.stdout == want, "print_many の出力が違います");
    }
}

/// 入力が1バイトずつ届いても（read(2) が1バイトずつ返しても）、まとめて届いたときと同じに読む。
#[test]
fn dripped_input() {
    for checked in [true, false] {
        let mut child = Command::new(cases(checked))
            .arg("input_mixed")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            for &b in MIXED_IN.as_bytes() {
                if pipe.write_all(&[b]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let out = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout), MIXED_OUT);
    }
}

/// 標準出力がノンブロッキングでパイプが詰まっても、出力を捨てずに書き切る。
#[test]
fn nonblocking_output() {
    for checked in [true, false] {
        let child = Command::new(cases(checked))
            .arg("nonblocking_output")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // 読まずに待って、パイプを詰まらせる。
        std::thread::sleep(Duration::from_millis(300));
        let out = child.wait_with_output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let mut want = String::new();
        for i in 0..200000 {
            want.push_str(&format!("{i}\n"));
        }
        want.push_str("end\n");
        assert!(
            out.stdout == want.as_bytes(),
            "出力が欠けました（{} バイト、期待は {} バイト）",
            out.stdout.len(),
            want.len()
        );
    }
}

/// 標準入力がノンブロッキングでも、まだ届いていない入力を入力の終わりと取り違えない。
#[test]
fn nonblocking_input() {
    for checked in [true, false] {
        let mut child = Command::new(cases(checked))
            .arg("nonblocking_input")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let _ = pipe.write_all(b"21\n");
        drop(pipe);
        let out = child.wait_with_output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
    }
}

/// 出力してから入力を待つとき、flush を書かなくても出力が相手に届く。
#[test]
fn interactive_flush() {
    for checked in [true, false] {
        let mut child = Command::new(cases(checked))
            .arg("interactive")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let Ok(first) = rx.recv_timeout(Duration::from_secs(10)) else {
            let _ = child.kill();
            panic!("入力を待つ前に ? が送り出されませんでした");
        };
        assert_eq!(first, "?\n");
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"21\n").unwrap();
        drop(stdin);
        let second = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("答えが返ってきませんでした");
        assert_eq!(second, "42\n");
        assert!(child.wait().unwrap().success());
    }
}

fn deep_recursion(opt: &str, checked: bool) {
    let exe = compile("deep_recursion", opt, checked);
    let out = run(&exe, &[], b"");
    assert_eq!(out.code, Some(0), "深い再帰で落ちました: {}", out.stderr);
    assert_eq!(out.stdout, "500000500000\n");
}

#[test]
fn deep_recursion_run() {
    deep_recursion("O0", true);
}

#[test]
fn deep_recursion_build() {
    deep_recursion("O2", false);
}
