# potto 骨組み 実装計画（第1段階の計画1）

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 整数・浮動小数・真偽値・文字列・タプルと関数だけを使う potto のプログラムを、`potto run` で実行し、`potto build` で AtCoder に出せる C++ に変換できるようにする。

**Architecture:** 1つの Rust クレート `potto` に、字句解析 → 構文解析 → 名前解決 → 型推論 → C++ 生成の段を並べる。各段は、前の段の出力（AST と、AST の `NodeId` に紐づく表）だけを受け取る。ランタイムは `runtime/` の C++ ヘッダーで、`include_str!` でバイナリに埋め込む。`run` はランタイムを事前コンパイルしたヘッダーにして g++ を呼び、`build` はランタイムを出力に貼り込む。

**Tech Stack:** Rust 2024（rustc 1.95.0）、clap 4、unicode-width、sha2、anyhow、libtest-mimic（テスト）、g++ 15.2.0、Python 3（比較テスト）

**Spec:** `docs/superpowers/specs/2026-12-05-potto-design.md`

## この計画の範囲

設計書の第1段階は大きいので、6つの計画に分ける。これはその1つ目である。計画2以降は、前の計画を終えてから書く。

| 計画 | 中身 |
| --- | --- |
| 1. 骨組み（この計画） | 字句解析から C++ 生成までの全段、CLI（`run`・`build`・`check`）、ランタイムの土台、テストの仕組み。値は `int`・`float`・`bool`・`str`・`None`・タプル。構文解析器だけは、第1段階の構文を `class` 以外すべて読む |
| 2. コンテナ | リスト・辞書・集合、内包表記、スライス、無名関数、`sorted`、f 文字列、文字列のメソッド、`input:` の配列とタプル、入れ子の `def` と `nonlocal`、参照の共有 |
| 3. クラス | Python の `class`（参照で共有、dataclass の形、特殊メソッド、書き換えないクラスを値の構造体にする最適化） |
| 4. ライブラリと INF | `collections`・`Heap`・`bisect`・`math`・`itertools`・`functools.cache`・`random`・`string`、`INF`（`range(INF)` の終わりのないループを含む）、ランタイムの部品選び、残りの実行時検査と Python の手癖への案内 |
| 5. VSCode | ハイライト、`potto lsp` による赤線 |
| 6. 受け入れ | ABC の A〜D 40問、コンパイル時間の測り直しと調整 |

この計画を終えると、ABC の A 問題のうち、リストを使わないもの（整数や文字列を読んで計算し、出力するもの）が解ける。

この計画で扱わない構文（リスト、内包表記、無名関数、f 文字列など）は、構文解析までは通し、型検査で `{what} にはまだ対応していません` のエラーにする。

## Global Constraints

- Rust は edition 2024、rustc 1.95.0。クレート名とバイナリ名は `potto`。リポジトリ直下に1クレートとして置く。
- 依存は `clap`（derive）、`unicode-width`、`sha2`、`anyhow`。テスト用に `libtest-mimic`。ほかを足すときは理由をコミットメッセージに書く。
- 生成する C++ は `-std=gnu++23` で、AtCoder の「C++23 (GCC 15.2.0)」向けである。`build` の出力は `g++ -std=gnu++23 -O2 -Wall -Wextra -Werror -pthread` で通ること。
- 利用者に見せる文はすべて日本語で、下の「メッセージ」の文言をそのまま使う。文言は `src/msg.rs` の関数にまとめ、ほかの場所に直接書かない。
- g++ のエラーを利用者に見せない。g++ が失敗したら内部エラーとして扱う（Task 12）。
- Python と意味を変えない。変えるのは設計書の「Python から変えるところ」だけである。迷ったら `python3` で実際の挙動を確かめる。
- ライセンスは CC0 1.0 で、ランタイムを含むすべてのファイルが対象である。
- 問題文と入出力例（AtCoder の著作物）はリポジトリに入れない。テストの入力は自作する。
- コミットメッセージは `prefix: 日本語の内容` とする（prefix は feat、fix、test、docs、chore、refactor）。末尾に `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` を付ける。
- 版は `0.1.0` で、`env!("CARGO_PKG_VERSION")` から読む。
- `str` はバイト列として扱う（設計者の判断）。日本語などの ASCII 以外の文字は、リテラル・連結・出力では問題なく使えるが、`len`・添字・`for` では1バイトずつ数える。AtCoder の入力は ASCII なので、この計画ではこれで足りる。`ord` と `chr` だけは UTF-8 の1文字を扱う。

## メッセージ

コンパイル時（`src/msg.rs`）。`{}` は埋め込む値である。

| 関数 | 文言 |
| --- | --- |
| `undefined(name)` | `{name} は定義されていません` |
| `out_of_block(name, kind)` | `{name} は {kind} の中でしか使えません`（kind は `for`・`while`・`if`）。副ラベル `ここで作られています` |
| `partial_branch(name)` | `{name} は if の一部の枝でしか作られていません`。ヒント `すべての枝で代入するか、if の前で作ってください` |
| `local_before_assign(name, line)` | `{name} はこの関数の変数です（{line}行目で代入しています）`。ヒント `外の {name} を書き換えるなら、関数の先頭に global {name} と書いてください` |
| `type_mismatch(expected, actual)` | `型が合いません：{expected} と {actual}`。主ラベル `ここで {actual} として使っています`、副ラベル `ここで {expected} になっています` |
| `type_change(name, old, new)` | `{name} は {old} の変数なので、{new} は入れられません`。ヒント `別の名前の変数を使ってください` |
| `op_types(op, l, r)` | `{op} は {l} と {r} の組み合わせに使えません`（単項なら `{op} は {l} に使えません`） |
| `int_literal_too_big()` | `整数が大きすぎます（64 ビットに収まりません）` |
| `lambda_habit()` | `lambda は使えません`。ヒント `x => x * 2 のように書きます` |
| `ternary_habit()` | `a if c else b の形は使えません`。ヒント `if c: a else: b のように書きます` |
| `unsupported(what)` | `{what} にはまだ対応していません` |
| `not_allowed(what)` | `{what} は使えません` |
| `unknown_module(name)` | `{name} は使えません` |
| `no_return_path(ret)` | `型が合いません：{ret} と None`。ラベル（関数の最後の文）`ここで関数が終わると None を返します` |
| `unresolved()` | `型が決まりません` |
| `tab_indent()` | `インデントにタブは使えません` |
| `bad_dedent()` | `インデントの深さが合いません` |
| `expected_block()` | `インデントされたブロックがありません` |
| `syntax(detail)` | `書き方が正しくありません：{detail}` |
| `unterminated_string()` | `文字列が閉じていません` |
| `bad_char(ch)` | `使えない文字です：{ch}` |
| `arg_count(func, expected, actual)` | `{func} の引数の数が合いません（{expected} 個のところに {actual} 個）` |
| `unknown_kw(func, kw)` | `{func} に {kw} という引数はありません` |
| `redefined_func(name)` | `{name} はすでに関数として定義されています` |
| `mixed_minmax()` | `min と max には int と float を混ぜて渡せません` |
| `default_not_const()` | `既定値には定数しか書けません` |
| `tuple_index(i, n)` | `添字 {i} は長さ {n} のタプルの範囲外です` |
| `bad_input_type(name)` | `input: に書ける型ではありません：{name}` |
| `return_outside()` | `関数の外では return は使えません` |
| `inclusive_misplaced()` | `= を付けられるのは range の始まりと終わりだけです` |

`unsupported(what)` の `what` には次の語を使う：`リスト`、`辞書`、`集合`、`内包表記`、`無名関数`、`スライス`、`f 文字列`、`* による展開`、`デコレータ`、`入れ子の def`、`nonlocal`、`class`、`関数を値として使うこと`、`is`、`del`、`この型注釈`、`この for`、`この添字`、`このメソッド`。`not_allowed(what)` には `try`、`with`、`yield`、`raise`、`async`、`await`、`while の else`、`for の else` を使う。

実行時（ランタイム）。標準エラーに `{file}:{line}: 実行時エラー: {message}` を出し、終了コード 1 で終わる。

| 場面 | message |
| --- | --- |
| 整数の桁あふれ | `整数があふれました` |
| 0 での割り算と剰余 | `0 で割りました` |
| 文字列の範囲外の添字 | `添字 {i} は長さ {n} の範囲外です` |
| 入力の終わり | `入力が足りません` |
| 整数への変換の失敗 | `"{s}" は整数として読めません` |
| 小数への変換の失敗 | `"{s}" は小数として読めません` |
| `int ** 負の数` | `int の負の指数は使えません（float にしてください）` |
| `range` の step が 0 | `range の step に 0 は使えません` |
| 負のシフト量 | `負の数でシフトできません` |
| `ord` に1文字以外 | `ord には1文字の文字列を渡してください` |
| `chr` の範囲外 | `chr の引数 {i} が範囲外です` |
| 無限大・NaN の整数化 | `{x} は整数にできません` |
| `assert` の失敗 | `assert が失敗しました`（メッセージがあれば `assert が失敗しました：{msg}`） |

CLI（`potto` 自体）：

| 場面 | 文言 |
| --- | --- |
| g++ が見つからない | `g++ が見つかりません。g++ を入れるか、環境変数 POTTO_CXX で場所を指定してください` |
| 内部エラー | 1行目 `potto の内部エラーです。生成した C++ と g++ の出力を保存しました。`、続けて保存した2つのファイルのパスを1行ずつ（行頭に空白2つ） |
| ファイルが読めない | `{path} を読めません：{io エラー}` |

## Review Focus

1. 負の数の `//` と `%`、`2**63` 付近の桁あふれ。Python と同じ値になり、あふれは `run` で止まること（Task 10 の `int_semantics`、Task 11 の `arith`・`err_overflow`）。
2. 浮動小数の表示。`1e16`・`1e-05`・`-0.0`・`3.0`・`1/3` が Python の `print` と同じ文字列になること（Task 10 の `float_repr`、Task 11 の `arith`）。
3. 入力の端。CRLF の入力、最後の改行がない入力、`input:` でトークンを読んだ後の `input()` が Python と同じ値を読むこと（Task 11 の `input_lines`・`input_block`）。
4. インタラクティブ問題。`flush` を書かずに出力してから入力を待っても止まらないこと（Task 12 の `interactive_flush`）。
5. 深い再帰。深さ 10^6 の再帰が `run` でも `build` でも落ちないこと（Task 11 の `deep_recursion`）。

---

### Task 1: リポジトリの土台とソースの位置

**Files:**
- Create: `Cargo.toml`、`LICENSE`、`README.md`、`.gitignore`、`src/lib.rs`、`src/main.rs`、`src/source.rs`

**Interfaces:**
- Produces（`src/source.rs`）:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span { pub start: u32, pub end: u32 }   // text のバイト位置。end は含まない
impl Span {
    pub fn new(start: usize, end: usize) -> Span;
    pub fn to(self, other: Span) -> Span;          // 両方を覆う範囲
}
pub struct SourceFile { pub name: String, pub text: String, /* 行頭の位置（非公開） */ }
impl SourceFile {
    pub fn new(name: &str, text: &str) -> SourceFile; // 先頭の BOM を除き、CRLF と CR を LF にそろえる
    pub fn line_col(&self, offset: usize) -> (usize, usize); // 1 始まり。列は文字数で数える
    pub fn line_text(&self, line: usize) -> &str;     // 改行を含まない
    pub fn slice(&self, span: Span) -> &str;
}
```

- [ ] **Step 1: クレートを作る**

`cargo init --lib --name potto` の後、`src/main.rs` を足す（中身は Task 12 まで `fn main() {}`）。`Cargo.toml` は edition 2024、`version = "0.1.0"`、`license = "CC0-1.0"`、依存は Global Constraints の5つ。`.gitignore` は `/target`。`LICENSE` は `curl -fsSL https://creativecommons.org/publicdomain/zero/1.0/legalcode.txt -o LICENSE` で取り、1行目が `Creative Commons Legal Code` で `CC0 1.0 Universal` を含むことを確かめる。`README.md` は「AtCoder 向けに、Python のように書いて C++ に変換する言語。開発中。CC0。」の3点だけ書く。

- [ ] **Step 2: 失敗するテストを書く**（`src/source.rs` の `#[cfg(test)]`）

```rust
#[test]
fn normalizes_newlines() {
    let s = SourceFile::new("a.pto", "\u{feff}a\r\nb\rc");
    assert_eq!(s.text, "a\nb\nc");
}
#[test]
fn line_col_counts_chars() {
    let s = SourceFile::new("a.pto", "x = 1\ns = \"あい\" + y\n");
    let off = s.text.find('y').unwrap();
    assert_eq!(s.line_col(off), (2, 12));
    assert_eq!(s.line_text(2), "s = \"あい\" + y");
}
#[test]
fn last_line_without_newline() {
    let s = SourceFile::new("a.pto", "a\nbc");
    assert_eq!(s.line_col(3), (2, 2));
    assert_eq!(s.line_text(2), "bc");
}
```

- [ ] **Step 3: 失敗を確かめる** — `cargo test source`。コンパイルエラーで失敗する。
- [ ] **Step 4: 実装する** — 行頭のバイト位置の表を作り、`line_col` は二分探索で行を求める。
- [ ] **Step 5: 通ることを確かめる** — `cargo test source` が通る。
- [ ] **Step 6: コミット** — `chore: Rust クレートの土台とソースの位置の扱いを作る`

---

### Task 2: 診断と、その表示

**Files:**
- Create: `src/diag.rs`、`src/msg.rs`

**Interfaces:**
- Consumes: `Span`、`SourceFile`（Task 1）
- Produces（`src/diag.rs`）:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity { Error, Warning }
#[derive(Clone, Debug, PartialEq)]
pub struct Label { pub span: Span, pub message: String, pub primary: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic { pub severity: Severity, pub message: String, pub labels: Vec<Label>, pub help: Option<String> }
impl Diagnostic {
    pub fn error(message: impl Into<String>, span: Span) -> Diagnostic;   // 文言なしの主ラベルを1つ持つ
    pub fn warning(message: impl Into<String>, span: Span) -> Diagnostic;
    pub fn primary_label(self, message: impl Into<String>) -> Diagnostic;
    pub fn label(self, span: Span, message: impl Into<String>) -> Diagnostic; // 副ラベルを足す
    pub fn help(self, message: impl Into<String>) -> Diagnostic;
    pub fn primary_span(&self) -> Span;
}
pub fn render(d: &Diagnostic, src: &SourceFile) -> String;        // 末尾は改行
pub fn render_all(ds: &[Diagnostic], src: &SourceFile) -> String; // 主ラベルの位置順。間に空行
pub fn has_errors(ds: &[Diagnostic]) -> bool;
```

- `src/msg.rs`: 「メッセージ」の表のコンパイル時の文言を返す関数（`pub fn undefined(name: &str) -> String` など）。この Task では表のすべての関数を作る。ヒントとラベルの文言は `pub fn partial_branch_help() -> String` のように別の関数にする。

表示の形（G は行番号の桁数ぶんの空白）:

```
{file}:{line}:{col}: {エラー|警告}: {message}
{G} |
{lineno} | {その行のソース}
{G} | {空白}{印} {ラベルの文言}
{G} = ヒント: {help}
```

- ラベルのある行だけを行番号順に出す。同じ行に複数のラベルがあれば、ソースの行は1回だけ出し、印の行を列の順にラベルの数だけ出す。
- 印は主ラベルが `^`、副ラベルが `-` で、ラベルの範囲の表示幅ぶん並べる（最低1つ）。範囲が行をまたぐときは、その行の終わりまで。
- 空白と印の幅は `unicode-width` の表示幅で数える。全角文字は2である。
- ラベルの文言が空なら、印の後の空白も付けない。

- [ ] **Step 1: 失敗するテストを書く**

```rust
#[test]
fn renders_two_lines() {
    let src = SourceFile::new("main.pto", "x = 1\ny = x + \"a\"\n");
    let d = Diagnostic::error("型が合いません：int と str", span_of(&src, "\"a\""))
        .primary_label("ここで str として使っています")
        .label(span_of(&src, "1"), "ここで int になっています");
    assert_eq!(render(&d, &src),
"main.pto:2:9: エラー: 型が合いません：int と str
  |
1 | x = 1
  |     - ここで int になっています
2 | y = x + \"a\"
  |         ^^^ ここで str として使っています
");
}
#[test]
fn wide_chars_and_help() {
    let src = SourceFile::new("main.pto", "s = \"あい\" + 1\n");
    let d = Diagnostic::warning("テスト", span_of(&src, "1")).help("ヒントです");
    assert_eq!(render(&d, &src),
"main.pto:1:12: 警告: テスト
  |
1 | s = \"あい\" + 1
  |              ^
  = ヒント: ヒントです
");
}
#[test]
fn same_line_labels_and_eof_span() { /* 同じ行の2ラベルは印の行が2本。長さ0の範囲（ファイル末尾）は ^ が1つ */ }
```

`span_of(src, needle)` は、テスト用に `needle` の最初の出現の範囲を返す補助関数として同じファイルに書く。

- [ ] **Step 2: 失敗を確かめる** — `cargo test diag`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test diag`
- [ ] **Step 5: コミット** — `feat: 診断と、その表示を作る`

---

### Task 3: 字句解析

**Files:**
- Create: `src/syntax/mod.rs`、`src/syntax/token.rs`、`src/syntax/lexer.rs`

**Interfaces:**
- Consumes: `SourceFile`、`Span`、`Diagnostic`、`msg`
- Produces:

```rust
pub struct Token { pub kind: TokenKind, pub span: Span }
#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Name(String), Int(u128), Float(f64), Str(String), FString(Vec<FStringPiece>),
    Kw(Keyword), Op(Op), Newline, Indent, Dedent, Eof, Error,
}
#[derive(Clone, Debug, PartialEq)]
pub enum FStringPiece {
    Lit(String),
    Expr { text: String, offset: u32, spec: Option<String> }, // offset は text の先頭の、ファイル内のバイト位置
}
pub enum Keyword { Def, Return, If, Elif, Else, While, For, In, Not, And, Or, Is, True, False, None,
    Pass, Break, Continue, Global, Nonlocal, Import, From, As, Assert, Del, Lambda,
    Class, Try, Except, Finally, With, Yield, Async, Await, Raise }
pub enum Op { Plus, Minus, Star, Slash, DoubleSlash, Percent, DoubleStar, LShift, RShift, Amp, Pipe, Caret, Tilde,
    Lt, Gt, Le, Ge, EqEq, NotEq, Assign,
    PlusAssign, MinusAssign, StarAssign, SlashAssign, DoubleSlashAssign, PercentAssign, DoubleStarAssign,
    LShiftAssign, RShiftAssign, AmpAssign, PipeAssign, CaretAssign,
    LParen, RParen, LBracket, RBracket, LBrace, RBrace, Comma, Colon, Semicolon, Dot, Arrow /* -> */, FatArrow /* => */, At }
pub fn lex(src: &SourceFile) -> (Vec<Token>, Vec<Diagnostic>);
impl std::fmt::Display for TokenKind { /* テスト用の短い表記。下記 */ }
```

表記：名前 `$x`、整数 `12`、小数は Rust の `{:?}`（`1.5`、`1000000000.0`）、文字列は Rust の `{:?}`（`"a\n"`）、キーワードと演算子はソースの綴り（`if`、`//=`、`=>`）、`NL`、`INDENT`、`DEDENT`、`EOF`、`ERR`。f 文字列は `fstr(` + 部品を `,` でつないだもの + `)`。部品は、文字列が `{:?}`、式が `{式}` か `{式:書式}`。

決めていること：
- 括弧の中では改行とインデントを無視する。行末の `\` は次の行とつなぐ。
- 空行とコメントだけの行は NEWLINE を出さない。ファイル末尾に改行がなくても NEWLINE を1つ出し、開いているインデントの数だけ DEDENT を出してから EOF。
- インデントにタブがあれば `tab_indent`。戻った深さが以前のどの深さとも合わなければ `bad_dedent`。
- 数：`_` 区切り、`0x`・`0o`・`0b`、`1.`・`.5`・`1e9`（小数）。u128 に収まらない整数は `u128::MAX` にする（範囲のエラーは型検査で出す）。
- 文字列：`'`・`"`・三重引用符、接頭辞 `r`・`f`・`rf`・`fr`（大文字も）。エスケープは `\\ \' \" \n \t \r \0 \xHH \uHHHH`。
- f 文字列の `{{`・`}}` は波括弧そのもの。`{式}` の中の `:` は、括弧の外にある最初のものを書式の区切りとする。
- 識別子は Unicode の文字も使える（`変数`）。

- [ ] **Step 1: 失敗するテストを書く**（`show(src)` はトークンの表記を空白でつなぐ補助関数）

```rust
assert_eq!(show("if a:\n    b\nc\n"), "if $a : NL INDENT $b NL DEDENT $c NL EOF");
assert_eq!(show("f(1,\n  2)\n"), "$f ( 1 , 2 ) NL EOF");
assert_eq!(show("x = 1 + \\\n  2\n"), "$x = 1 + 2 NL EOF");
assert_eq!(show("a\n\n  # c\nb\n"), "$a NL $b NL EOF");
assert_eq!(show("if a:\n  if b:\n    c"), "if $a : NL INDENT if $b : NL INDENT $c NL DEDENT DEDENT EOF");
assert_eq!(show("1_000 0x1f 0b101 0o17 1.5 .5 1e9 2."), "1000 31 5 15 1.5 0.5 1000000000.0 2.0 NL EOF");
assert_eq!(show("'a' \"b\\n\" '''x\ny''' r\"\\d\""), "\"a\" \"b\\n\" \"x\\ny\" \"\\\\d\" NL EOF");
assert_eq!(show("a //= b ** -c => d -> e"), "$a //= $b ** - $c => $d -> $e NL EOF");
assert_eq!(show("f\"{a} x {b:.2f} {{}}\""), "fstr({a},\" x \",{b:.2f},\" {}\") NL EOF");
assert_eq!(show("変数 = 1"), "$変数 = 1 NL EOF");
```

エラーのテスト：`"if a:\n\tb\n"` が `tab_indent`、`"if a:\n    b\n  c\n"` が `bad_dedent`、`"'abc\n"` が `unterminated_string`、`"a $ b"` が `bad_char("$")` の診断を1つずつ出し、そのうえでトークン列が最後まで（`EOF` まで）作られること。f 文字列の式部分の `offset` が、ファイル内の `a` の位置と一致すること。

- [ ] **Step 2: 失敗を確かめる** — `cargo test lexer`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test lexer`
- [ ] **Step 5: コミット** — `feat: 字句解析を作る`

---

### Task 4: AST と式の構文解析

**Files:**
- Create: `src/syntax/ast.rs`、`src/syntax/parser/mod.rs`、`src/syntax/parser/expr.rs`

**Interfaces:**
- Consumes: `lex`、`Token`（Task 3）
- Produces（`src/syntax/ast.rs`。計画全体で使う形なので、この形のまま作る）:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);
pub struct Ident { pub id: NodeId, pub name: String, pub span: Span }
pub struct Module { pub body: Vec<Stmt> }
pub struct Block { pub stmts: Vec<Stmt>, pub span: Span }
pub struct Stmt { pub id: NodeId, pub span: Span, pub kind: StmtKind }
pub enum StmtKind {
    Expr(Expr),
    Assign { targets: Vec<Expr>, value: Expr },              // a = b = 0 は targets が2つ
    AnnAssign { target: Expr, ann: TypeExpr, value: Option<Expr> },
    AugAssign { target: Expr, op: BinOp, value: Expr },
    If { branches: Vec<(Expr, Block)>, orelse: Option<Block> }, // if と elif を順に
    While { cond: Expr, body: Block },
    For { target: Expr, iter: Expr, body: Block },
    Break, Continue, Pass,
    Return(Option<Expr>),
    Def(FuncDef),
    Global(Vec<Ident>), Nonlocal(Vec<Ident>),
    Import { modules: Vec<Ident> },                          // import a.b と from a.b import c は "a.b"
    Assert { test: Expr, msg: Option<Expr> },
    Input(Vec<InputDecl>),
    Error,
}
pub struct FuncDef { pub name: Ident, pub params: Vec<Param>, pub ret: Option<TypeExpr>, pub body: Block, pub decorators: Vec<Expr> }
pub struct Param { pub name: Ident, pub ann: Option<TypeExpr>, pub default: Option<Expr> }
pub struct InputDecl { pub names: Vec<Ident>, pub ty: InputType, pub span: Span }
pub enum InputType { Int, Int1, Float, Str, Array(Box<InputType>, Box<Expr>), Tuple(Vec<InputType>), Error }
pub enum TypeExpr { Name(Ident), Generic(Ident, Vec<TypeExpr>), Error(Span) }
pub struct Expr { pub id: NodeId, pub span: Span, pub kind: ExprKind }
pub enum ExprKind {
    Int(u128), Float(f64), Str(String), Bool(bool), None,
    FString(Vec<FStringPart>),
    Name(String),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>), Or(Box<Expr>, Box<Expr>),
    Compare(Box<Expr>, Vec<(CmpOp, Expr)>),
    IfExpr { branches: Vec<(Expr, Expr)>, orelse: Box<Expr> },
    Lambda { params: Vec<Ident>, body: Box<Expr> },
    Call { func: Box<Expr>, args: Vec<Arg> },
    Attribute(Box<Expr>, Ident),
    Subscript(Box<Expr>, Box<Expr>),
    Slice { lo: Option<Box<Expr>>, hi: Option<Box<Expr>>, step: Option<Box<Expr>> }, // Subscript の添字の中だけ
    Tuple(Vec<Expr>), List(Vec<Expr>), Set(Vec<Expr>), Dict(Vec<(Expr, Expr)>),
    ListComp { elt: Box<Expr>, gens: Vec<Comprehension> },
    SetComp { elt: Box<Expr>, gens: Vec<Comprehension> },
    DictComp { key: Box<Expr>, value: Box<Expr>, gens: Vec<Comprehension> },
    GenExp { elt: Box<Expr>, gens: Vec<Comprehension> },
    Starred(Box<Expr>),
    Error,
}
pub struct Comprehension { pub target: Expr, pub iter: Expr, pub ifs: Vec<Expr> }
pub enum Arg { Positional(Expr), Keyword(Ident, Expr), Star(Expr), Inclusive(Expr) } // Inclusive は =式（終わりを含む range）
pub enum FStringPart { Lit(String), Expr { expr: Expr, spec: Option<String> } }
pub enum UnaryOp { Neg, Pos, Not, Invert }
pub enum BinOp { Add, Sub, Mul, Div, FloorDiv, Mod, Pow, LShift, RShift, BitAnd, BitOr, BitXor }
pub enum CmpOp { Lt, Gt, Le, Ge, Eq, Ne, In, NotIn, Is, IsNot }
pub fn dump_module(m: &Module) -> String;  // 文を1行ずつ、"\n" でつなぐ
pub fn dump_expr(e: &Expr) -> String;
```

- Produces（`src/syntax/parser/mod.rs`）: `pub fn parse(src: &SourceFile) -> (Module, Vec<Diagnostic>)`。字句解析の診断も含めて返す。この Task では、文は「式だけの文」だけを読む（Task 5 で残りを足す）。`NodeId` は1つの `parse` の中で 0 から振る。

式の表記（`dump_expr`）：整数 `1`、小数 `{:?}`、文字列 `{:?}`、名前 `x`、`True`・`False`・`None`、`(+ a b)`（演算子は `+ - * / // % ** << >> & | ^`）、単項 `(neg x)`・`(pos x)`・`(not x)`・`(inv x)`、`(and a b)`・`(or a b)`、比較 `(cmp a < b <= c)`（`in`・`not-in`・`is`・`is-not`）、`(if c a elif d b else e)`、`(lambda (x y) body)`、`(call f a (kw k v) (star s) (incl n))`、`(. a b)`、`(index a i)`、`(slice lo hi step)`（ないものは `_`）、`(tuple a b)`、`(list a b)`、`(set a)`、`(dict (k v) ...)`、`(listcomp elt (for x it (if c)))`（`setcomp`・`dictcomp`・`genexp` も同じ形。dictcomp の要素は `(k v)`）、`(starred x)`、`(fstr "lit" x (fmt y ".2f"))`、`<error>`。

優先順位（低い順）：無名関数、if 式、`or`、`and`、`not`、比較、`|`、`^`、`&`、シフト、`+ -`、`* / // %`、単項 `+ - ~`、`**`（右結合。左の単項より強い）、後置（呼び出し・添字・属性）、原子。

決めていること：
- 無名関数は、式の先頭が `名前 =>`、または対応する `)` の直後が `=>` になる `(` のとき。
- 呼び出しの引数の先頭が `=` なら、`= 式` を `Arg::Inclusive` として読む（設計書の「8. 終わりを含む range」）。どの関数でも構文としては読み、置き場所のエラーは型検査で出す。
- if 式は、式の位置に `if` が来たときである。文の先頭の `if` は if 文（Task 5）。
- 内包表記の `for` の対象と反復対象は、if 式を含まない形（`or` の段）で読む。そうしないと `if` の絞り込みが if 式と混ざる。
- `lambda x: e` は `Lambda` として読み、`lambda_habit` を出す。`a if c else b` は `IfExpr` として読み、`ternary_habit` を出す。後の段が止まらないようにするためである。
- 式の途中で読めなくなったら `syntax` を出し、その部分を `Error` にする。

- [ ] **Step 1: 失敗するテストを書く**（`ex(src)` は1文だけのモジュールを読み、`dump_expr` と診断の文言の列を返す補助関数）

```rust
assert_eq!(ex("1 + 2 * 3").0, "(+ 1 (* 2 3))");
assert_eq!(ex("-2 ** 2").0, "(neg (** 2 2))");
assert_eq!(ex("2 ** -1").0, "(** 2 (neg 1))");
assert_eq!(ex("2 ** 3 ** 2").0, "(** 2 (** 3 2))");
assert_eq!(ex("a < b <= c").0, "(cmp a < b <= c)");
assert_eq!(ex("not a == b").0, "(not (cmp a == b))");
assert_eq!(ex("a and b or c").0, "(or (and a b) c)");
assert_eq!(ex("x in s and y not in t").0, "(and (cmp x in s) (cmp y not-in t))");
assert_eq!(ex("f(1, k=2, *a)").0, "(call f 1 (kw k 2) (star a))");
assert_eq!(ex("range(=n, =1, -1)").0, "(call range (incl n) (incl 1) (neg 1))");
assert_eq!(ex("a.b(c)[d]").0, "(index (call (. a b) c) d)");
assert_eq!(ex("a[::-1]").0, "(index a (slice _ _ (neg 1)))");
assert_eq!(ex("(1,)").0, "(tuple 1)");
assert_eq!(ex("()").0, "(tuple)");
assert_eq!(ex("{}").0, "(dict)");
assert_eq!(ex("[x * 2 for x in a if x > 0]").0, "(listcomp (* x 2) (for x a (if (cmp x > 0))))");
assert_eq!(ex("sum(x for x in a)").0, "(call sum (genexp x (for x a)))");
assert_eq!(ex("(a, b) => a + b").0, "(lambda (a b) (+ a b))");
assert_eq!(ex("f(if c: 1 elif d: 2 else: 3)").0, "(call f (if c 1 elif d 2 else 3))");
assert_eq!(ex("f\"{a} x {b:.2f}\"").0, "(fstr a \" x \" (fmt b \".2f\"))");
assert_eq!(ex("lambda x: x + 1"), ("(lambda (x) (+ x 1))".into(), vec!["lambda は使えません".into()]));
assert_eq!(ex("a if c else b"), ("(if c a else b)".into(), vec!["a if c else b の形は使えません".into()]));
assert_eq!(ex("1 +").0, "(+ 1 <error>)");
```

f 文字列の中の式の `Span` が、ファイル内の位置を指すこと（`FStringPiece::Expr` の `offset` を使う）も1つ確かめる。

- [ ] **Step 2: 失敗を確かめる** — `cargo test parser::expr`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test parser::expr`
- [ ] **Step 5: コミット** — `feat: AST と式の構文解析を作る`

---

### Task 5: 文の構文解析

**Files:**
- Create: `src/syntax/parser/stmt.rs`
- Modify: `src/syntax/parser/mod.rs`、`src/syntax/ast.rs`（文の表記）

**Interfaces:**
- Consumes: Task 4 の AST と式の解析
- Produces: `parse` がすべての文を読む。`dump_module` が文を表記する。

文の表記：`(assign x 1)`、`(assign a b 0)`（最後が値）、`(annassign x int 0)`（値がなければ省く）、`(augassign + x 1)`、`(if c [..] elif d [..] else [..])`、`(while c [..])`、`(for i it [..])`、`(break)`、`(continue)`、`(pass)`、`(return)`・`(return e)`、`(def f (a b:int=1) -> int [..])`（デコレータは `(def @cache f ...)`）、`(global a b)`、`(nonlocal a)`、`(import sys)`、`(assert c)`・`(assert c m)`、`(input (n m: int) (a: [int; n]) (e: [(int1, int1); m]))`、`<error>`。ブロック `[..]` の中は文の表記を空白でつなぐ。型注釈は `int`・`list[int]`・`tuple[int, str]`。式だけの文は式の表記。

決めていること：
- `:` の後が改行ならインデントされたブロック、そうでなければ同じ行の単純な文（`;` 区切り可）。ブロックがなければ `expected_block`。
- 文の途中で読めなくなったら `syntax` を出し、その文を `Error` にして、括弧の外の次の NEWLINE まで読み飛ばす。読み飛ばした後の文は普通に読む。
- `try`・`with`・`yield`・`raise`・`async`・`await` で始まる文、`while`・`for` の `else` は、`not_allowed` を出して、その文とブロックを読み飛ばし `Error` にする。`class` と `del` は `unsupported("class")`・`unsupported("del")` で同じく読み飛ばす（`class` は計画3で読めるようにする）。
- `input` という名前の直後に `:` と NEWLINE が来る文は `input:` ブロックである。各行は `名前, 名前: 型`。型は `int`・`int1`・`float`・`str`・`[型; 式]`・`(型, 型, ...)`。ほかの名前は `bad_input_type` を出して `InputType::Error`。
- 代入先に書けるのは、名前・タプル・リスト（の中身も代入先）・添字・属性。ほかは `syntax("代入できない式です")`。
- `return` は関数の外でも構文としては読む（エラーは名前解決で出す）。

- [ ] **Step 1: 失敗するテストを書く**（`md(src)` は `dump_module` と診断の文言の列を返す補助関数）

```rust
assert_eq!(md("a, b = b, a").0, "(assign (tuple a b) (tuple b a))");
assert_eq!(md("a = b = 0").0, "(assign a b 0)");
assert_eq!(md("x: int = 0\ny: list[int]").0, "(annassign x int 0)\n(annassign y list[int])");
assert_eq!(md("x //= 2").0, "(augassign // x 2)");
assert_eq!(md("if a:\n  x = 1\nelif b:\n  x = 2\nelse:\n  x = 3\n").0,
    "(if a [(assign x 1)] elif b [(assign x 2)] else [(assign x 3)])");
assert_eq!(md("for i, x in enumerate(a): pass").0, "(for (tuple i x) (call enumerate a) [(pass)])");
assert_eq!(md("def f(a, b: int = 1) -> int:\n  return a + b\n").0, "(def f (a b:int=1) -> int [(return (+ a b))])");
assert_eq!(md("@cache\ndef f(n):\n  return n\n").0, "(def @cache f (n) [(return n)])");
assert_eq!(md("from collections import deque, Counter").0, "(import collections)");
assert_eq!(md("assert x > 0, \"m\"").0, "(assert (cmp x > 0) \"m\")");
assert_eq!(md("input:\n  n, m: int\n  a: [int; n]\n  e: [(int1, int1); m]\n  s: str\n").0,
    "(input (n m: int) (a: [int; n]) (e: [(int1, int1); m]) (s: str))");
assert_eq!(md("x = 1; y = 2").0, "(assign x 1)\n(assign y 2)");
assert_eq!(md("class A:\n  pass\nx = 1\n"), ("<error>\n(assign x 1)".into(), vec!["class にはまだ対応していません".into()]));
assert_eq!(md("x = = 1\ny = 2\n").0, "<error>\n(assign y 2)");
assert_eq!(md("if a:\nb\n").1, vec!["インデントされたブロックがありません".to_string()]);
assert_eq!(md("input:\n  n: long\n").1, vec!["input: に書ける型ではありません：long".to_string()]);
```

- [ ] **Step 2: 失敗を確かめる** — `cargo test parser::stmt`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test parser`
- [ ] **Step 5: コミット** — `feat: 文の構文解析を作る`

---

### Task 6: 名前解決

**Files:**
- Create: `src/sema/mod.rs`、`src/sema/builtins.rs`、`src/sema/resolve.rs`

**Interfaces:**
- Consumes: AST（Task 4・5）
- Produces:

```rust
// src/sema/builtins.rs
pub enum Builtin { Print, Input, Int, Float, Str, Bool, Abs, Min, Max, Pow, Divmod, Len, Ord, Chr, Exit, Range }
pub fn builtin_by_name(name: &str) -> Option<Builtin>;   // exit と quit はどちらも Exit
pub enum LibModule { Sys }
pub const KNOWN_MODULES: &[&str] = &["sys", "math", "collections", "heapq", "itertools", "bisect",
    "random", "functools", "string", "typing", "more_itertools", "atcoder", "sortedcontainers"];

// src/sema/resolve.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VarId(pub u32);
pub enum VarKind { Global, Local, Param }
pub enum Owner { Module, Def(NodeId) }      // NodeId は def 文の Stmt.id
pub struct VarInfo { pub name: String, pub kind: VarKind, pub decl: Span, pub owner: Owner }
pub enum Ref { Var(VarId), Func(NodeId), Builtin(Builtin), Module(LibModule) }
pub struct Resolution {
    pub vars: Vec<VarInfo>,                     // VarId の番号順
    pub refs: HashMap<NodeId, Ref>,             // Name 式の id と、def の名前・Param・InputDecl・global の Ident の id
    pub declares: HashSet<NodeId>,              // そこで変数を新しく作る代入先（Name 式・Ident）の id
    pub hoisted: HashMap<NodeId, Vec<VarId>>,   // if 文の id → if の前で作る変数
    pub funcs: Vec<NodeId>,                     // モジュール直下の def 文の id（出現順）
}
pub fn resolve(module: &Module) -> (Resolution, Vec<Diagnostic>);
```

規則（設計書の「1. ブロックスコープ」を、この形で実装する）:
1. 代入（`=`・注釈つき代入・`+=` などの対象、`for` の対象、`input:` の名前）は、今の関数（またはモジュール）の中で外側へ同じ名前の変数を探し、あればそれを書き換え、なければ今のブロックに新しく作る（`declares` に入れる）。注釈だけの `x: int` も変数を作る。
2. `for`・`while`・`if` の各枝の本体は、それぞれ1つのブロックである。ブロックで作った変数を、ブロックの後で読むと `out_of_block`（副ラベルは作った場所）。
3. if 文に `else` があり、ある名前がすべての枝（`if`・各 `elif`・`else`）の本体の直下で作られていれば、その変数は if の外のブロックに属する。1つの `VarId` にまとめ、`hoisted[if 文の id]` に入れる。枝の中の代入は `declares` に入れない。枝の中の if 文から外へ出た変数も「直下で作られた」に数える。一部の枝だけで作った名前を if の後で読むと `partial_branch`。
4. モジュール直下で作った変数は `Global`。`def` の引数は `Param`、`def` の中で作った変数は `Local`。
5. `def` の本体で代入される名前（`global` を書いたものを除く。深いブロックの中も含む）は、その関数の変数である。その名前を、関数の中でまだ作っていない時点で読むと `local_before_assign`（行は関数の中で最初に代入した行）。`+=` は読んでから書くので、外の変数への `+=` もこのエラーになる。
6. `def` の中で、その関数の変数でない名前を読むと、モジュール直下の変数（`def` より下で作るものも含む）、モジュール直下の `def`、組み込み、`sys` の順に探す。モジュール直下のコードでは、その位置より上で作った変数と、すべての `def` を探す。見つからなければ `undefined`。
7. `global x` は、モジュール直下の変数 `x` を指す。なければ `undefined`。
8. モジュール直下の `def` の名前は `Ref::Func`。同じ名前の `def` が2つある、または `def` の名前へ代入すると `redefined_func`。
9. 組み込みの名前は、同じ名前の変数を作ると隠れる（Python と同じ）。
10. `import` と `from ... import` は、モジュール名の先頭（`a.b` なら `a`）が `KNOWN_MODULES` になければ `unknown_module`。それ以外は何もしない。`sys` という名前は、`import` がなくても `Ref::Module(Sys)` になる。
11. 無名関数の引数は本体の中だけ、内包表記の `for` の対象はその内包表記の中だけで使える。
12. `def` の中の `def` は `unsupported("入れ子の def")`、`nonlocal` は `unsupported("nonlocal")`。関数の外の `return` は `return_outside`。

- [ ] **Step 1: 失敗するテストを書く**

`show(src)` は、名前の出現（Name 式と Ident）をソースの順に `名前@行:列=参照` で並べる補助関数である。参照は変数なら `g0`・`l1`・`p2`（種類の頭文字と VarId の番号）、ほかは `func`・`builtin`・`module`。変数を作る場所には `*` を付ける。`hoisted` は、if 文の位置に `if@行:列^[g1]` として並べる。`errs(src)` は診断の文言の列を返す。

```rust
assert_eq!(show("x = 1\nprint(x)\n"), "x@1:1=g0* print@2:1=builtin x@2:7=g0");
assert_eq!(errs("for i in range(3):\n  t = i\nprint(t)\n"), vec!["t は for の中でしか使えません"]);
assert_eq!(errs("for i in range(3):\n  pass\nprint(i)\n"), vec!["i は for の中でしか使えません"]);
assert_eq!(errs("t = 0\nfor i in range(3):\n  t = i\nprint(t)\n"), Vec::<String>::new());
assert_eq!(show("c = 1\nif c:\n  a = 1\nelse:\n  a = 2\nprint(a)\n"),
    "c@1:1=g0* if@2:1^[g1] c@2:4=g0 a@3:3=g1 a@5:3=g1 print@6:1=builtin a@6:7=g1");
assert_eq!(errs("c = 1\nif c:\n  a = 1\nprint(a)\n"), vec!["a は if の一部の枝でしか作られていません"]);
assert_eq!(errs("c = 1\nif c:\n  a = 1\nelif c:\n  a = 2\nprint(a)\n"), vec!["a は if の一部の枝でしか作られていません"]);
assert_eq!(errs("c = 1\nif c:\n  if c:\n    a = 1\n  else:\n    a = 2\nelse:\n  a = 3\nprint(a)\n"), Vec::<String>::new());
assert_eq!(errs("c = 1\nwhile c:\n  w = 1\nprint(w)\n"), vec!["w は while の中でしか使えません"]);
assert_eq!(show("n = 5\ndef f():\n  n = 1\n  return n\n"), "n@1:1=g0* f@2:5=func n@3:3=l1* n@4:10=l1");
assert_eq!(errs("cnt = 0\ndef f():\n  cnt += 1\n"), vec!["cnt はこの関数の変数です（3行目で代入しています）"]);
assert_eq!(errs("cnt = 0\ndef f():\n  global cnt\n  cnt += 1\n"), Vec::<String>::new());
assert_eq!(errs("def f():\n  return v\nv = 3\nprint(f())\n"), Vec::<String>::new());
assert_eq!(errs("print(y)\n"), vec!["y は定義されていません"]);
assert_eq!(errs("def f():\n  pass\ndef f():\n  pass\n"), vec!["f はすでに関数として定義されています"]);
assert_eq!(errs("import numpy\n"), vec!["numpy は使えません"]);
assert_eq!(errs("import sys\nsys.setrecursionlimit(10**6)\n"), Vec::<String>::new());
assert_eq!(errs("def f():\n  def g():\n    pass\n"), vec!["入れ子の def にはまだ対応していません"]);
assert_eq!(show("input:\n  n: int\nprint(n)\n"), "n@2:3=g0* print@3:1=builtin n@3:7=g0");
assert_eq!(errs("f = x => x\nprint(x)\n"), vec!["x は定義されていません"]);
assert_eq!(show("max = 3\nprint(max)\n"), "max@1:1=g0* print@2:1=builtin max@2:7=g0");
assert_eq!(errs("return 1\n"), vec!["関数の外では return は使えません"]);
```

- [ ] **Step 2: 失敗を確かめる** — `cargo test resolve`
- [ ] **Step 3: 実装する** — 関数ごとに「その関数の変数」の名前を先に集め、モジュール直下の変数と `def` の名前も先に集めてから、文を上から順にたどる。ブロックの後には、そのブロックで作った名前を「使えなくなった名前」として理由（ブロックの種類と作った場所）と一緒に覚えておき、エラーの文言に使う。
- [ ] **Step 4: 通ることを確かめる** — `cargo test resolve`
- [ ] **Step 5: コミット** — `feat: 名前解決を作る`

---

### Task 7: 型と単一化

**Files:**
- Create: `src/sema/types.rs`

**Interfaces:**
- Produces:

```rust
#[derive(Clone, Debug, PartialEq)]
pub enum Type { Var(TyVar), Int, Float, Bool, Str, None, Tuple(Vec<Type>) }  // 計画2で List などを足す
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TyVar(pub u32);
pub struct TypeStore { /* 変数の束縛と、束縛した場所 */ }
pub struct UnifyError { pub left: Type, pub right: Type }    // どちらも zonk 済み
impl TypeStore {
    pub fn new() -> TypeStore;
    pub fn fresh(&mut self) -> Type;
    pub fn resolve(&self, t: &Type) -> Type;                 // 先頭の変数をたどる
    pub fn zonk(&self, t: &Type) -> Type;                    // 中まで置き換える。決まっていない変数は残す
    pub fn unify(&mut self, a: &Type, b: &Type, at: Span) -> Result<(), UnifyError>; // 変数を決めた場所として at を覚える
    pub fn origin(&self, t: &Type) -> Option<Span>;          // 変数を決めた場所
    pub fn is_resolved(&self, t: &Type) -> bool;             // zonk して変数が残っていない
    pub fn display(&self, t: &Type) -> String;               // int float bool str None tuple[int, str]、決まっていなければ ?
}
```

- [ ] **Step 1: 失敗するテストを書く**

```rust
let mut s = TypeStore::new();
let a = s.fresh();
s.unify(&a, &Type::Int, Span::new(3, 4)).unwrap();
assert_eq!(s.display(&a), "int");
assert_eq!(s.origin(&a), Some(Span::new(3, 4)));
let b = s.fresh();
s.unify(&Type::Tuple(vec![b.clone(), Type::Str]), &Type::Tuple(vec![Type::Float, Type::Str]), Span::default()).unwrap();
assert_eq!(s.display(&b), "float");
let e = s.unify(&Type::Int, &Type::Str, Span::default()).unwrap_err();
assert_eq!((s.display(&e.left), s.display(&e.right)), ("int".into(), "str".into()));
let c = s.fresh();
assert!(s.unify(&c, &Type::Tuple(vec![c.clone()]), Span::default()).is_err()); // 出現検査
assert_eq!(s.display(&Type::Tuple(vec![Type::Int])), "tuple[int]");
```

- [ ] **Step 2: 失敗を確かめる** — `cargo test types`
- [ ] **Step 3: 実装する** — 束縛は `Vec<Option<Type>>`、束縛した場所は `Vec<Option<Span>>` に持つ。
- [ ] **Step 4: 通ることを確かめる** — `cargo test types`
- [ ] **Step 5: コミット** — `feat: 型と単一化を作る`

---

### Task 8: 型推論（式と文）

**Files:**
- Create: `src/sema/infer/mod.rs`、`src/sema/infer/expr.rs`、`src/sema/infer/stmt.rs`、`src/sema/checked.rs`
- Modify: `src/sema/mod.rs`、`src/sema/builtins.rs`

**Interfaces:**
- Consumes: `resolve`（Task 6）、`TypeStore`（Task 7）
- Produces（`src/sema/checked.rs` と `src/sema/mod.rs`）:

```rust
pub struct Checked {
    pub res: Resolution,
    pub globals: Vec<(VarId, Type)>,   // モジュール直下の変数。型に Var は残らない
    pub main: Body,                    // モジュール直下のコード
    pub instances: Vec<Instance>,      // Task 9 で埋める。ここでは空
}
pub struct Body {
    pub expr_types: HashMap<NodeId, Type>,  // すべての式の型
    pub var_types: HashMap<VarId, Type>,    // このコードの Local と Param の型
    pub ops: HashMap<NodeId, OpImpl>,       // 演算子・比較・呼び出し・添字の式の id → 解決結果
}
pub struct Instance { pub def: NodeId, pub params: Vec<Type>, pub ret: Type, pub body: Body }
pub enum ArithOp { Add, Sub, Mul, Div, FloorDiv, Mod }
pub enum BitOp { And, Or, Xor, LShift, RShift }
pub enum OpImpl {
    IntArith(ArithOp),          // int と int（bool は int として扱う）。Div はここに来ない
    FloatArith(ArithOp),        // どちらかが float。int のオペランドは float に直す。int / int もここ
    IntPow, FloatPow, IntNeg, FloatNeg, IntPos, FloatPos, IntInvert, Not,
    IntBit(BitOp), BoolBit(BitOp),
    StrConcat, StrRepeat { str_on_left: bool }, TupleConcat,
    Compare(Vec<CmpImpl>),      // 連鎖の段ごと
    AndOr { bool_only: bool },  // 両方 bool なら && と ||
    StrIndex, TupleIndex(usize),
    Builtin(BuiltinCall),
    Call { instance: usize },   // Task 9
    SysSetRecursionLimit, SysExit,
}
pub enum CmpImpl { Int, Float, Bool, Str, Tuple, None, StrIn { negate: bool } }
pub enum BuiltinCall {
    Print, Input, IntFromStr, IntFromStrBase, IntFromFloat, IntFromInt, FloatFromStr, FloatFromNum,
    StrOf, BoolOf, AbsInt, AbsFloat, Min, Max, PowInt, PowFloat, PowMod, DivmodInt, DivmodFloat,
    LenStr, LenTuple, Ord, Chr, Exit,
}
pub fn check(module: &Module) -> (Option<Checked>, Vec<Diagnostic>); // エラーがあれば None。警告は常に返す
```

型の規則（この計画で扱う範囲。ほかは `unsupported`）:

| 式 | 型 |
| --- | --- |
| 整数リテラル | `int`。`i64::MAX` を超えれば `int_literal_too_big` |
| 小数・文字列・`True`/`False`・`None` | `float`・`str`・`bool`・`None` |
| `+ - *` | int（bool を含む）同士なら int、どちらかが float なら float。`str + str`、`tuple + tuple`、`str * int`・`int * str` |
| `/` | 数同士なら float |
| `// %` | int 同士なら int、どちらかが float なら float |
| `**` | int 同士なら int、どちらかが float なら float |
| `<< >> & \| ^`、`~` | int。`& \| ^` は bool 同士なら bool |
| 単項 `- +` | 数（bool は int になる） |
| 比較 `< <= > >=` | 数同士（int と float の混在は可）、str 同士、tuple 同士（要素の型が同じ）→ bool |
| `== !=` | 同じ型同士、または数同士 → bool |
| `in`・`not in` | str 同士 → bool |
| `and`・`or` | 両辺を同じ型に単一化し、その型 |
| `not` | どの型でも bool |
| if 式 | 条件はどの型でもよい。枝を同じ型に単一化 |
| タプル | `tuple[...]` |
| `s[i]` | `str[int]` → str。`t[k]` は k が整数リテラル（負も可）のときだけ要素の型。範囲外は `tuple_index` |
| `sys.setrecursionlimit(n)`・`sys.exit(c)` | None |

組み込み関数：

| 呼び出し | 型 |
| --- | --- |
| `print(*args, sep=" ", end="\n")` | 引数は int・float・bool・str・None・tuple。`sep`・`end` は str。→ None |
| `input()` | str |
| `int(x)` | x が str・float・int・bool → int。`int(s, base)` は str と int → int |
| `float(x)` | str・int・float・bool → float |
| `str(x)`・`bool(x)` | どの型でも → str・bool |
| `abs(x)` | int → int、float → float |
| `min(a, b, ...)`・`max(...)` | 2つ以上、すべて同じ型（int と float の混在は `mixed_minmax`） |
| `pow(a, b)`・`pow(a, b, m)` | `**` と同じ。3引数は int だけ |
| `divmod(a, b)` | int → `tuple[int, int]`、float → `tuple[float, float]` |
| `len(x)` | str・tuple → int |
| `ord(s)`・`chr(i)` | str → int、int → str |
| `exit(c=0)`・`quit` | → None |
| `range(...)` | `for` の反復対象としてだけ使える。ほかの場所は `unsupported("リスト")`。始まりと終わりには `=` を付けられる（`Arg::Inclusive`）。step やほかの関数の引数に `=` があれば `inclusive_misplaced` |

文の規則：
- 変数への代入で、変数の型がすでに決まっていて値の型と単一化できなければ `type_change`。型注釈と値が合わなければ `type_mismatch`。タプルへの分解は、値がタプルで要素数が同じこと（違えば `type_mismatch`）。
- `x += v` は `x = x + v` と同じ規則で型を決め、結果を `x` の型と単一化する（`x = 1; x += 0.5` は `type_change`）。
- `for` の反復対象は `range(stop)`・`range(start, stop)`・`range(start, stop, step)`（引数は int）か str。対象は名前1つ。ほかは `unsupported("この for")`。
- `input:` の型は `int`・`int1`（int）・`float`・`str` だけ。配列とタプルは `unsupported("リスト")`・`unsupported("この型注釈")`。
- 型注釈に書けるのは `int`・`float`・`bool`・`str`・`None`・`tuple[...]` だけ。ほかは `unsupported("この型注釈")`。
- 型の不一致の診断は、主ラベルを値の場所、副ラベルを相手の型が決まった場所（`TypeStore::origin`、変数ならそれを作った場所）にする。

決めていない型の扱い：
- 演算子や組み込み関数の引数の型が、その時点でまだ変数なら、制約として保留する。モジュール全体をたどった後、決まったものから解き直す。
- 解き直しても進まなくなったら、片方が決まっている演算はもう片方を同じ型にし、両方とも決まっていない数の演算は int にして、また解き直す。それでも決まらない式があれば `unresolved`。

- [ ] **Step 1: 失敗するテストを書く**

`types(src)` は、モジュール直下の変数とモジュールのブロックの変数を `名前: 型` で VarId の順に改行でつなぐ補助関数である。`errs(src)` は診断の文言の列を返す。

```rust
assert_eq!(types("a = 1\nb = a / 2\nc = a // 2\nd = 7 % -3\ne = \"ab\" * 2\nf = 1 < 2.5\ng = True + 1\n"),
    "a: int\nb: float\nc: int\nd: int\ne: str\nf: bool\ng: int");
assert_eq!(errs("x = 1\nx = 2.5\n"), vec!["x は int の変数なので、float は入れられません"]);
assert_eq!(errs("x = 1\nx += 0.5\n"), vec!["x は int の変数なので、float は入れられません"]);
assert_eq!(errs("y = 1 + \"a\"\n"), vec!["+ は int と str の組み合わせに使えません"]);
assert_eq!(types("t = (1, \"a\")\na, b = t\n"), "t: tuple[int, str]\na: int\nb: str");
assert_eq!(types("n = int(input())\ns = input()\n"), "n: int\ns: str");
assert_eq!(errs("print(min(1, 2.5))\n"), vec!["min と max には int と float を混ぜて渡せません"]);
assert_eq!(errs("w = 9223372036854775808\n"), vec!["整数が大きすぎます（64 ビットに収まりません）"]);
assert_eq!(types("q, r = divmod(7, 2)\n"), "q: int\nr: int");
assert_eq!(types("s = \"abc\"\nc = s[-1]\n"), "s: str\nc: str");
assert_eq!(errs("t = (1, 2)\nprint(t[2])\n"), vec!["添字 2 は長さ 2 のタプルの範囲外です"]);
assert_eq!(types("for ch in \"abc\":\n  print(ch)\n"), "ch: str");
assert_eq!(types("n = 3\nfor i in range(1, =n):\n  print(i)\n"), "n: int\ni: int");
assert_eq!(errs("print(=1)\n"), vec!["= を付けられるのは range の始まりと終わりだけです"]);
assert_eq!(errs("for i in range(1, 9, =2):\n  pass\n"), vec!["= を付けられるのは range の始まりと終わりだけです"]);
assert_eq!(errs("a = [1, 2]\n"), vec!["リストにはまだ対応していません"]);
assert_eq!(types("input:\n  n, m: int\n  k: int1\n  s: str\n  x: float\n"), "n: int\nm: int\nk: int\ns: str\nx: float");
assert_eq!(errs("x: int = \"a\"\n"), vec!["型が合いません：int と str"]);
assert_eq!(types("x: float\nx = 1.5\n"), "x: float");
assert_eq!(types("a = 3\nb = a or 5\nc = a > 0 and a < 5\n"), "a: int\nb: int\nc: bool");
assert_eq!(types("x = if 1 > 0: \"y\" else: \"n\"\n"), "x: str");
```

型の不一致の診断について、主ラベルと副ラベルの位置を1つ確かめる（`x = 1\nx = 2.5` で主ラベルが `2.5`、副ラベルが1行目の `x`）。

- [ ] **Step 2: 失敗を確かめる** — `cargo test infer`
- [ ] **Step 3: 実装する** — `src/sema/infer/mod.rs` に推論器の状態（`TypeStore`、保留した制約、今たどっているコードの `Body`）を置き、式と文をそれぞれのファイルに分ける。終わったら、すべての型を zonk して `Checked` に入れる。
- [ ] **Step 4: 通ることを確かめる** — `cargo test infer`
- [ ] **Step 5: コミット** — `feat: 式と文の型推論を作る`

---

### Task 9: 関数の型（呼び出しごとの型）

**Files:**
- Create: `src/sema/infer/func.rs`
- Modify: `src/sema/infer/mod.rs`、`src/sema/infer/expr.rs`、`src/sema/infer/stmt.rs`

**Interfaces:**
- Consumes: Task 8 の推論器
- Produces: `Checked::instances` と `OpImpl::Call { instance }`。`Instance::params` は既定値で埋めた後の、すべての引数の型である。

規則：
- 関数の呼び出しは、位置引数、名前つき引数、既定値の順に引数を埋める。数が合わなければ `arg_count`、知らない名前なら `unknown_kw`。既定値に書けるのは、数・文字列・`True`/`False`・`None`・負の数・それらのタプルだけ（それ以外は `default_not_const`）。
- 引数に型注釈があれば、渡した値をその型と単一化する。
- 呼び出しのたびに、引数の型を zonk したものを鍵にして、同じ関数・同じ鍵のインスタンスを探す。なければ作る。作るときは、引数の型を Param の型にし、戻り値の型を新しい型変数にして、本体を新しい `Body` で検査する。
- 検査中のインスタンスを再帰で呼んだら、そのインスタンスの戻り値の型変数を使う。
- `return e` は戻り値の型と `e` を、`return` だけなら `None` を単一化する。本体の最後まで到達できるなら `None` も単一化し、合わなければ `no_return_path`（ラベルは本体の最後の文）。
- 「最後まで到達できない」は、最後の文が `return`、`exit()`・`sys.exit()`、すべての枝が到達できない `else` つきの if、`break` を含まない `while True` のいずれかであるとき。
- 一度も呼ばれない関数も、引数を新しい型変数（注釈があればその型）にして1回検査し、診断だけを出す。この検査では `unresolved` を出さず、インスタンスにも入れない。
- 同じ診断（文言と主ラベルの位置が同じもの）は1回だけ出す。
- 関数の名前を、呼び出し以外の場所で使ったら `unsupported("関数を値として使うこと")`。デコレータは `unsupported("デコレータ")`。

- [ ] **Step 1: 失敗するテストを書く**

`funcs(src)` は、インスタンスを作った順に `名前(引数の型, ...) -> 戻り値の型` を改行でつなぐ補助関数である。

```rust
assert_eq!(funcs("def f(x):\n  return x + 1\nprint(f(1), f(1.5))\n"), "f(int) -> int\nf(float) -> float");
assert_eq!(funcs("def fact(n):\n  if n == 0:\n    return 1\n  return n * fact(n - 1)\nprint(fact(10))\n"), "fact(int) -> int");
assert_eq!(funcs("def h(a, b=2):\n  return a * b\nprint(h(3), h(3, b=4))\n"), "h(int, int) -> int");
assert_eq!(funcs("def p(x):\n  print(x)\np(1)\n"), "p(int) -> None");
assert_eq!(errs("def q(x):\n  if x > 0:\n    return 1\nq(1)\n"), vec!["型が合いません：int と None"]);
assert_eq!(errs("def r(x: int) -> int:\n  return x\nr(\"a\")\n"), vec!["型が合いません：int と str"]);
assert_eq!(errs("def s(a):\n  pass\ns(1, 2)\n"), vec!["s の引数の数が合いません（1 個のところに 2 個）"]);
assert_eq!(errs("def s(a):\n  pass\ns(b=1)\n"), vec!["s に b という引数はありません"]);
assert_eq!(funcs("def even(n):\n  if n == 0:\n    return True\n  return odd(n - 1)\ndef odd(n):\n  if n == 0:\n    return False\n  return even(n - 1)\nprint(even(10))\n"),
    "even(int) -> bool\nodd(int) -> bool");
assert_eq!(funcs("cnt = 0\ndef inc():\n  global cnt\n  cnt += 1\ninc()\nprint(cnt)\n"), "inc() -> None");
assert_eq!(errs("def u():\n  return 1 + \"a\"\n"), vec!["+ は int と str の組み合わせに使えません"]);
assert_eq!(errs("def v(a=[]):\n  pass\n"), vec!["既定値には定数しか書けません"]);
assert_eq!(funcs("def w():\n  while True:\n    return 1\nprint(w())\n"), "w() -> int");
assert_eq!(funcs("def g():\n  return v\nv = 3\nprint(g())\n"), "g() -> int");
```

- [ ] **Step 2: 失敗を確かめる** — `cargo test infer::func`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test infer`
- [ ] **Step 5: コミット** — `feat: 呼び出しごとに関数の型を決める`

---

### Task 10: ランタイム（C++）

**Files:**
- Create: `runtime/potto.hpp`（下のファイルを順に `#include` するだけ）、`runtime/core.hpp`、`runtime/int.hpp`、`runtime/float.hpp`、`runtime/str.hpp`、`runtime/io.hpp`、`runtime/print.hpp`、`runtime/main.hpp`、`runtime/tests/runtime_test.cpp`、`tests/runtime.rs`

**Interfaces:**
- Produces（C++。名前空間 `pt`。Task 11 の生成コードはこれだけを呼ぶ）:

```cpp
// core.hpp
#include <bits/stdc++.h>
#ifndef POTTO_CHECKED
#define POTTO_CHECKED 0
#endif
namespace pt {
using i64 = std::int64_t; using f64 = double; using Str = std::string;
struct None {};
inline int cur_line = 0;
inline const char* file_name = "main.pto";
[[noreturn]] void fail(std::string_view msg);  // flush() してから "{file}:{line}: 実行時エラー: {msg}\n" を stderr に出し、std::_Exit(1)
}
#define POTTO_LINE(n) (::pt::cur_line = (n))
// int.hpp（検査は POTTO_CHECKED のときだけ。意味は常に Python と同じ）
i64 add(i64, i64); i64 sub(i64, i64); i64 mul(i64, i64); i64 neg(i64); i64 iabs(i64);
i64 floordiv(i64, i64); i64 mod(i64, i64);            // 0 での割り算は常に fail（Python と同じく例外にあたる）
i64 ipow(i64 base, i64 exp); i64 pow_mod(i64, i64, i64);
i64 lshift(i64, i64); i64 rshift(i64, i64);
i64 int_from_str(std::string_view s, i64 base = 10); i64 int_from_float(f64);
// float.hpp
f64 truediv(f64, f64); f64 ffloordiv(f64, f64); f64 fmod_py(f64, f64); f64 fpow(f64, f64);
f64 float_from_str(std::string_view); Str repr_float(f64);
// str.hpp
Str str_index(const Str&, i64); Str str_repeat(const Str&, i64); i64 ord(const Str&); Str chr(i64); Str repr_str(const Str&);
// print.hpp
Str to_str(i64); Str to_str(f64); Str to_str(bool); Str to_str(const Str&); Str to_str(None);
template<class... T> Str to_str(const std::tuple<T...>&);    // 要素は repr。(1, 'a', 2.0)、1要素は (1,)、空は ()
template<class T> Str repr(const T&);                        // str だけ引用符つき。ほかは to_str
bool truthy(i64); bool truthy(f64); bool truthy(bool); bool truthy(const Str&); bool truthy(None);
template<class... T> bool truthy(const std::tuple<T...>&);
template<class... A> void print(const Str& sep, const Str& end, const A&... args);
// io.hpp
Str input_line();                       // 1行。末尾の \n と、その前の \r を除く。EOF で fail("入力が足りません")
i64 read_int(); f64 read_float(); Str read_token();
void flush(); [[noreturn]] void exit(i64 code);
void assert_(bool ok); void assert_(bool ok, const Str& msg);
// main.hpp
int run_main(int (*body)());            // 1 GiB のスタックを持つスレッドで body を動かし、flush して戻り値を返す
```

決めていること：
- 0 での割り算は `build` でも fail にする。Python では例外で止まるので、黙って違う値を出さないためである。桁あふれ・範囲外の添字・`assert` は `POTTO_CHECKED` のときだけ検査する。
- 出力は自前のバッファに貯める。`flush()` は、標準入力から `read(2)` で読み込む直前・`exit`・`fail`・`run_main` の終わりに呼ぶ。
- 入力も `read(2)` で大きめのバッファに読む。`input_line()` と `read_*()` は同じバッファを共有する。`read_*()` でトークンを読んだ直後、その行の残りが空白だけなら、`input_line()` は次の行から読む。
- `repr_float` は Python の `repr(float)` と同じ。`std::to_chars(buf, x, std::chars_format::scientific)`（精度なし＝最短）で数字の並びと指数 e を得て、`e < -4` か `e >= 16` なら `1e-05`・`1.5e+16` の形（指数は符号つき2桁以上）、そうでなければ小数点つきの形（整数なら `.0` を付ける）にする。`inf`・`-inf`・`nan`。
- `repr_str` は Python と同じ。`'` を含み `"` を含まなければ `"` で囲み、それ以外は `'` で囲む。`\\`・囲みの引用符・`\n`・`\r`・`\t` はエスケープし、そのほかの制御文字は `\xHH`。ASCII 以外はそのまま。
- `int_from_str` は Python と同じく、前後の空白、符号、数字の間の `_` を受け付ける。読めなければ `"{s}" は整数として読めません` で fail（`s` は渡された文字列そのまま）。
- `run_main` は `pthread_attr_setstacksize` で 1 GiB を指定する。スレッドを作れなければ、その場で `body` を呼ぶ。

- [ ] **Step 1: 失敗するテストを書く**

`runtime/tests/runtime_test.cpp` に `CHECK(式)` マクロ（失敗したら行番号を出して終了コード 1）と、次のテストを書く。

```cpp
// int_semantics
CHECK(pt::floordiv(7, 2) == 3);   CHECK(pt::floordiv(-7, 2) == -4);
CHECK(pt::floordiv(7, -2) == -4); CHECK(pt::floordiv(-7, -2) == 3);
CHECK(pt::mod(-7, 3) == 2);       CHECK(pt::mod(7, -3) == -2);     CHECK(pt::mod(-7, -3) == -1);
CHECK(pt::ipow(2, 62) == 4611686018427387904LL); CHECK(pt::ipow(-3, 3) == -27); CHECK(pt::ipow(0, 0) == 1);
CHECK(pt::pow_mod(2, 10, 1000) == 24); CHECK(pt::pow_mod(-2, 3, 5) == 2);
CHECK(pt::int_from_str(" 42\n") == 42); CHECK(pt::int_from_str("1_000") == 1000);
CHECK(pt::int_from_str("ff", 16) == 255); CHECK(pt::int_from_float(-3.9) == -3);
// float_repr
CHECK(pt::repr_float(3.0) == "3.0");     CHECK(pt::repr_float(0.1) == "0.1");
CHECK(pt::repr_float(1e16) == "1e+16");  CHECK(pt::repr_float(1e15) == "1000000000000000.0");
CHECK(pt::repr_float(1e-5) == "1e-05");  CHECK(pt::repr_float(0.0001) == "0.0001");
CHECK(pt::repr_float(-0.0) == "-0.0");   CHECK(pt::repr_float(1.0 / 3) == "0.3333333333333333");
CHECK(pt::repr_float(1.5e300) == "1.5e+300"); CHECK(pt::repr_float(12345678901234567.0) == "1.2345678901234568e+16");
CHECK(pt::repr_float(INFINITY) == "inf");
CHECK(pt::ffloordiv(-7.5, 2) == -4.0);   CHECK(pt::fmod_py(-7.5, 2) == 0.5); CHECK(pt::fmod_py(7.5, -2) == -0.5);
// str
CHECK(pt::repr_str("it's") == "\"it's\"");  CHECK(pt::repr_str("a\"b'c") == "'a\"b\\'c'");
CHECK(pt::repr_str("\n") == "'\\n'");      CHECK(pt::repr_str("あ") == "'あ'");
CHECK(pt::str_index("abc", -1) == "c");    CHECK(pt::str_repeat("ab", -1) == "");
CHECK(pt::ord("あ") == 12354);             CHECK(pt::chr(12354) == "あ");
CHECK(pt::to_str(std::tuple<pt::i64, pt::Str, double>{1, "a", 2.0}) == "(1, 'a', 2.0)");
CHECK(pt::to_str(std::tuple<pt::i64>{1}) == "(1,)");
CHECK(pt::to_str(true) == "True");         CHECK(pt::to_str(pt::None{}) == "None");
```

数の期待値は、`python3 -c` で同じ式を計算して確かめてから書く。

`tests/runtime.rs` は、`runtime_test.cpp` を `g++ -std=gnu++23 -O0 -Wall -Wextra -Werror -pthread -Iruntime` で `-DPOTTO_CHECKED=1` と `-DPOTTO_CHECKED=0` の2通りにコンパイルして実行し、どちらも終了コード 0 であることを確かめる。加えて、`pt::cur_line = 7; pt::file_name = "x.pto"; pt::mul(1LL << 62, 4);` だけを行う小さなプログラムを `POTTO_CHECKED=1` で作って実行し、標準エラーが `x.pto:7: 実行時エラー: 整数があふれました\n`、終了コードが 1 であることを確かめる。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --test runtime`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test --test runtime`
- [ ] **Step 5: コミット** — `feat: C++ のランタイムの土台を作る`

---

### Task 11: C++ の生成と、プログラムのテスト

**Files:**
- Create: `src/codegen/mod.rs`、`src/codegen/names.rs`、`src/codegen/expr.rs`、`src/codegen/stmt.rs`、`src/driver.rs`、`tests/programs.rs`、`tests/programs/*`、`tests/errors/*`
- Modify: `Cargo.toml`（`[[test]] name = "programs"`、`harness = false`）

**Interfaces:**
- Consumes: `check`・`Checked`（Task 8・9）、ランタイム（Task 10）
- Produces:

```rust
// src/codegen/mod.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Run, Build }
pub fn generate(module: &Module, checked: &Checked, src: &SourceFile, mode: Mode) -> String; // ランタイムは含まない
// src/driver.rs
pub const RUNTIME_FILES: &[(&str, &str)];        // ("core.hpp", include_str!(...)) を potto.hpp の順に。potto.hpp も含める
pub fn runtime_amalgamated() -> String;          // potto.hpp 以外を順につなぎ、#pragma once と #include "..." の行を除く
pub fn compile_program(src: &SourceFile, mode: Mode) -> Result<(String, Vec<Diagnostic>), Vec<Diagnostic>>;
                                                 // Ok は（プログラム部分の C++、警告）。Err はエラーを含む診断すべて
pub fn submission(src: &SourceFile) -> Result<(String, Vec<Diagnostic>), Vec<Diagnostic>>;
                                                 // "#define POTTO_CHECKED 0\n" + runtime_amalgamated() + プログラム。先頭のコメントは Task 12
pub struct RunOutput { pub stdout: Vec<u8>, pub stderr: Vec<u8>, pub code: i32 }
pub fn run_capture(src: &SourceFile, stdin: &[u8]) -> anyhow::Result<RunOutput>;
                                                 // 一時ディレクトリにランタイムとプログラムを書き、キャッシュなしで g++ を呼んで実行する
```

生成の決まりごと：
- 名前：モジュールの変数 `g_<名前>`、関数の中の変数と引数 `v_<名前>`、インスタンス `f_<名前>_<番号>`。英数字と `_` 以外の文字は `_u<16進>_` に置き換える。
- 型：int `pt::i64`、float `double`、bool `bool`、str `pt::Str`、None `pt::None`、タプル `std::tuple<...>`。
- 配置：`#include "potto.hpp"`（Run のとき。Build では `submission` がランタイムを前に置く）、モジュールの変数（`static 型 g_x{};`）、全インスタンスの宣言、全インスタンスの定義、`static int potto_main()`（モジュール直下のコード。最後に `return 0;`）、`int main() { pt::file_name = "<ファイル名>"; return pt::run_main(potto_main); }`。
- Run のときだけ、各文の前と `while` の条件の前に `POTTO_LINE(行);` を出す。
- `declares` の場所では `型 v_x = 値;` と宣言する。`hoisted` の変数は if 文の直前に `型 v_x{};` と宣言する。
- 式は左から右に評価する。比較の連鎖の中央の項と、bool 以外の `and`・`or` の左辺は、一度だけ評価する（一時変数かラムダ式を使う）。
- `for` の `range` は C++ の `for` にする。step は一度だけ評価し、0 なら fail、負なら `>` で比べる。終わりに `=` があれば、終わりの値も含める。終わりが `INT64_MAX`（負の step なら `INT64_MIN`）でも、カウンタを桁あふれさせずに止める。`for` の対象が外の変数なら、その変数に代入する。
- int のリテラルは `INT64_C(n)`。小数のリテラルは Rust の `{:e}` で出し、無限大は `std::numeric_limits<double>::infinity()`。文字列は8進のエスケープを使った C++ の文字列リテラルから `pt::Str("...", 長さ)` で作る。

テストの仕組み（`tests/programs.rs`、libtest-mimic）：
- `tests/programs/<名前>.pto` ごとに2つのテスト `run::<名前>` と `build::<名前>` を作る。
- 期待する標準出力は、`.pto` の1行目が `# expect: python` なら `python3 -I <名前>.pto < <名前>.in` の出力、そうでなければ `<名前>.out`。`.in` がなければ空の入力。
- `<名前>.err` があれば、`run` の終了コードが 1 で、標準エラーがその内容と一致すること。`build` は検査を外すので、このプログラムには作らない。
- `SourceFile` の名前はファイル名だけ（ディレクトリを含まない）にする。実行時エラーの `{file}` がこれになる。
- `run::` は `run_capture` で実行する。`build::` は `submission` の出力を `g++ -std=gnu++23 -O2 -Wall -Wextra -Werror -pthread` でコンパイルして実行する。
- `tests/errors/<名前>.pto` ごとに `errors::<名前>` を作り、`compile_program` の診断を `render_all` したものが `<名前>.err` と一致することを確かめる。

- [ ] **Step 1: テストの仕組みと、失敗するプログラムを書く**

`tests/programs/` に次を置く（`(python)` は1行目が `# expect: python`）。

| 名前 | 中身 |
| --- | --- |
| `hello` (python) | `print("Hello, World!")` |
| `arith` (python) | 負の数を含む `//`・`%`・`**`・`/`、int と float の混在、bool の計算、`3.0`・`0.1`・`1e16`・`1e-05`・`-0.0`・`1/3` の `print` |
| `compare` (python) | 比較の連鎖、`and`・`or` が値を返すこと、`not`、文字列の比較、`in` |
| `if_branches` (python) | すべての枝で代入した変数を if の後で使う。`elif` を含む |
| `loops` (python) | 負の step の `range`、`while`、`break`・`continue`、入れ子のループ、外の変数を `for` の対象にする |
| `strings` (python) | 連結、繰り返し、負の添字、`len`、`ord`・`chr`、文字列の `for`、`str()`・`int()`・`float()` |
| `tuples` (python) | 入れ替え、`divmod`、タプルの `print`・比較・連結 |
| `functions` (python) | 再帰（階乗・フィボナッチ）、既定値、名前つき引数、`f(1)` と `f(1.5)`、`global` のカウンタ、相互再帰、`def` より下で作る変数の参照 |
| `input_lines` (python) | `int(input())` と `input()`。`.in` は CRLF で、最後の行に改行がない |
| `input_block` | `input:` で `n, m: int`・`k: int1`・`s: str`・`x: float` を読み、その後の行を `input()` で読む。`.out` |
| `if_expr` | if 式（`elif` を含む）。`.out` |
| `range_inclusive` | `range(1, =5)`・`range(5, =1, -1)`・`range(0, =10, 3)`・`range(=3, =1, -1)`・`range(1, =0)`（何も出ない）・`range(5, =5)`・`range(9223372036854775806, =9223372036854775807)`（2つ出て止まる）。`.out` |
| `deep_recursion` | `sys.setrecursionlimit(10**7)` の後、深さ 1000000 の再帰で 1 から 1000000 までの和を求め、`500000500000` を出す。`.out` |
| `print_args` (python) | `sep`・`end`、引数なしの `print()`、`None`・`True` の出力 |
| `err_overflow` | `x = 2**62` の後 `print(x * 4)`。`.err` は `err_overflow.pto:2: 実行時エラー: 整数があふれました` |
| `err_zero_div`・`err_index`・`err_eof`・`err_assert`・`err_parse_int` | それぞれ1つの実行時エラーを起こす。`.err` に「メッセージ」の表の文言 |

`tests/errors/` に、`undefined`・`out_of_block`・`partial_branch`・`type_change`・`lambda_habit`・`ternary_habit`・`local_before_assign`・`wide_chars`（全角文字を含む行のエラー）の `.pto` と、期待する `.err` を置く。`.err` は、Task 2 の表示の形とメッセージの表から手で書く（実装の出力を写さない）。

- [ ] **Step 2: 失敗を確かめる** — `cargo test --test programs`。すべて失敗する。
- [ ] **Step 3: 生成を実装する** — `generate` と `driver.rs` を書く。
- [ ] **Step 4: 通ることを確かめる** — `cargo test --test programs` がすべて通る。`build::` が通ることで、出力が AtCoder のフラグで警告なしにコンパイルできることも確かめられる。
- [ ] **Step 5: コミット** — `feat: C++ の生成と、プログラムのテストを作る`

---

### Task 12: CLI と、速い run

**Files:**
- Create: `src/cli.rs`、`src/cache.rs`、`tests/cli.rs`
- Modify: `src/main.rs`、`src/driver.rs`、`src/lib.rs`

**Interfaces:**
- Consumes: `compile_program`・`submission`・`RUNTIME_FILES`（Task 11）
- Produces:

```text
potto run <FILE>              標準入出力をそのまま通し、プログラムの終了コードで終わる
potto build <FILE> [-o OUT]   提出用の C++ を OUT（なければ標準出力）に書く
potto check <FILE>            診断だけを出す
potto --version               "potto 0.1.0"
```

- 終了コード：コンパイルエラーは 1（診断を標準エラーに出す）、内部エラーは 2、g++ が見つからないときは 1、`run` はプログラムの終了コード。警告は標準エラーに出して続ける。
- `submission` の出力の先頭（設計書「生成する C++」）:

```text
// potto v0.1.0 で変換したコードです: https://github.com/loop0919/potto
// <ソースの1行目>
// <ソースの2行目>
...
（空行）
#define POTTO_CHECKED 0
...
```

  ソースの空行は `//` だけにする。行末が `\` の行は、末尾に `⏎` を足す。版は `CARGO_PKG_VERSION` から入れる。
- キャッシュ（`src/cache.rs`）：置き場所は `$POTTO_CACHE_DIR`、なければ `$XDG_CACHE_HOME/potto`、なければ `~/.cache/potto`。その下の `v{版}-{ランタイムの SHA-256 の先頭16桁}/` に、ランタイムのファイル、事前コンパイルしたヘッダー `potto.hpp.gch`、実行ファイル `bin/{プログラムの C++ とフラグの SHA-256}` を置く。どれも一時ファイルに書いてから rename する（同時に2つ動いても壊れないように）。
- `run` の g++ のフラグは `-std=gnu++23 -O1 -pthread -DPOTTO_CHECKED=1 -I{キャッシュ}`。ヘッダーも同じフラグで `-x c++-header` として事前コンパイルする。最適化の段は Task 13 で測って決め直す。測定用に、環境変数 `POTTO_RUN_OPT`（`0`〜`2`）で上書きでき、`POTTO_NO_BIN_CACHE=1` で実行ファイルのキャッシュを使わないようにする。
- g++ は `$POTTO_CXX`、なければ `g++`。起動できなければ「g++ が見つかりません」の文言。
- g++ が失敗したら、`{キャッシュ}/failed/{UNIX 時刻}/main.cpp` と `g++.log` を保存して、内部エラーの文言を出す。テストのために、環境変数 `POTTO_TEST_BREAK_CPP=1` があれば生成した C++ の末尾に `#error potto-test` を足す（テスト専用と明記する）。

- [ ] **Step 1: 失敗するテストを書く**（`tests/cli.rs`。`env!("CARGO_BIN_EXE_potto")` を、一時ディレクトリを `POTTO_CACHE_DIR` にして起動する）

| テスト | 確かめること |
| --- | --- |
| `check_reports_errors` | 型エラーのあるファイルで終了コード 1、標準エラーが `render_all` の結果と同じ |
| `build_header` | `x = 1 + \\` を含む2行のソースで、出力の1〜3行目が上の形と一致し、`\` の行の末尾が `⏎` |
| `run_passes_stdio_and_exit_code` | 標準入力の数を2倍して出し、`exit(3)` で終わるプログラムで、出力と終了コード 3 |
| `run_uses_cache` | 呼ばれるたびにログへ1行足してから本物の g++ を呼ぶスクリプトを `POTTO_CXX` にし、同じファイルを2回 `run` する。2回目はログが増えない |
| `interactive_flush` | `print("?")`、`x = int(input())`、`print(x * 2)` のプログラムを、先に一度 `run` してキャッシュを作ってから、標準入出力をパイプにして起動する。標準出力から `?` の行を受け取るまで入力を書かない（10秒で失敗）。受け取ったら `21\n` を書き、`42` が出る |
| `internal_error` | `POTTO_TEST_BREAK_CPP=1` で終了コード 2、標準エラーの1行目が内部エラーの文言、示したファイルが存在する |
| `missing_gxx` | `POTTO_CXX=/nonexistent` で「g++ が見つかりません」の文言、終了コード 1 |
| `version` | `potto --version` が `potto 0.1.0` |

- [ ] **Step 2: 失敗を確かめる** — `cargo test --test cli`
- [ ] **Step 3: 実装する**
- [ ] **Step 4: 通ることを確かめる** — `cargo test`（全部）
- [ ] **Step 5: コミット** — `feat: potto コマンドと、キャッシュつきの run を作る`

---

### Task 13: コンパイルの速さを測り、run の最適化の段を決める

**Files:**
- Create: `scripts/measure-run.sh`、`docs/measurements.md`
- Modify: `src/cache.rs` か `src/driver.rs`（既定の最適化の段）、`README.md`

**Interfaces:**
- Consumes: `potto run`、`POTTO_RUN_OPT`、`POTTO_NO_BIN_CACHE`（Task 12）

- [ ] **Step 1: 測定のスクリプトを書く** — `scripts/measure-run.sh` は、`cargo build --release` した `potto` で、`tests/programs/hello.pto` と `tests/programs/functions.pto` を、`POTTO_RUN_OPT` が 0・1・2 のそれぞれについて、事前コンパイルしたヘッダーができた後に `POTTO_NO_BIN_CACHE=1` で5回ずつ実行し、所要時間の中央値を秒で表にして出す。
- [ ] **Step 2: 測る** — `bash scripts/measure-run.sh`。期待：表が出る。
- [ ] **Step 3: 既定の段を決める** — 2つのプログラムの中央値がどちらも 1.0 秒以下になる段のうち、いちばん高い段を `run` の既定にする。どの段でも超えるなら `-O0` を既定にして、超えたことを記録する（計画6で縮める）。
- [ ] **Step 4: 記録する** — `docs/measurements.md` に、日付、マシン（`nproc`、WSL2）、g++ の版、表、選んだ段とその理由を書く。
- [ ] **Step 5: README に使い方を書く** — `cargo install --path .`、`potto run`・`build`・`check`、justfile の例、WSL でクリップボードに送る例、この版でできないこと（リストなどは計画2以降）。justfile の例:

```just
pto:
    potto run main.pto < input.txt > output.txt
```

- [ ] **Step 6: 全体を確かめる** — `cargo test` がすべて通り、`cargo clippy --all-targets -- -D warnings` が通る。
- [ ] **Step 7: コミット** — `docs: run のコンパイル時間を測り、最適化の段を決める`
