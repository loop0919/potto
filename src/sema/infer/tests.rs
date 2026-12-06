//! 型推論のテスト。`types` と `errs` は Task 9 のテストでも使う。

use super::check;
use crate::diag::{Diagnostic, has_errors};
use crate::msg;
use crate::sema::checked::Checked;
use crate::sema::resolve::VarId;
use crate::sema::types::{Type, TypeStore};
use crate::source::{SourceFile, Span};
use crate::syntax::ast::*;
use crate::syntax::parser::parse;

/// 構文解析と型検査をして、すべての診断を返す。
pub(super) fn run(src: &str) -> (SourceFile, Module, Option<Checked>, Vec<Diagnostic>) {
    let file = SourceFile::new("t.pto", src);
    let (m, mut ds) = parse(&file);
    let (c, more) = check(&m, &file);
    // check が見るのは名前解決と型推論の診断だけ（構文の診断は呼ぶ側がまとめる）。
    // 構文の診断があれば、check は診断を足さずに None を返すことがある。
    if has_errors(&more) {
        assert!(c.is_none(), "エラーがあるのに Checked を返した");
    } else if c.is_none() {
        assert!(has_errors(&ds), "診断がないのに Checked がない");
    }
    ds.extend(more);
    (file, m, c, ds)
}

/// zonk 済みの型の表示。
pub(super) fn show(t: &Type) -> String {
    TypeStore::new().display(t)
}

fn checked(src: &str) -> (SourceFile, Module, Checked) {
    let (file, m, c, ds) = run(src);
    let msgs: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
    assert!(ds.is_empty(), "診断が出た: {msgs:?}");
    (file, m, c.expect("診断がないのに Checked がない"))
}

/// モジュール直下の変数とモジュールのブロックの変数を、VarId の順に `名前: 型` で並べる。クラスは
/// その名前で出す。
pub(super) fn types(src: &str) -> String {
    let (_, _, c) = checked(src);
    let mut store = TypeStore::new();
    store.class_names = c.classes.iter().map(|k| k.name.clone()).collect();
    let show = |t: &Type| store.display(t);
    let mut vs: Vec<(VarId, &Type)> = c
        .globals
        .iter()
        .map(|(v, t)| (*v, t))
        .chain(c.main.var_types.iter().map(|(v, t)| (*v, t)))
        .collect();
    vs.sort_by_key(|(v, _)| *v);
    vs.iter()
        .map(|(v, t)| format!("{}: {}", c.res.vars[v.0 as usize].name, show(t)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `types(src)` の行に `want` がすべてあるか（for の変数などブロックの変数も並ぶので、
/// 一部だけを確かめる）。
pub(super) fn has_types(src: &str, want: &[&str]) {
    let all = types(src);
    let lines: Vec<&str> = all.lines().collect();
    for w in want {
        assert!(lines.contains(w), "{w} がない：\n{all}");
    }
}

/// 診断の文言を、表示する順に並べる。
pub(super) fn errs(src: &str) -> Vec<String> {
    run(src).3.into_iter().map(|d| d.message).collect()
}

// ---- 式の位置を集める（ops と expr_types を確かめるため） ----

pub(super) fn walk_stmts(ss: &[Stmt], out: &mut Vec<(NodeId, Span)>) {
    for s in ss {
        out.push((s.id, s.span));
        match &s.kind {
            StmtKind::Expr(e) => walk_expr(e, out),
            StmtKind::Assign { targets, value } => {
                targets.iter().for_each(|t| walk_expr(t, out));
                walk_expr(value, out);
            }
            StmtKind::AnnAssign { target, value, .. } => {
                walk_expr(target, out);
                value.iter().for_each(|v| walk_expr(v, out));
            }
            StmtKind::AugAssign { target, value, .. } => {
                walk_expr(target, out);
                walk_expr(value, out);
            }
            StmtKind::If { branches, orelse } => {
                for (c, b) in branches {
                    walk_expr(c, out);
                    walk_stmts(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    walk_stmts(&b.stmts, out);
                }
            }
            StmtKind::While { cond, body } => {
                walk_expr(cond, out);
                walk_stmts(&body.stmts, out);
            }
            StmtKind::For { target, iter, body } => {
                walk_expr(target, out);
                walk_expr(iter, out);
                walk_stmts(&body.stmts, out);
            }
            StmtKind::Assert { test, msg } => {
                walk_expr(test, out);
                msg.iter().for_each(|m| walk_expr(m, out));
            }
            StmtKind::Return(Some(e)) => walk_expr(e, out),
            _ => {}
        }
    }
}

fn walk_expr(e: &Expr, out: &mut Vec<(NodeId, Span)>) {
    out.push((e.id, e.span));
    match &e.kind {
        ExprKind::Unary(_, x) => walk_expr(x, out),
        ExprKind::Binary(_, a, b)
        | ExprKind::And(a, b)
        | ExprKind::Or(a, b)
        | ExprKind::Subscript(a, b) => {
            walk_expr(a, out);
            walk_expr(b, out);
        }
        ExprKind::Compare(a, rest) => {
            walk_expr(a, out);
            rest.iter().for_each(|(_, x)| walk_expr(x, out));
        }
        ExprKind::IfExpr { branches, orelse } => {
            for (c, v) in branches {
                walk_expr(c, out);
                walk_expr(v, out);
            }
            walk_expr(orelse, out);
        }
        ExprKind::Call { func, args } => {
            walk_expr(func, out);
            for a in args {
                match a {
                    Arg::Positional(x) | Arg::Keyword(_, x) | Arg::Inclusive(x) | Arg::Star(x) => {
                        walk_expr(x, out)
                    }
                }
            }
        }
        ExprKind::Attribute(a, _) => walk_expr(a, out),
        ExprKind::Tuple(xs) | ExprKind::List(xs) => xs.iter().for_each(|x| walk_expr(x, out)),
        ExprKind::Lambda { body, .. } => walk_expr(body, out),
        _ => {}
    }
}

/// ソースの文字列が `text` に一致する式（か文）の OpImpl を Debug で表示する。
fn op_of(src: &str, text: &str) -> String {
    let (file, m, c) = checked(src);
    let mut nodes = Vec::new();
    walk_stmts(&m.body, &mut nodes);
    let found: Vec<NodeId> = nodes
        .iter()
        .filter(|(_, sp)| text_of(&file, *sp) == text)
        .map(|(id, _)| *id)
        .collect();
    assert!(!found.is_empty(), "{text} がない");
    // 式文は文と式が同じ位置なので、ops にあるほうを選ぶ。
    match found.iter().find_map(|id| c.main.ops.get(id)) {
        Some(op) => format!("{op:?}"),
        None => "なし".to_string(),
    }
}

/// ソースの文字列が `text` に一致する式の型。
fn type_of(src: &str, text: &str) -> String {
    let (file, m, c) = checked(src);
    let mut nodes = Vec::new();
    walk_stmts(&m.body, &mut nodes);
    let t = nodes
        .iter()
        .filter(|(_, sp)| text_of(&file, *sp) == text)
        .find_map(|(id, _)| c.main.expr_types.get(id))
        .unwrap_or_else(|| panic!("{text} の型がない"));
    show(t)
}

/// expr_types に型がない式のソースの文字列。
fn untyped(src: &str) -> Vec<String> {
    let (file, m, c) = checked(src);
    let mut nodes = Vec::new();
    walk_stmts(&m.body, &mut nodes);
    nodes
        .iter()
        .filter(|(id, _)| !is_stmt(&m.body, *id) && !c.main.expr_types.contains_key(id))
        .map(|(_, sp)| text_of(&file, *sp).to_string())
        .collect()
}

fn is_stmt(ss: &[Stmt], id: NodeId) -> bool {
    ss.iter().any(|s| {
        s.id == id
            || match &s.kind {
                StmtKind::If { branches, orelse } => {
                    branches.iter().any(|(_, b)| is_stmt(&b.stmts, id))
                        || orelse.as_ref().is_some_and(|b| is_stmt(&b.stmts, id))
                }
                StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
                    is_stmt(&body.stmts, id)
                }
                _ => false,
            }
    })
}

// ---- 計画の Step 1 のテスト ----

#[test]
fn arithmetic_types() {
    assert_eq!(
        types(
            "a = 1\nb = a / 2\nc = a // 2\nd = 7 % -3\ne = \"ab\" * 2\nf = 1 < 2.5\ng = True + 1\n"
        ),
        "a: int\nb: float\nc: int\nd: int\ne: str\nf: bool\ng: int"
    );
}

#[test]
fn type_changes() {
    assert_eq!(
        errs("x = 1\nx = 2.5\n"),
        vec!["x は int の変数なので、float は入れられません"]
    );
    assert_eq!(
        errs("x = 1\nx += 0.5\n"),
        vec!["x は int の変数なので、float は入れられません"]
    );
    assert_eq!(
        errs("y = 1 + \"a\"\n"),
        vec!["+ は int と str の組み合わせに使えません"]
    );
}

#[test]
fn tuples_and_builtins() {
    assert_eq!(
        types("t = (1, \"a\")\na, b = t\n"),
        "t: tuple[int, str]\na: int\nb: str"
    );
    assert_eq!(types("n = int(input())\ns = input()\n"), "n: int\ns: str");
    assert_eq!(
        errs("print(min(1, 2.5))\n"),
        vec!["min と max には int と float を混ぜて渡せません"]
    );
    assert_eq!(
        errs("w = 9223372036854775808\n"),
        vec!["整数が大きすぎます（64 ビットに収まりません）"]
    );
    assert_eq!(types("q, r = divmod(7, 2)\n"), "q: int\nr: int");
    assert_eq!(types("s = \"abc\"\nc = s[-1]\n"), "s: str\nc: str");
    assert_eq!(
        errs("t = (1, 2)\nprint(t[2])\n"),
        vec!["添字 2 は長さ 2 のタプルの範囲外です"]
    );
}

#[test]
fn for_and_range() {
    assert_eq!(types("for ch in \"abc\":\n  print(ch)\n"), "ch: str");
    assert_eq!(
        types("n = 3\nfor i in range(1, =n):\n  print(i)\n"),
        "n: int\ni: int"
    );
    assert_eq!(
        errs("print(=1)\n"),
        vec!["= を付けられるのは range の始まりと終わりだけです"]
    );
    assert_eq!(
        errs("for i in range(1, 9, =2):\n  pass\n"),
        vec!["= を付けられるのは range の始まりと終わりだけです"]
    );
}

#[test]
fn lists() {
    assert_eq!(
        types("a = [1, 2]\nb = [[1], []]\nc = a + a\nd = [0] * 3\ne = a[0]\nf = 2 * a\n"),
        "a: list[int]\nb: list[list[int]]\nc: list[int]\nd: list[int]\ne: int\nf: list[int]"
    );
    assert_eq!(errs("a = [1, \"a\"]\n"), vec!["型が合いません：int と str"]);
    assert_eq!(errs("a = [1, 2.5]\n"), vec!["型が合いません：int と float"]);
    assert_eq!(
        errs("s = \"ab\"\ns[0] = \"c\"\n"),
        vec!["str の要素には代入できません"]
    );
    assert_eq!(
        errs("for x in 5:\n    pass\n"),
        vec!["int は繰り返しに使えません"]
    );
    assert_eq!(
        errs("for x in (1, \"a\"):\n    pass\n"),
        vec!["tuple[int, str] は繰り返しに使えません"]
    );
    has_types(
        "t = 0\nfor d in (1, -1):\n    t += d\n",
        &["t: int", "d: int"],
    );
    assert!(op_of("a = [1]\nb = a < a\n", "a < a").contains("Seq"));
}

#[test]
fn one_type_per_def() {
    // 作者の決定：関数ごとに型を1つに決める（設計書の「型」の例）。単一化の診断は、合わない
    // 要素の型ではなく、引数の型全体を示す。
    assert_eq!(
        errs("def first(a):\n    return a[0]\nx = first([1])\ny = first([\"a\"])\n"),
        vec!["型が合いません：list[int] と list[str]"]
    );
    assert_eq!(
        types("def first(a):\n    return a[0]\nx = first([1])\ny = first([2])\n"),
        "x: int\ny: int"
    );
    assert_eq!(
        errs("def f(a, k=0):\n    return a + k\nf(1, \"x\")\n"),
        vec!["型が合いません：int と str"]
    );
    // 型の決まらない呼び出しを後回しにしていた例も、その場で決まる
    assert_eq!(
        types("x = []\ndef add(a):\n    a.append(1)\nadd(x)\n"),
        "x: list[int]"
    );
    let rec = "def f(a, n):\n    a.append(1)\n    if n > 0:\n        f([], n - 1)\n    return\nf([5], 3)\n";
    assert!(errs(rec).is_empty());
    let never = "def f(a, n):\n    if n > 0:\n        f([], n - 1)\n    return\nf([], 3)\n"; // 要素は int（判断4）
    assert!(errs(never).is_empty());
    // Task 6 の既知の限界だった形も通る（Python も通る）
    assert!(
        errs("def f(n):\n    return n + 1.5\nx = []\nfor v in x:\n    print(f(v + v))\n")
            .is_empty()
    );
    // 通らないもの（Python では通る。`solve` の説明を参照）。
    for arg in ["v * 2", "v + v + v"] {
        assert_eq!(
            errs(&format!(
                "def f(n):\n    return n + 1.5\nx = []\nfor v in x:\n    print(f({arg}))\n"
            )),
            vec!["型が合いません：float と int"],
            "{arg}"
        );
    }
    // 使わない関数は、型が決まらなくても誤りにせず、C++ も作らない
    assert!(errs("def g(a):\n    return a\n").is_empty());
    assert!(errs("def g(a):\n    return h(a)\ndef h(b):\n    return b\n").is_empty());
}

#[test]
fn list_methods() {
    assert_eq!(types("a = []\na.append(3)\n"), "a: list[int]"); // 設計書の例
    assert_eq!(
        types("def add(a):\n    a.append(1)\nx = []\nadd(x)\n"),
        "x: list[int]"
    ); // 持ち越し
    assert_eq!(types("x = []\nprint(len(x))\n"), "x: list[int]");
    let src =
        "d = []\ndef f(a, i):\n    if i < 3:\n        a.append(i)\n        f(a, i + 1)\nf(d, 0)\n";
    assert_eq!(types(src), "d: list[int]");
    assert_eq!(run(src).2.unwrap().functions.len(), 1);
    assert_eq!(
        errs("a = [1]\na.add(2)\n"),
        vec!["list[int] の add は使えません"]
    );
    assert_eq!(
        errs("a = [1]\na.append(\"x\")\n"),
        vec!["型が合いません：int と str"]
    );
}

// ---- リスト（計画の外のテスト） ----

#[test]
fn list_statements() {
    let src = "a = [1]\na[0] += 1\na += [2]\na *= 2\nb = len(a)\nc = 1 in a\nd = a[0]\ndel a[0]\n";
    assert_eq!(op_of(src, "a[0] += 1"), "IntArith(Add)");
    assert_eq!(op_of(src, "a += [2]"), "ListExtend");
    assert_eq!(op_of(src, "a *= 2"), "ListRepeatInPlace");
    assert_eq!(op_of(src, "len(a)"), "Builtin(Len)");
    assert_eq!(op_of(src, "1 in a"), "Compare([In { negate: false }])");
    assert_eq!(op_of(src, "a[0]"), "ListIndex");
    let src = "a = [1]\nb = a + a\nc = 2 * a\n";
    assert_eq!(op_of(src, "a + a"), "ListConcat");
    assert_eq!(op_of(src, "2 * a"), "ListRepeat { list_on_left: false }");
    assert_eq!(
        types("s = [\"a\"]\ns += \"xy\"\nt = [1]\nt += (2, 3)\nx, y = [1, 2]\n"),
        "s: list[str]\nt: list[int]\nx: int\ny: int"
    );
    assert_eq!(
        types("g = [[0] * 2] * 3\ng[0][1] = 5\ng[1][0] += 2\nv: tuple[int, ...]\nw = v[0]\n"),
        "g: list[list[int]]\nv: tuple[int, ...]\nw: int"
    );
    assert_eq!(
        types("a = [(1, \"x\")]\nfor n, s in a:\n    pass\nfor p, q in [[1, 2]]:\n    pass\n"),
        "a: list[tuple[int, str]]\nn: int\ns: str\np: int\nq: int"
    );
}

#[test]
fn list_errors() {
    assert_eq!(
        errs("a = [1]\na[0] = \"x\"\n"),
        vec!["型が合いません：int と str"]
    );
    assert_eq!(
        errs("a = [1]\na[0] += 0.5\n"),
        vec!["型が合いません：int と float"]
    );
    assert_eq!(
        errs("t = (1, 2)\nt[0] = 3\n"),
        vec!["tuple[int, int] の要素には代入できません"]
    );
    assert_eq!(
        errs("a = [1]\na += 5\n"),
        vec!["int は繰り返しに使えません"]
    );
    assert_eq!(
        errs("a = [1]\na += [\"x\"]\n"),
        vec!["型が合いません：int と str"]
    );
    assert_eq!(
        errs("a = [1]\nb = a + \"x\"\n"),
        vec!["+ は list[int] と str の組み合わせに使えません"]
    );
    assert_eq!(
        errs("a = [1]\nb = a[\"x\"]\n"),
        vec!["[] は list[int] と str の組み合わせに使えません"]
    );
    assert_eq!(
        errs("a = [{1}]\nb = a < a\n"),
        vec!["< は list[set[int]] と list[set[int]] の組み合わせに使えません"]
    );
    assert_eq!(
        errs("a = [1]\nb = \"x\" in a\n"),
        vec!["in は str と list[int] の組み合わせに使えません"]
    );
    assert_eq!(errs("print(*5)\n"), vec!["int は繰り返しに使えません"]);
    assert_eq!(
        errs("s = \"ab\"\ndel s[0]\n"),
        vec![msg::unsupported("この del")]
    );
    assert_eq!(
        errs("a = [1]\ndel a[0], a\n"),
        vec![msg::unsupported("この del")]
    );
    // 要素の型の誤りは、使った式だけに出す。
    assert_eq!(
        errs("a = [1, \"a\"]\nb = a[0] + 1\nprint(a)\n"),
        vec!["型が合いません：int と str"]
    );
}

#[test]
fn input_block_and_annotations() {
    assert_eq!(
        types("input:\n  n, m: int\n  k: int1\n  s: str\n  x: float\n"),
        "n: int\nm: int\nk: int\ns: str\nx: float"
    );
    assert_eq!(errs("x: int = \"a\"\n"), vec!["型が合いません：int と str"]);
    assert_eq!(types("x: float\nx = 1.5\n"), "x: float");
}

#[test]
fn input_arrays_and_tuples() {
    assert_eq!(
        types(
            "input:\n  n: int\n  a: [int; n]\n  g: [[int1; 2]; n]\n  e: [(int1, str); n]\n  p: (int, float)\n"
        ),
        "n: int\na: list[int]\ng: list[list[int]]\ne: list[tuple[int, str]]\np: tuple[int, float]"
    );
    assert_eq!(
        errs("input:\n  a: [int; \"x\"]\n"),
        vec!["型が合いません：int と str"]
    );
    // 数には外の変数と式を使える。1行に書く形と、名前を並べる形も同じ。
    assert_eq!(
        types("k = 3\ninput: a, b: [float; k * 2]\ninput: t: ([str; 2], int)\n"),
        "k: int\na: list[float]\nb: list[float]\nt: tuple[list[str], int]"
    );
    // 数の型が後で int に決まる。
    has_types(
        "x = []\ninput:\n  a: [int; x[0]]\n",
        &["x: list[int]", "a: list[int]"],
    );
    // 同じ行や後の行で読む変数は、数に使えない（名前解決の診断1つだけ）。
    assert_eq!(
        errs("input:\n  a: [int; n]\n  n: int\n"),
        vec!["n は定義されていません"]
    );
    assert_eq!(
        errs("input:\n  n, a: [int; n]\n"),
        vec!["n は定義されていません"]
    );
    assert_eq!(
        errs("def f():\n  input:\n    a: [int; n]\n    n: int\n  return a\nprint(f())\n"),
        vec!["n はこの関数の変数です（4行目で代入しています）"]
    );
    // 読んだ値の型は、変数の型と合わなければならない。
    assert_eq!(
        errs("a = [\"x\"]\ninput:\n  a: [int; 2]\n"),
        vec!["a は list[str] の変数なので、list[int] は入れられません"]
    );
}

#[test]
fn and_or_and_if_expr() {
    assert_eq!(
        types("a = 3\nb = a or 5\nc = a > 0 and a < 5\n"),
        "a: int\nb: int\nc: bool"
    );
    assert_eq!(types("x = if 1 > 0: \"y\" else: \"n\"\n"), "x: str");
}

#[test]
fn mismatch_labels() {
    let (file, _, _, ds) = run("x = 1\nx = 2.5\n");
    assert_eq!(ds.len(), 1);
    let text = |sp: Span| text_of(&file, sp);
    let primary = ds[0].labels.iter().find(|l| l.primary).unwrap();
    assert_eq!(text(primary.span), "2.5");
    assert_eq!(file.line_col(primary.span.start as usize), (2, 5));
    let secondary = ds[0].labels.iter().find(|l| !l.primary).unwrap();
    assert_eq!(text(secondary.span), "x");
    assert_eq!(file.line_col(secondary.span.start as usize), (1, 1));
    assert_eq!(secondary.message, "ここで int になっています");
    assert_eq!(
        ds[0].help.as_deref(),
        Some("別の名前の変数を使ってください")
    );

    let (file, _, _, ds) = run("x: int = \"a\"\n");
    let primary = ds[0].labels.iter().find(|l| l.primary).unwrap();
    assert_eq!(text_of(&file, primary.span), "\"a\"");
    assert_eq!(primary.message, "ここで str として使っています");
    let secondary = ds[0].labels.iter().find(|l| !l.primary).unwrap();
    assert_eq!(text_of(&file, secondary.span), "int");
    assert_eq!(secondary.message, "ここで int になっています");
}

pub(super) fn text_of(file: &SourceFile, sp: Span) -> &str {
    &file.text[sp.start as usize..sp.end as usize]
}

// ---- 計画の外のテスト ----

#[test]
fn input_then_arith() {
    assert_eq!(types("x = int(input())\ny = x * 2\n"), "x: int\ny: int");
}

#[test]
fn comparison_chain() {
    let src = "x = 2\nb = 1 < x <= 3\n";
    assert_eq!(op_of(src, "1 < x <= 3"), "Compare([Int, Int])");
    assert_eq!(types(src), "x: int\nb: bool");
    assert_eq!(
        op_of("b = 1 < 2.5 == 2.5\n", "1 < 2.5 == 2.5"),
        "Compare([Float, Float])"
    );
    assert_eq!(
        errs("b = 1 < 2 < \"a\"\n"),
        vec!["< は int と str の組み合わせに使えません"]
    );
}

#[test]
fn builtin_calls() {
    let src = "print(1, \"a\", sep=\",\")\n";
    assert_eq!(op_of(src, src.trim_end()), "Builtin(Print)");
    assert_eq!(
        errs("print(1, sep=2)\n"),
        vec!["型が合いません：str と int"]
    );
    assert_eq!(
        errs("print(1, file=1)\n"),
        vec!["print に file という引数はありません"]
    );
    let src = "n = int(\"10\", 2)\n";
    assert_eq!(op_of(src, "int(\"10\", 2)"), "Builtin(IntFromStrBase)");
    assert_eq!(types(src), "n: int");
    let src = "a = abs(-1.5)\n";
    assert_eq!(op_of(src, "abs(-1.5)"), "Builtin(AbsFloat)");
    assert_eq!(op_of(src, "-1.5"), "FloatNeg");
    assert_eq!(types(src), "a: float");
    let src = "p = pow(2, 10, 1000)\nq = pow(2, 0.5)\n";
    assert_eq!(op_of(src, "pow(2, 10, 1000)"), "Builtin(PowMod)");
    assert_eq!(op_of(src, "pow(2, 0.5)"), "Builtin(PowFloat)");
    assert_eq!(types(src), "p: int\nq: float");
    let src = "n = len(\"ab\")\nm = len((1, 2))\n";
    assert_eq!(op_of(src, "len(\"ab\")"), "Builtin(LenStr)");
    assert_eq!(op_of(src, "len((1, 2))"), "Builtin(LenTuple)");
    assert_eq!(types(src), "n: int\nm: int");
    let src = "o = ord(\"a\")\nc = chr(97)\n";
    assert_eq!(op_of(src, "ord(\"a\")"), "Builtin(Ord)");
    assert_eq!(op_of(src, "chr(97)"), "Builtin(Chr)");
    assert_eq!(types(src), "o: int\nc: str");
    assert_eq!(
        types(
            "f = float(\"1.5\")\ns = str(3)\nb = bool(\"\")\nm = max(3, 4, 5)\nd = divmod(7.0, 2)\n"
        ),
        "f: float\ns: str\nb: bool\nm: int\nd: tuple[float, float]"
    );
    assert_eq!(errs("print(len(5))\n"), vec!["len は int に使えません"]);
    assert_eq!(
        errs("print(min())\n"),
        vec!["min の引数の数が合いません（1 個のところに 0 個）"]
    );
    assert_eq!(
        errs("s = input(\"> \")\n"),
        vec!["input の引数の数が合いません（0 個のところに 1 個）"]
    );
    assert_eq!(
        errs("print(1, sep=\",\", sep=\";\")\n"),
        vec!["書き方が正しくありません：`sep=` を2回以上書いています"]
    );
}

#[test]
fn sys_calls_and_exit() {
    let src = "import sys\nsys.setrecursionlimit(10 ** 7)\nsys.exit(0)\nexit()\nquit(1)\n";
    assert_eq!(
        op_of(src, "sys.setrecursionlimit(10 ** 7)"),
        "SysSetRecursionLimit"
    );
    assert_eq!(op_of(src, "sys.exit(0)"), "SysExit");
    assert_eq!(op_of(src, "exit()"), "Builtin(Exit)");
    assert_eq!(op_of(src, "quit(1)"), "Builtin(Exit)");
    assert_eq!(
        errs("import sys\nsys.stdin.readline()\n"),
        vec!["このメソッドにはまだ対応していません"]
    );
}

#[test]
fn range_arguments() {
    assert_eq!(types("for i in range(=0, 3):\n  pass\n"), "i: int");
    assert_eq!(types("for i in range(=3):\n  pass\n"), "i: int");
    assert_eq!(
        errs("print(1, =2)\n"),
        vec!["= を付けられるのは range の始まりと終わりだけです"]
    );
    assert_eq!(
        errs("for i in range(1.5):\n  pass\n"),
        vec!["range は float に使えません"]
    );
    assert_eq!(
        errs("for i in range(1, 2, 3, 4):\n  pass\n"),
        vec!["range の引数の数が合いません（3 個のところに 4 個）"]
    );
    assert_eq!(
        errs("r = range(3)\n"),
        vec!["range の値は、for や sum などにそのまま渡してください"]
    );
    assert_eq!(
        errs("for a, b in \"ab\":\n  pass\n"),
        vec!["型が合いません：tuple[?, ?] と str"]
    );
    has_types("for x in (1, 2):\n  pass\n", &["x: int"]);
}

#[test]
fn tuple_and_str_compare() {
    let src = "b = (1, \"a\") < (2, \"b\")\n";
    assert_eq!(op_of(src, "(1, \"a\") < (2, \"b\")"), "Compare([Tuple])");
    assert_eq!(
        errs("b = (1, 2) == (1, 2.5)\n"),
        vec!["== は tuple[int, int] と tuple[int, float] の組み合わせに使えません"]
    );
    let src = "b = \"a\" in \"abc\"\nc = \"z\" not in \"abc\"\n";
    assert_eq!(
        op_of(src, "\"a\" in \"abc\""),
        "Compare([StrIn { negate: false }])"
    );
    assert_eq!(
        op_of(src, "\"z\" not in \"abc\""),
        "Compare([StrIn { negate: true }])"
    );
    assert_eq!(types(src), "b: bool\nc: bool");
    assert_eq!(
        errs("b = 1 in \"abc\"\n"),
        vec!["in は int と str の組み合わせに使えません"]
    );
    // is は同じクラスのオブジェクトどうしだけ（計画3の判断7。None は none_is_not_stored）。
    assert_eq!(
        errs("x = 1\nb = x is 2\n"),
        vec![msg::op_types("is", "int", Some("int"))]
    );
    assert_eq!(
        op_of("b = None == None\n", "None == None"),
        "Compare([None])"
    );
    assert_eq!(op_of("b = True == 1\n", "True == 1"), "Compare([Int])");
    assert_eq!(
        op_of("b = True < False\n", "True < False"),
        "Compare([Bool])"
    );
}

#[test]
fn unary_and_bit_ops() {
    let src = "x = 0\nb = not x\n";
    assert_eq!(op_of(src, "not x"), "Not");
    assert_eq!(types(src), "x: int\nb: bool");
    let src = "b = True & False\nc = True | 2\n";
    assert_eq!(op_of(src, "True & False"), "BoolBit(And)");
    assert_eq!(op_of(src, "True | 2"), "IntBit(Or)");
    assert_eq!(types(src), "b: bool\nc: int");
    let src = "n = ~5\nm = -True\n";
    assert_eq!(op_of(src, "~5"), "IntInvert");
    assert_eq!(op_of(src, "-True"), "IntNeg");
    assert_eq!(types(src), "n: int\nm: int");
    assert_eq!(errs("n = -\"a\"\n"), vec!["- は str に使えません"]);
    assert_eq!(
        errs("n = 1.5 << 2\n"),
        vec!["<< は float と int の組み合わせに使えません"]
    );
    let src = "s = \"ab\" + \"c\"\nt = (1,) + (\"a\",)\nr = 3 * \"ab\"\n";
    assert_eq!(op_of(src, "\"ab\" + \"c\""), "StrConcat");
    assert_eq!(op_of(src, "(1,) + (\"a\",)"), "TupleConcat");
    assert_eq!(op_of(src, "3 * \"ab\""), "StrRepeat { str_on_left: false }");
    assert_eq!(types(src), "s: str\nt: tuple[int, str]\nr: str");
    assert_eq!(op_of("x = 2 ** 10\n", "2 ** 10"), "IntPow");
    assert_eq!(op_of("x = 7 / 2\n", "7 / 2"), "FloatArith(Div)");
    assert_eq!(op_of("x = 7 % 2.0\n", "7 % 2.0"), "FloatArith(Mod)");
}

#[test]
fn and_or_ops() {
    let src = "a = 3\nb = a or 5\nc = a > 0 and a < 5\n";
    assert_eq!(op_of(src, "a or 5"), "AndOr { bool_only: false }");
    assert_eq!(op_of(src, "a > 0 and a < 5"), "AndOr { bool_only: true }");
    assert_eq!(
        errs("b = 1 and \"a\"\n"),
        vec!["and は int と str の組み合わせに使えません"]
    );
}

#[test]
fn for_reassigns_outer_variable() {
    assert_eq!(
        types("c = \"z\"\nfor c in \"ab\":\n  print(c)\nprint(c)\n"),
        "c: str"
    );
    assert_eq!(
        errs("c = 1\nfor c in \"ab\":\n  pass\n"),
        vec!["c は int の変数なので、str は入れられません"]
    );
}

#[test]
fn checking_goes_on_after_unsupported() {
    assert_eq!(
        errs("a = [*\"ab\"]\nb = 1 + \"x\"\n"),
        vec![
            "* による展開にはまだ対応していません",
            "+ は int と str の組み合わせに使えません"
        ]
    );
    // 対応していない式から作った変数を使っても、ほかの診断は出ない。
    assert_eq!(
        errs("a = [*\"ab\"]\nprint(a)\nb = a + 1\nx = 1\nx = 2.5\n"),
        vec![
            "* による展開にはまだ対応していません",
            "x は int の変数なので、float は入れられません"
        ]
    );
    assert_eq!(
        errs("y = 1 + \"a\"\ny = 2.5\nz = y * 2\n"),
        vec!["+ は int と str の組み合わせに使えません"]
    );
}

#[test]
fn unsupported_constructs() {
    let one = |src: &str, what: &str| {
        assert_eq!(errs(src), vec![msg::unsupported(what)], "{src}");
    };
    one("x = 1\ndel x\n", "この del");
    one("s = {*\"ab\"}\n", "* による展開");
    one("print(c for c in \"ab\")\n", "ここでのジェネレータ式");
    one("a = [1]\na[0:1] = [2]\n", "スライスへの代入");
    one("a = [1]\ndel a[0:1]\n", "この del");
    one("t = (1, 2)\nu = t[:1]\n", "この添字");
    one("a = [1]\nb = [*a]\n", "* による展開");
    one("t = (1, 2)\nprint(max(*t))\n", "* による展開");
    one("t = (1, 2)\nu = (*t, 3)\n", "* による展開");
    one("t = (1, 2)\nk = 0\nprint(t[k])\n", "この添字");
    one("x: Callable = 1\n", "この型注釈");
    one("f = print\n", "この関数を値として使うこと");
}

#[test]
fn undefined_names_do_not_cascade() {
    assert_eq!(
        errs("y = z + 1\nprint(y)\n"),
        vec!["z は定義されていません"]
    );
    assert_eq!(errs("print(foo(1))\n"), vec!["foo は定義されていません"]);
    assert_eq!(
        errs("import math\nprint(math.sqrt(2))\n"),
        vec!["math は定義されていません"]
    );
}

#[test]
fn if_branches_and_hoisting() {
    assert_eq!(
        types(
            "c = 1\nif c > 0:\n  a = \"p\"\nelif c < 0:\n  a = \"n\"\nelse:\n  a = \"z\"\nprint(a)\n"
        ),
        "c: int\na: str"
    );
    assert_eq!(
        errs("c = 1\nif c:\n  a = 1\nelse:\n  a = \"x\"\n"),
        vec!["a は int の変数なので、str は入れられません"]
    );
    assert_eq!(
        errs("x = if True: 1 else: \"a\"\n"),
        vec!["型が合いません：int と str"]
    );
}

#[test]
fn destructuring() {
    assert_eq!(
        types("a, b = 1, \"x\"\nb, a = \"y\", 2\n"),
        "a: int\nb: str"
    );
    assert_eq!(
        errs("a, b = (1, 2, 3)\n"),
        vec!["型が合いません：tuple[?, ?] と tuple[int, int, int]"]
    );
    assert_eq!(
        errs("a, b = 1, 2\na, b = 3, \"x\"\n"),
        vec!["b は int の変数なので、str は入れられません"]
    );
    assert_eq!(types("x = y = 2.5\n"), "x: float\ny: float");
}

#[test]
fn aug_assign_ops() {
    let src = "s = \"a\"\ns += \"b\"\nn = 1\nn *= 3\n";
    assert_eq!(op_of(src, "s += \"b\""), "StrConcat");
    assert_eq!(op_of(src, "n *= 3"), "IntArith(Mul)");
    assert_eq!(types(src), "s: str\nn: int");
    assert_eq!(
        errs("n = 1\nn /= 2\n"),
        vec!["n は int の変数なので、float は入れられません"]
    );
}

#[test]
fn every_value_expression_has_a_type() {
    let src = "n = int(input())\nt = (n, \"a\")\nfor i in range(1, =n):\n  if i % 2 == 0 and t[0] > 1:\n    print(i, t, sep=\" \")\nwhile n > 0:\n  n -= 1\nassert n == 0, \"x\"\n";
    assert_eq!(
        untyped(src),
        vec!["int", "input", "range(1, =n)", "range", "print"]
    );
    let (_, _, c) = checked(src);
    let all = c
        .main
        .expr_types
        .values()
        .chain(c.main.var_types.values())
        .chain(c.globals.iter().map(|(_, t)| t));
    for t in all {
        assert!(!show(t).contains('?'), "決まっていない型: {}", show(t));
    }
}

#[test]
fn expression_types() {
    assert_eq!(type_of("t = (1, 2.5)\nx = t[-1]\n", "t[-1]"), "float");
    assert_eq!(
        type_of("x = divmod(7, 2)\n", "divmod(7, 2)"),
        "tuple[int, int]"
    );
    assert_eq!(type_of("print(1)\n", "print(1)"), "None");
    assert_eq!(type_of("x = 3 // 2.0\n", "3 // 2.0"), "float");
}

// ---- 保留した制約（推論器を直接使う） ----
//
// Task 8 のモジュール直下のコードでは、演算の時点で型が決まっていない引数は出てこない
// （関数の呼び出しと再帰は Task 9）。そこで推論器を直接使って、保留と解き直しを確かめる。

mod deferred {
    use super::super::{Infer, Rule, Slot};
    use crate::sema::builtins::Builtin;
    use crate::sema::checked::{ArithOp, BuiltinCall, CmpImpl, OpImpl};
    use crate::sema::resolve::Resolution;
    use crate::sema::types::Type;
    use crate::source::Span;
    use crate::syntax::ast::{BinOp, CmpOp, NodeId, UnaryOp};

    const SP: Span = Span { start: 0, end: 0 };

    fn new() -> Infer<'static> {
        Infer::new(Resolution::default())
    }

    fn binary(inf: &mut Infer, id: u32, op: BinOp, l: &Type, r: &Type) -> Type {
        let args = vec![(l.clone(), SP), (r.clone(), SP)];
        inf.rule(NodeId(id), SP, Rule::Binary(op), args)
    }

    fn op(inf: &Infer, id: u32) -> Option<OpImpl> {
        inf.slots[0].body.ops.get(&NodeId(id)).cloned()
    }

    fn messages(inf: &Infer) -> Vec<String> {
        inf.diags.iter().map(|d| d.message.clone()).collect()
    }

    #[test]
    fn operand_decided_later() {
        let mut inf = new();
        let a = inf.store.fresh();
        let r = binary(&mut inf, 1, BinOp::Add, &a, &Type::Int);
        assert!(
            matches!(inf.store.resolve(&r), Type::Var(_)),
            "保留されていない"
        );
        assert_eq!(op(&inf, 1), None);
        // 後のコードで a が float に決まる。
        inf.store.unify(&a, &Type::Float, SP).unwrap();
        inf.solve(None);
        assert_eq!(inf.store.zonk(&r), Type::Float);
        assert_eq!(op(&inf, 1), Some(OpImpl::FloatArith(ArithOp::Add)));
        assert!(inf.diags.is_empty());
    }

    #[test]
    fn chained_constraints() {
        let mut inf = new();
        let a = inf.store.fresh();
        let r1 = binary(&mut inf, 1, BinOp::Mul, &a, &Type::Int);
        let r2 = binary(&mut inf, 2, BinOp::Add, &r1, &Type::Float);
        let r3 = binary(&mut inf, 3, BinOp::FloorDiv, &r1, &Type::Int);
        inf.store.unify(&a, &Type::Int, SP).unwrap();
        inf.solve(None);
        assert_eq!(inf.store.zonk(&r1), Type::Int);
        assert_eq!(inf.store.zonk(&r2), Type::Float);
        assert_eq!(inf.store.zonk(&r3), Type::Int);
        assert_eq!(op(&inf, 2), Some(OpImpl::FloatArith(ArithOp::Add)));
        assert_eq!(op(&inf, 3), Some(OpImpl::IntArith(ArithOp::FloorDiv)));
    }

    #[test]
    fn one_side_known_gives_the_same_type() {
        let mut inf = new();
        let a = inf.store.fresh();
        let r = binary(&mut inf, 1, BinOp::Add, &a, &Type::Float);
        let b = inf.store.fresh();
        let s = binary(&mut inf, 2, BinOp::Mul, &b, &Type::Str);
        let c = inf.store.fresh();
        inf.begin_compare(NodeId(3), 1);
        let args = vec![(c.clone(), SP), (Type::Str, SP)];
        inf.rule(NodeId(3), SP, Rule::Stage(CmpOp::In, 0), args);
        inf.solve(None);
        assert_eq!(inf.store.zonk(&a), Type::Float);
        assert_eq!(inf.store.zonk(&r), Type::Float);
        // str * x の x は int にする（str にすると * が使えない）。
        assert_eq!(inf.store.zonk(&b), Type::Int);
        assert_eq!(inf.store.zonk(&s), Type::Str);
        assert_eq!(op(&inf, 2), Some(OpImpl::StrRepeat { str_on_left: false }));
        assert_eq!(inf.store.zonk(&c), Type::Str);
        assert_eq!(
            inf.slots[0].stages[&NodeId(3)],
            vec![Some(CmpImpl::StrIn { negate: false })]
        );
        assert!(inf.diags.is_empty());
    }

    #[test]
    fn nothing_known_defaults_to_int() {
        let mut inf = new();
        let (a, b) = (inf.store.fresh(), inf.store.fresh());
        let r = binary(&mut inf, 1, BinOp::Sub, &a, &b);
        let n = inf.rule(
            NodeId(2),
            SP,
            Rule::Unary(UnaryOp::Neg),
            vec![(r.clone(), SP)],
        );
        let s = inf.store.fresh();
        let len = inf.rule(
            NodeId(3),
            SP,
            Rule::Call(Builtin::Len),
            vec![(s.clone(), SP)],
        );
        inf.solve(None);
        for t in [&a, &b, &r, &n, &len] {
            assert_eq!(inf.store.zonk(t), Type::Int);
        }
        assert_eq!(op(&inf, 1), Some(OpImpl::IntArith(ArithOp::Sub)));
        assert_eq!(op(&inf, 2), Some(OpImpl::IntNeg));
        // len の引数は str にする。
        assert_eq!(inf.store.zonk(&s), Type::Str);
        assert_eq!(op(&inf, 3), Some(OpImpl::Builtin(BuiltinCall::LenStr)));
    }

    #[test]
    fn known_side_wins_over_int_default() {
        // a + b と b + 0.5。片方が決まっている制約を先に解くので、a も b も float になる。
        let mut inf = new();
        let (a, b) = (inf.store.fresh(), inf.store.fresh());
        let r = binary(&mut inf, 1, BinOp::Add, &a, &b);
        binary(&mut inf, 2, BinOp::Add, &b, &Type::Float);
        inf.solve(None);
        assert_eq!(inf.store.zonk(&b), Type::Float);
        assert_eq!(inf.store.zonk(&a), Type::Float);
        assert_eq!(inf.store.zonk(&r), Type::Float);
    }

    #[test]
    fn float_result_decides_undecided_operands() {
        // a + b の結果がほかの制約で float に決まった。どちらの引数も決まっていなければ、int では
        // なく float にする（int + int は int で、結果と合わない）。
        let mut inf = new();
        let (a, b, c) = (inf.store.fresh(), inf.store.fresh(), inf.store.fresh());
        let r = binary(&mut inf, 1, BinOp::Add, &a, &b);
        binary(&mut inf, 2, BinOp::Add, &r, &Type::Float);
        let n = inf.rule(
            NodeId(3),
            SP,
            Rule::Unary(UnaryOp::Neg),
            vec![(c.clone(), SP)],
        );
        inf.store.unify(&n, &Type::Float, SP).unwrap();
        inf.solve(None);
        for t in [&a, &b, &r, &c] {
            assert_eq!(inf.store.zonk(t), Type::Float);
        }
        assert_eq!(op(&inf, 1), Some(OpImpl::FloatArith(ArithOp::Add)));
        assert!(inf.diags.is_empty(), "{:?}", messages(&inf));
        // / は int / int でも float なので、int のまま。
        let mut inf = new();
        let (a, b) = (inf.store.fresh(), inf.store.fresh());
        let r = binary(&mut inf, 1, BinOp::Div, &a, &b);
        inf.store.unify(&r, &Type::Float, SP).unwrap();
        inf.solve(None);
        assert_eq!(inf.store.zonk(&a), Type::Int);
        assert_eq!(inf.store.zonk(&b), Type::Int);
    }

    #[test]
    fn poison_is_quiet() {
        let mut inf = new();
        let p = inf.poison();
        let r = binary(&mut inf, 1, BinOp::Add, &p, &Type::Int);
        assert!(inf.is_poisoned(&r));
        // 保留した後で、引数が毒とつながった。
        let a = inf.store.fresh();
        let s = binary(&mut inf, 2, BinOp::Add, &a, &Type::Int);
        let q = inf.poison();
        inf.store.unify(&a, &q, SP).unwrap();
        inf.solve(None);
        assert!(inf.is_poisoned(&s));
        assert_eq!(op(&inf, 2), None);
        inf.report_unresolved();
        assert!(inf.diags.is_empty());
    }

    #[test]
    fn failure_found_while_solving() {
        let mut inf = new();
        let a = inf.store.fresh();
        let r = binary(&mut inf, 1, BinOp::Sub, &a, &Type::Int);
        inf.store.unify(&a, &Type::Str, SP).unwrap();
        inf.solve(None);
        assert_eq!(
            messages(&inf),
            vec!["- は str と int の組み合わせに使えません"]
        );
        assert!(inf.is_poisoned(&r));
    }

    #[test]
    fn default_that_cannot_unify_stops() {
        // a + (a,) の a は「同じ型」にできない（出現検査）。解き直しが止まり、a は決まらない。
        let mut inf = new();
        let a = inf.store.fresh();
        let t = Type::Tuple(vec![a.clone()]);
        binary(&mut inf, 1, BinOp::Add, &a, &t);
        inf.solve(None);
        assert!(matches!(inf.store.resolve(&a), Type::Var(_)));
        assert_eq!(op(&inf, 1), None);
    }

    #[test]
    fn solve_one_body_only() {
        let mut inf = new();
        let a = inf.store.fresh();
        let r0 = binary(&mut inf, 1, BinOp::Add, &a, &Type::Int);
        inf.slots.push(Slot::new(true));
        inf.cur = 1;
        let b = inf.store.fresh();
        let r1 = binary(&mut inf, 2, BinOp::Add, &b, &Type::Float);
        inf.solve(Some(1));
        assert_eq!(inf.store.zonk(&r1), Type::Float);
        assert_eq!(
            inf.slots[1].body.ops[&NodeId(2)],
            OpImpl::FloatArith(ArithOp::Add)
        );
        assert!(matches!(inf.store.resolve(&r0), Type::Var(_)));
        inf.cur = 0;
        inf.solve(None);
        assert_eq!(inf.store.zonk(&r0), Type::Int);
        assert_eq!(op(&inf, 1), Some(OpImpl::IntArith(ArithOp::Add)));
    }

    #[test]
    fn unresolved_once_per_type_variable() {
        let mut inf = new();
        let a = inf.store.fresh();
        inf.record(NodeId(1), Span { start: 4, end: 5 }, a.clone());
        inf.record(NodeId(2), Span { start: 9, end: 10 }, a.clone());
        inf.record(
            NodeId(3),
            Span { start: 12, end: 20 },
            Type::Tuple(vec![a, Type::Int]),
        );
        // 診断だけのコードの式には出さない。
        inf.slots.push(Slot::new(false));
        inf.cur = 1;
        let b = inf.store.fresh();
        inf.record(NodeId(4), SP, b);
        inf.report_unresolved();
        assert_eq!(messages(&inf), vec!["型が決まりません"]);
        assert_eq!(inf.diags[0].primary_span(), Span { start: 4, end: 5 });
    }
}

#[test]
fn more_errors() {
    // 連鎖は最初に失敗した段で止まる（Python もそこで例外になる）。
    assert_eq!(
        errs("x = 1 < \"a\" < 2\n"),
        vec!["< は int と str の組み合わせに使えません"]
    );
    assert_eq!(
        errs("s = \"ab\"\nc = s[\"a\"]\n"),
        vec!["[] は str と str の組み合わせに使えません"]
    );
    assert_eq!(errs("n = 5\nc = n[0]\n"), vec!["[] は int に使えません"]);
    assert_eq!(errs("x = 1\nx()\n"), vec!["() は int に使えません"]);
    assert_eq!(
        errs("x = int(5, 2)\n"),
        vec!["int は int と int の組み合わせに使えません"]
    );
    assert_eq!(
        errs("print(1, end=None)\n"),
        vec!["型が合いません：str と None"]
    );
    assert_eq!(
        errs("x = 1\nfor ch in x:\n  pass\n"),
        vec!["int は繰り返しに使えません"]
    );
    assert_eq!(
        errs("c = \"x\"\nfor c in range(3):\n  pass\n"),
        vec!["c は str の変数なので、int は入れられません"]
    );
    assert_eq!(
        errs("x = (1, 2) * 2\n"),
        vec!["* は tuple[int, int] と int の組み合わせに使えません"]
    );
    assert_eq!(
        errs("print(None < None)\n"),
        vec!["< は None と None の組み合わせに使えません"]
    );
    assert_eq!(
        errs("x = pow(2.0, 3, 5)\n"),
        vec!["pow は float に使えません"]
    );
    assert_eq!(
        errs("t = (1, 2)\nc = t[99999999999999999999]\n"),
        vec!["整数が大きすぎます（64 ビットに収まりません）"]
    );
}

#[test]
fn nested_destructuring_and_annotated_tuple() {
    assert_eq!(
        types("t = (1, (2.5, \"a\"))\na, (b, c) = t\n"),
        "t: tuple[int, tuple[float, str]]\na: int\nb: float\nc: str"
    );
    assert_eq!(
        types("x: tuple[int, str] = (1, \"a\")\ny: int = 2\n"),
        "x: tuple[int, str]\ny: int"
    );
}

#[test]
fn none_is_not_stored() {
    let none = || vec![msg::none_value()];
    assert_eq!(errs("x = None\n"), none());
    assert_eq!(errs("y: None = None\n"), none());
    assert_eq!(errs("x = None\nx = 1\n"), none());
    assert_eq!(errs("x = 1\nx = None\n"), none());
    assert_eq!(errs("def f(a=None):\n  return 1\nf()\n"), none());
    assert_eq!(errs("def g():\n  pass\nt = (1, g())\n"), none());
    assert_eq!(errs("a = [None] * 3\n"), none());
    assert_eq!(
        errs("def g():\n  pass\nprint(g())\ng()\n"),
        Vec::<String>::new()
    );
    // 値を返さない関数の戻り値は、関数の値の型の戻り値の位置に置ける。
    assert_eq!(errs("f = x => print(x)\nf(1)\n"), Vec::<String>::new());
    assert_eq!(
        errs("x = 1\nprint(x is None)\n"),
        vec![msg::unsupported("is None")]
    );
    assert_eq!(
        errs("x = 1\nprint(None is not x)\n"),
        vec![msg::unsupported("is None")]
    );
    let t = "class T:\n  def __init__(self):\n    self.left = None\n";
    assert_eq!(errs(&format!("{t}t = T()\n")), none());
    assert_eq!(errs(&format!("{t}t = T()\nt.left = T()\n")), none());
    let u = "class U:\n  def __init__(self):\n    self.left = 1\nu = U()\nu.left = None\n";
    assert_eq!(errs(u), none());
    assert_eq!(
        errs("from dataclasses import dataclass\n@dataclass\nclass D:\n  x: None = None\n"),
        none()
    );
}

#[test]
fn defs_and_calls_are_checked() {
    // 使わない関数は診断だけのために検査する。x の型は決めないので、x + "a" は誤りにしない。
    assert_eq!(types("def f(x):\n  return x + \"a\"\nn = 1\n"), "n: int");
    // 呼んだ関数は Checked の関数になる（詳しいテストは func.rs）。
    let file = SourceFile::new("t.pto", "def f():\n  return 1\nprint(f() + 1)\n");
    let (m, _) = parse(&file);
    let (c, ds) = check(&m, &file);
    assert!(ds.is_empty(), "{ds:?}");
    let c = c.expect("Checked がない");
    assert_eq!(c.functions.len(), 1);
    assert_eq!(show(&c.functions[0].ret), "int");
}

#[test]
fn parse_error_poison_is_quiet() {
    // 構文解析が診断を出した式は毒になる。check は unresolved を足さない。
    let ds = errs("print(1 +)\n");
    assert_eq!(ds.len(), 1, "{ds:?}");
    assert!(ds[0].starts_with("書き方が正しくありません"), "{ds:?}");
    assert_eq!(
        errs("*a, b = (1, 2)\n"),
        vec!["* による展開にはまだ対応していません"]
    );
    assert_eq!(
        errs("x = 1\nprint(x +)\nx = 2.5\n"),
        vec![
            "書き方が正しくありません：式がありません",
            "x は int の変数なので、float は入れられません"
        ]
    );
}

#[test]
fn print_flush_and_int_base_keyword() {
    let src = "print(1, flush=True)\n";
    assert_eq!(op_of(src, src.trim_end()), "Builtin(Print)");
    assert_eq!(
        errs("print(1, flush=1)\n"),
        vec!["型が合いません：bool と int"]
    );
    let src = "n = int(\"10\", base=2)\n";
    assert_eq!(op_of(src, "int(\"10\", base=2)"), "Builtin(IntFromStrBase)");
    assert_eq!(types(src), "n: int");
    assert_eq!(
        errs("n = int(1.5, base=2)\n"),
        vec!["int は float と int の組み合わせに使えません"]
    );
    assert_eq!(
        errs("n = int(\"10\", 2, base=2)\n"),
        vec!["int の引数の数が合いません（2 個のところに 3 個）"]
    );
    assert_eq!(
        errs("n = int(base=2)\n"),
        vec!["int の引数の数が合いません（1 個のところに 0 個）"]
    );
}

#[test]
fn keyword_values_are_checked() {
    assert_eq!(
        errs("y = 1\nprint(y, flush=1 + \"a\")\n"),
        vec!["+ は int と str の組み合わせに使えません"]
    );
    assert_eq!(
        errs("print(1, zz=1 + \"a\")\n"),
        vec![
            "print に zz という引数はありません",
            "+ は int と str の組み合わせに使えません"
        ]
    );
    assert_eq!(
        errs("print(1, sep=\",\", sep=1 + \"a\")\n"),
        vec![
            "書き方が正しくありません：`sep=` を2回以上書いています",
            "+ は int と str の組み合わせに使えません"
        ]
    );
}

#[test]
fn container_annotations() {
    assert_eq!(
        errs("def f(a: list[int], d: dict[str, set[int]]):\n    return 0\nx: int = f(1, 2)\n")[0],
        "型が合いません：list[int] と int"
    );
    assert_eq!(
        errs("x: tuple[int, ...] = 1\n"),
        vec!["型が合いません：tuple[int, ...] と int"]
    );
    assert_eq!(
        errs("def f(a: Callable):\n    pass\n"),
        vec!["この型注釈にはまだ対応していません"]
    );
}

/// 空のリテラルと空のタプルを繰り返したときの要素の型変数は、empty_elems に入る
/// （最後まで決まらなければ Task 6 が int にする）。
#[test]
fn empty_elems_recorded() {
    let count = |src: &str| {
        let file = SourceFile::new("t.pto", src);
        let (m, _) = parse(&file);
        let (res, _) = super::resolve(&m, &file);
        let mut inf = super::Infer::new(res);
        inf.collect_defs(&m);
        inf.stmts(&m.body);
        inf.empty_elems.len()
    };
    assert_eq!(count("a = []\n"), 1);
    assert_eq!(count("for x in ():\n    pass\n"), 1);
    assert_eq!(count("a = [1]\nfor x in (1, 2):\n    pass\n"), 0);
}

// ---- リストのメソッド（計画の外のテスト） ----

#[test]
fn list_method_ops_and_types() {
    let src = "a = [3, 1]\na.append(2)\nb = a.pop()\nc = a.pop(0)\na.extend([4])\na.insert(0, 5)\na.remove(5)\nd = a.index(4)\ne = a.count(4)\na.sort()\na.sort(reverse=True)\na.reverse()\nf = a.copy()\na.clear()\n";
    let ops = [
        ("a.append(2)", "Append"),
        ("a.pop()", "Pop"),
        ("a.pop(0)", "Pop"),
        ("a.extend([4])", "Extend"),
        ("a.insert(0, 5)", "Insert"),
        ("a.remove(5)", "Remove"),
        ("a.index(4)", "Index"),
        ("a.count(4)", "Count"),
        ("a.sort()", "Sort"),
        ("a.sort(reverse=True)", "Sort"),
        ("a.reverse()", "Reverse"),
        ("a.copy()", "Copy"),
        ("a.clear()", "Clear"),
    ];
    for (text, m) in ops {
        assert_eq!(op_of(src, text), format!("Method(List({m}))"), "{text}");
    }
    assert_eq!(
        types(src),
        "a: list[int]\nb: int\nc: int\nd: int\ne: int\nf: list[int]"
    );
    assert_eq!(type_of(src, "a.append(2)"), "None");
    // extend は、要素の型が合う繰り返しなら何でもよい（a += x と同じ）。
    assert_eq!(
        types("s = []\ns.extend(\"ab\")\nt = [1]\nt.extend((2, 3))\nu = []\nu.extend(t)\n"),
        "s: list[str]\nt: list[int]\nu: list[int]"
    );
    // 引数の型は受け手の要素の型に合わせる。int の引数と reverse= は、決まっていなければ決める。
    assert_eq!(
        types("a = [[1]]\nb = []\na.append(b)\ni = a.index(b)\n"),
        "a: list[list[int]]\nb: list[int]\ni: int"
    );
    assert_eq!(
        types("a = [1.5]\nb = a.pop(True)\na.sort(reverse=1)\n"),
        "a: list[float]\nb: float"
    );
    assert_eq!(types("a = []\na.sort()\n"), "a: list[int]");
    // 受け手の型が後で決まる。
    assert_eq!(
        types("def f(a):\n    return a.pop()\nx = []\ny = f(x)\nx.append(\"s\")\n"),
        "x: list[str]\ny: str"
    );
}

#[test]
fn list_method_errors() {
    let one = |src: &str, want: &str| assert_eq!(errs(src), vec![want.to_string()], "{src}");
    one(
        "a = [1]\na.append(1, 2)\n",
        "append の引数の数が合いません（1 個のところに 2 個）",
    );
    one(
        "a = [1]\na.pop(1, 2)\n",
        "pop の引数の数が合いません（1 個のところに 2 個）",
    );
    one(
        "a = [1]\na.insert(0)\n",
        "insert の引数の数が合いません（2 個のところに 1 個）",
    );
    one(
        "a = [1]\na.sort(1)\n",
        "sort の引数の数が合いません（0 個のところに 1 個）",
    );
    one("a = [1]\na.pop(\"x\")\n", "pop は str に使えません");
    one(
        "a = [1]\na.insert(0.5, 1)\n",
        "insert は float に使えません",
    );
    one(
        "a = [1]\na.append(x=1)\n",
        "append に x という引数はありません",
    );
    one(
        "a = [1]\na.sort(key=1)\n",
        "型が合いません：(int) => ? と int",
    );
    one(
        "a = [1]\na.sort(reverse=\"x\")\n",
        "型が合いません：bool と str",
    );
    one(
        "a = [{1}]\na.sort()\n",
        "sort は list[set[int]] に使えません",
    );
    // 要素の型が後で決まっても、並べられるかを確かめる（決まるまで待つ）。
    one(
        "a = []\na.sort()\na.append({1})\n",
        "sort は list[set[int]] に使えません",
    );
    // 要素の型が最後まで決まらなくても、sort の値（None）は決まっている（診断は要素の1つだけ）。
    one(
        "def f(n):\n    return f(n)\na = [f(1)]\na.sort()\n",
        "型が決まりません",
    );
    one(
        "a = [{1}]\na.sort(1)\n",
        "sort の引数の数が合いません（0 個のところに 1 個）",
    );
    one("s = \"ab\"\ns.sort()\n", "str の sort は使えません");
    one("a = [1]\na.extend(5)\n", "int は繰り返しに使えません");
    one("a = [1]\na.extend([\"x\"])\n", "型が合いません：int と str");
    one("a = [1]\na.remove(\"x\")\n", "型が合いません：int と str");
    one("n = 1\nn.append(2)\n", "int の append は使えません");
    one(
        "t = (1, 2)\nprint(t.count(1))\n",
        "tuple[int, int] の count は使えません",
    );
    one(
        "a = [1]\na.sort(reverse=True, reverse=False)\n",
        "書き方が正しくありません：`reverse=` を2回以上書いています",
    );
    one(
        "a = [1]\nb = [2]\na.extend(*b)\n",
        &msg::unsupported("* による展開"),
    );
    // 引数と受け手の誤りには、診断を重ねない。
    one(
        "a = [1]\na.append(1 + \"x\")\n",
        "+ は int と str の組み合わせに使えません",
    );
    one(
        "a = 1 + \"x\"\na.append(1)\nprint(a.pop())\n",
        "+ は int と str の組み合わせに使えません",
    );
    one(
        "a = [1]\na.add(1 + \"x\")\n",
        "+ は int と str の組み合わせに使えません",
    );
}

#[test]
fn calls_with_undecided_arguments() {
    let functions = |src: &str| run(src).2.expect("Checked がない").functions.len();
    // 再帰の呼び出しが、要素の型を決める append より前にあってもよい。
    let src =
        "d = []\ndef f(a, i):\n    if i < 3:\n        f(a, i + 1)\n        a.append(i)\nf(d, 0)\n";
    assert_eq!(types(src), "d: list[int]");
    assert_eq!(functions(src), 1);
    // 空のリストを渡す呼び出しも、要素の型の決まったリストを渡す呼び出しも、同じ関数。
    let src = "def add(a):\n    a.append(1)\nx = []\nadd(x)\nadd([2])\n";
    assert_eq!(types(src), "x: list[int]");
    assert_eq!(functions(src), 1);
    assert_eq!(op_of(src, "add(x)"), "Call { func: 0 }");
    assert_eq!(op_of(src, "add([2])"), "Call { func: 0 }");
    let src = "def add(a):\n    a.append(1)\nx = []\ny = []\nadd(x)\nadd(y)\n";
    assert_eq!(types(src), "x: list[int]\ny: list[int]");
    assert_eq!(op_of(src, "add(y)"), "Call { func: 0 }");
    // 引数の型は1つなので、違う型の値を入れるリストには使えない。
    assert_eq!(
        errs("def add(a, v):\n    a.append(v)\nx = []\ny = []\nadd(x, 1)\nadd(y, \"s\")\n"),
        vec!["型が合いません：int と str"]
    );
    // 要素の型を int にするより先に、関数の中の使い方で決める。
    assert_eq!(
        types("def add(a):\n    a.append(\"s\")\nx = []\nadd(x)\nprint(len(x))\n"),
        "x: list[str]"
    );
    // 2つの関数の使い方が合わなければ、後で解いた方が誤り。
    let src = "def g(a):\n    a.append(2.5)\ndef h(a):\n    a.append(1)\nx = []\ng(x)\nh(x)\n";
    assert_eq!(errs(src), vec!["型が合いません：float と int"]);
    // 引数を包んで自分に渡すと、引数の型がそれ自身を含むことになる。
    assert_eq!(
        errs("def f(a):\n    f([a])\nx = []\nf(x)\n"),
        vec!["型が合いません：? と list[?]"]
    );
    // 関数の中の空のリストも int になる。
    assert_eq!(types("def f():\n    return []\nx = f()\n"), "x: list[int]");
}

#[test]
fn list_arguments_and_fall_off_end() {
    // 使う関数は、最後まで到達できれば None も返す。呼び出しと本体の制約（fill の append(7)）で
    // 要素の型が int に決まってから確かめるので、first の戻り値の int が None と合わない。
    let src = "def first(a):\n    if len(a) > 0:\n        return a[0]\ndef fill(a):\n    a.append(7)\n    return\nx = []\ny = first(x)\nfill(x)\nprint(y, x)\n";
    let (_, _, _, ds) = run(src);
    let msgs: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(msgs, vec!["型が合いません：int と None"]);
    assert_eq!(
        ds[0].primary_span().start as usize,
        src.find("if len").unwrap()
    );
    // 要素の型が決まらない空のリストなら、戻り値は None に、要素の型も None になる（引数と変数に
    // 入れられないので、none_value が2つ）。
    assert_eq!(
        errs("def first(a):\n    if len(a) > 0:\n        return a[0]\nx = []\nprint(first(x))\n"),
        vec![msg::none_value(); 2]
    );
    // 本体で要素の型を決めない関数も通る。
    for src in [
        "def show(a):\n    for v in a:\n        print(v)\nx = []\nshow(x)\n",
        "def f(a):\n    print(len(a))\nx = []\nf(x)\n",
        "def f(a):\n    pass\nx = []\nf(x)\nprint(x)\n",
    ] {
        assert_eq!(errs(src), Vec::<String>::new(), "{src}");
    }
    // 診断を重ねない。
    assert_eq!(
        errs("def add(a):\n    a.append(1 + \"x\")\nx = []\nadd(x)\n"),
        vec!["+ は int と str の組み合わせに使えません"]
    );
}

#[test]
fn calls_decide_elements_before_defaults() {
    // 演算の既定の型より先に、関数の本体の制約（`append` など）で要素の型を決める。どれも
    // Python で通る。
    let fill_float = "def fill(a):\n    a.append(1.5)\n    a.append(2.5)\npts = []\nfill(pts)\n";
    let fill_int = "def fill(a):\n    a.append(1)\n";
    let cases = [
        (
            "def add(a):\n    a.append(\"s\")\nx = []\nadd(x)\nprint(x[0] + x[0])\n".to_string(),
            "x: list[str]",
        ),
        (
            format!("{fill_float}print(pts[0] + pts[1])\n"),
            "pts: list[float]",
        ),
        (
            format!("{fill_float}print(pts[1] * 2)\n"),
            "pts: list[float]",
        ),
        // 先に呼ぶ関数の中の演算（v + 0.5）より、後で呼ぶ関数の append で決める。
        (
            format!(
                "def show(a):\n    for v in a:\n        print(v + 0.5)\n{fill_int}x = []\nshow(x)\nfill(x)\n"
            ),
            "x: list[int]",
        ),
        (
            format!(
                "def walk(a, i):\n    if i < len(a):\n        walk(a, i + a[i])\n{fill_int}x = []\nwalk(x, 0)\nfill(x)\n"
            ),
            "x: list[int]",
        ),
        (
            "def f(v):\n    if v > 0:\n        f(v - 1)\nx = []\nfor v in x:\n    f(v)\n"
                .to_string(),
            "x: list[int]",
        ),
    ];
    for (src, want) in &cases {
        assert_eq!(errs(src), Vec::<String>::new(), "{src}");
        has_types(src, &[want]);
    }
}

#[test]
fn recursion_with_fresh_lists() {
    // 再帰の呼び出しに新しい `[]` を渡す。どれも Python で通る。
    let rec = "def f(a, n):\n    a.append(1)\n    if n > 0:\n        f([], n - 1)\n    return\n";
    let h9 = format!("{rec}f([5], 3)\n");
    let h7 = format!("{rec}x = []\nf(x, 3)\nprint(x)\n");
    let h10 = "def build(path, n, out):\n    if n == 0:\n        out.append(len(path))\n        return\n    path.append(n)\n    build(path, n - 1, out)\n    build([], n - 1, out)\nres = []\nbuild([], 3, res)\nprint(res)\n".to_string();
    let mr2 = "def f(a, n):\n    a.append(1)\n    if n > 0:\n        g([], n - 1)\n    return\ndef g(b, n):\n    b.append(2)\n    if n > 0:\n        f([], n - 1)\n    return\nx = []\nf(x, 3)\nprint(x)\n".to_string();
    // 本体で要素の型が決まらなくても、空のリストの要素は int になる。
    let h8 = "def f(a, n):\n    if n > 0:\n        f([], n - 1)\n    return\nx = []\nf(x, 3)\nprint(x)\n".to_string();
    let h11 = "g = []\ndef f(a, n):\n    if len(g) > 0:\n        a.append(g[0])\n    if n > 0:\n        f([], n - 1)\n    return\nx = []\nf(x, 2)\nprint(x)\n".to_string();
    for src in [&h9, &h7, &h10, &mr2, &h8, &h11] {
        assert_eq!(errs(src), Vec::<String>::new(), "{src}");
    }
    let functions = |src: &str| run(src).2.expect("Checked がない").functions.len();
    assert_eq!(functions(&h9), 1);
    assert_eq!(functions(&mr2), 2);
    has_types(&h10, &["res: list[int]"]);
    has_types(&h11, &["g: list[int]", "x: list[int]"]);
}

#[test]
fn one_call_decides_the_type_for_all_calls() {
    // f([1]) が f の引数を list[int] に決め、f(x) で x も list[int] になる。後の g の
    // append("s") が合わない（計画2の Task 6 では、呼び出しごとに型を決めて通していた）。
    let src = "def f(a):\n    print(len(a))\ndef g(a):\n    a.append(\"s\")\nf([1])\nx = []\nf(x)\ng(x)\nprint(x)\n";
    assert_eq!(errs(src), vec!["型が合いません：int と str"]);
}

#[test]
fn empty_elements_default_to_int() {
    assert_eq!(errs("print(*[])\n"), Vec::<String>::new());
    assert_eq!(
        types("a = []\nb = [a, []]\n"),
        "a: list[int]\nb: list[list[int]]"
    );
    assert_eq!(types("for x in ():\n    print(x)\n"), "x: int");
    // 演算の既定の型（片方が決まっていれば同じ型）が先に決める。
    assert_eq!(
        types("a = []\nb = a[0] + 1.5\n"),
        "a: list[float]\nb: float"
    );
    // 毒の型には入れない（診断を重ねない）。
    assert_eq!(
        errs("a = [1 + \"x\"]\nb = []\nb.append(a[0])\n"),
        vec!["+ は int と str の組み合わせに使えません"]
    );
}

// ---- 辞書と集合（計画の Step 1） ----

#[test]
fn dicts_and_sets() {
    assert_eq!(
        types("d = {}\nd[\"a\"] = 1\ns = set()\ns.add((1, 2))\ne = {1: [2]}\nf = {1, 2}\n"),
        "d: dict[str, int]\ns: set[tuple[int, int]]\ne: dict[int, list[int]]\nf: set[int]"
    );
    assert_eq!(
        errs("d = {[1]: 2}\n"),
        vec!["list[int] は辞書のキーや集合の要素にできません"]
    );
    assert_eq!(
        errs("s = {1.5}\n"),
        vec!["float は辞書のキーや集合の要素にできません"]
    );
    assert_eq!(
        errs("d = {1: 2}\nx = d.items()\n"),
        vec!["items の値は、for や sum などにそのまま渡してください"]
    );
    assert_eq!(
        errs("d = {1: 2}\nprint(d.get(1))\n"),
        vec!["既定値のない get にはまだ対応していません"]
    );
    assert_eq!(
        errs("b = {1} < {2}\n")[0],
        "< は set[int] と set[int] の組み合わせに使えません"
    );
}

// ---- 辞書と集合（計画の外のテスト） ----

#[test]
fn dict_and_set_ops() {
    let src = "d = {1: \"a\"}\ne = d\nx = d[1]\nd[2] = \"b\"\nd[1] += \"c\"\ndel d[2]\nb = 1 in d\nc = d == e\nn = len(d)\ns = {1}\nt = s | {2}\nu = s & s\nv = s - s\nw = s ^ s\ns |= t\ns &= t\ns -= t\ns ^= t\nk = 2 not in s\nq = s != t\n";
    let ops = [
        ("d[1]", "DictIndex"),
        ("d[1] += \"c\"", "StrConcat"),
        ("1 in d", "Compare([In { negate: false }])"),
        ("d == e", "Compare([Unordered])"),
        ("len(d)", "Builtin(Len)"),
        ("s | {2}", "SetOp(Or)"),
        ("s & s", "SetOp(And)"),
        ("s - s", "SetOp(Sub)"),
        ("s ^ s", "SetOp(Xor)"),
        ("s |= t", "SetOp(Or)"),
        ("s &= t", "SetOp(And)"),
        ("s -= t", "SetOp(Sub)"),
        ("s ^= t", "SetOp(Xor)"),
        ("2 not in s", "Compare([In { negate: true }])"),
        ("s != t", "Compare([Unordered])"),
        ("set()", "Builtin(Set)"),
        ("dict()", "Builtin(Dict)"),
    ];
    let src = format!("{src}y = set()\nz = dict()\n");
    for (text, op) in ops {
        assert_eq!(op_of(&src, text), op, "{text}");
    }
    has_types(
        &src,
        &[
            "d: dict[int, str]",
            "x: str",
            "b: bool",
            "c: bool",
            "s: set[int]",
            "t: set[int]",
            "y: set[int]",
            "z: dict[int, int]",
        ],
    );
    // 代入の左辺と del の添字にも DictIndex を入れる。
    assert_eq!(op_of("d = {1: 2}\nd[3] = 4\n", "d[3]"), "DictIndex");
    // キーの型は、添字・in・メソッドの引数と単一化する。
    assert_eq!(
        types("d = {}\nx = 1 in d\ny = {}\ny[\"k\"] = [1.5]\n"),
        "d: dict[int, int]\nx: bool\ny: dict[str, list[float]]"
    );
    assert_eq!(
        types("def f(k):\n    return k in {\"a\": 1}\nx = f(\"b\")\n"),
        "x: bool"
    );
    // in の左辺は、右辺がコンテナなら要素の型にする（str にしない）。
    assert_eq!(
        types("a = [1]\nfor x in []:\n    print(x in a)\n"),
        "a: list[int]\nx: int"
    );
}

#[test]
fn dict_and_set_methods() {
    let src = "d = {\"a\": 1}\na = d.get(\"a\", 0)\nb = d.pop(\"a\")\nc = d.pop(\"a\", 5)\ne = d.setdefault(\"x\", 2)\nd.clear()\nf = d.copy()\nfor k in d.keys():\n    pass\nfor v in d.values():\n    pass\nfor p in d.items():\n    pass\ns = {1}\ns.add(2)\ns.remove(2)\ns.discard(3)\ns.clear()\nt = s.copy()\n";
    let ops = [
        ("d.get(\"a\", 0)", "Method(Dict(Get))"),
        ("d.pop(\"a\")", "Method(Dict(Pop))"),
        ("d.pop(\"a\", 5)", "Method(Dict(Pop))"),
        ("d.setdefault(\"x\", 2)", "Method(Dict(Setdefault))"),
        ("d.clear()", "Method(Dict(Clear))"),
        ("d.copy()", "Method(Dict(Copy))"),
        ("d.keys()", "Method(Dict(Keys))"),
        ("d.values()", "Method(Dict(Values))"),
        ("d.items()", "Method(Dict(Items))"),
        ("s.add(2)", "Method(Set(Add))"),
        ("s.remove(2)", "Method(Set(Remove))"),
        ("s.discard(3)", "Method(Set(Discard))"),
        ("s.clear()", "Method(Set(Clear))"),
        ("s.copy()", "Method(Set(Copy))"),
    ];
    for (text, op) in ops {
        assert_eq!(op_of(src, text), op, "{text}");
    }
    has_types(
        src,
        &[
            "a: int",
            "b: int",
            "c: int",
            "e: int",
            "f: dict[str, int]",
            "k: str",
            "v: int",
            "p: tuple[str, int]",
            "t: set[int]",
        ],
    );
    assert_eq!(type_of(src, "d.keys()"), "Iterator[str]");
    assert_eq!(type_of(src, "d.values()"), "Iterator[int]");
    assert_eq!(type_of(src, "d.items()"), "Iterator[tuple[str, int]]");
    assert_eq!(type_of(src, "s.add(2)"), "None");
    assert_eq!(type_of(src, "d.clear()"), "None");
    // setdefault の値は、辞書の値（共有する）。
    assert_eq!(
        types("g = {}\ng.setdefault(1, []).append(\"x\")\n"),
        "g: dict[int, list[str]]"
    );
    let one = |src: &str, want: &str| assert_eq!(errs(src), vec![want.to_string()], "{src}");
    one(
        "d = {1: 2}\nd.update({3: 4})\n",
        "dict[int, int] の update は使えません",
    );
    one("s = {1}\nprint(s.pop())\n", "set[int] の pop は使えません");
    one(
        "d = {1: 2}\nprint(d.get())\n",
        "get の引数の数が合いません（2 個のところに 0 個）",
    );
    one(
        "d = {1: 2}\nprint(d.setdefault(1))\n",
        "setdefault の引数の数が合いません（2 個のところに 1 個）",
    );
    one(
        "d = {1: 2}\nprint(d.pop())\n",
        "pop の引数の数が合いません（1 個のところに 0 個）",
    );
    one(
        "d = {1: 2}\nprint(d.get(1, default=0))\n",
        "get に default という引数はありません",
    );
    one(
        "d = {1: 2}\nprint(d.get(\"a\", 0))\n",
        "型が合いません：int と str",
    );
    one(
        "d = {1: 2}\nprint(d.pop(1, \"x\"))\n",
        "型が合いません：int と str",
    );
    one("s = {1}\ns.add(\"a\")\n", "型が合いません：int と str");
    one(
        "s = set()\ns.add([1])\n",
        "list[int] は辞書のキーや集合の要素にできません",
    );
}

#[test]
fn dict_and_set_errors() {
    let one = |src: &str, want: &str| assert_eq!(errs(src), vec![want.to_string()], "{src}");
    one("d = {1: 2, \"a\": 3}\n", "型が合いません：int と str");
    one("s = {1, \"a\"}\n", "型が合いません：int と str");
    one(
        "d = {\"a\": 1}\nprint(d[1])\n",
        "[] は dict[str, int] と int の組み合わせに使えません",
    );
    one(
        "d = {\"a\": 1}\nd[\"b\"] = \"x\"\n",
        "型が合いません：int と str",
    );
    one("s = {1}\nprint(s[0])\n", "[] は set[int] に使えません");
    one("s = {1}\ns[0] = 1\n", "[] は set[int] に使えません");
    one(
        "s = {1}\nt = s | {\"a\"}\n",
        "| は set[int] と set[str] の組み合わせに使えません",
    );
    one(
        "s = {1}\nt = s + s\n",
        "+ は set[int] と set[int] の組み合わせに使えません",
    );
    one(
        "s = {1}\nb = s == {\"a\"}\n",
        "== は set[int] と set[str] の組み合わせに使えません",
    );
    one(
        "d = {1: 2}\nb = d < d\n",
        "< は dict[int, int] と dict[int, int] の組み合わせに使えません",
    );
    one(
        "d = {1: 2}\nb = \"a\" in d\n",
        "in は str と dict[int, int] の組み合わせに使えません",
    );
    one("print(max({1}, {2}))\n", "max は set[int] に使えません");
    // キーと要素にできるのは int・str・bool と、それらのタプル・可変長タプルだけ。
    one(
        "s = {(1, [2])}\n",
        "tuple[int, list[int]] は辞書のキーや集合の要素にできません",
    );
    one(
        "print({None: 1})\n",
        "None は辞書のキーや集合の要素にできません",
    );
    one(
        "s = {{1}}\n",
        "set[int] は辞書のキーや集合の要素にできません",
    );
    one(
        "d: dict[list[int], int] = {}\n",
        "list[int] は辞書のキーや集合の要素にできません",
    );
    one(
        "c: set[list[int]] = set()\n",
        "list[int] は辞書のキーや集合の要素にできません",
    );
    one(
        "def f(s: set[float]):\n    return len(s)\nprint(f({1}))\n",
        "float は辞書のキーや集合の要素にできません",
    );
    // 別々のリテラルの誤りは、それぞれに出す。
    assert_eq!(
        errs("a = {[1]: 2}\nb = {[3]: 4}\n"),
        vec!["list[int] は辞書のキーや集合の要素にできません"; 2]
    );
    // 型が後で決まっても確かめる。
    one(
        "d = {}\nk = []\nk.append(1)\nd[k] = 1\n",
        "list[int] は辞書のキーや集合の要素にできません",
    );
    assert!(
        errs("s = {(1, \"a\", True)}\ndef f(v: tuple[int, ...]):\n    return {v: 1}\n").is_empty()
    );
    assert!(errs("d = {}\ndel d[1]\n").is_empty());
    // set() と dict() の引数は、繰り返し1つまで。
    one(
        "s = set(\"ab\", \"c\")\n",
        "set の引数の数が合いません（1 個のところに 2 個）",
    );
}

#[test]
fn iterator_values() {
    let one = |src: &str, want: &str| assert_eq!(errs(src), vec![want.to_string()], "{src}");
    let d = "d = {1: 2}\n";
    // for、in の右辺、print(*x)、extend・+= の引数には、そのまま渡せる。
    for ok in [
        "for k in d.keys():\n    print(k)\n",
        "for k, v in d.items():\n    print(k, v)\n",
        "print(1 in d.keys(), 2 in d.values(), (1, 2) not in d.items())\n",
        "print(*d.values())\n",
        "a = [0]\na.extend(d.keys())\na += d.values()\nb = [[0]]\nb[0] += d.keys()\n",
    ] {
        assert_eq!(errs(&format!("{d}{ok}")), Vec::<String>::new(), "{ok}");
    }
    // 変数・引数・print の値・リストの要素・return の値には置けない。
    one(
        &format!("{d}print(d.keys())\n"),
        "keys の値は、for や sum などにそのまま渡してください",
    );
    one(
        &format!("{d}a = [d.values()]\n"),
        "values の値は、for や sum などにそのまま渡してください",
    );
    one(
        &format!("{d}def f(x):\n    return x\nfor k in f(d.keys()):\n    pass\n"),
        "keys の値は、for や sum などにそのまま渡してください",
    );
    one(
        &format!("{d}def f():\n    return d.items()\nfor p in f():\n    pass\n"),
        "items の値は、for や sum などにそのまま渡してください",
    );
    // 代入した変数を for で回しても、置いた場所の誤り（1つだけ）。
    one(
        &format!("{d}x = d.keys()\nfor k in x:\n    print(k)\n"),
        "keys の値は、for や sum などにそのまま渡してください",
    );
    // 関数の中でも同じ。
    one(
        "def f(d):\n    x = d.keys()\nf({})\n",
        "keys の値は、for や sum などにそのまま渡してください",
    );
    // 値を使った演算がもう誤りを出していれば、重ねない（1つの誤りに診断は1つ）。
    one(
        &format!("{d}print(len(d.keys()))\n"),
        "len は Iterator[int] に使えません",
    );
    one(
        &format!("{d}x = d.keys()[0]\n"),
        "[] は Iterator[int] に使えません",
    );
    one(
        &format!("{d}print(*d.keys(), sep=d.values())\n"),
        "型が合いません：str と Iterator[int]",
    );
    // 別の誤りの中になければ、それぞれに出す。
    assert_eq!(
        errs(&format!("{d}print(d.keys(), 1 + \"a\")\n")),
        vec![
            "keys の値は、for や sum などにそのまま渡してください",
            "+ は int と str の組み合わせに使えません"
        ]
    );
    let (_, _, _, ds) = run(&format!("{d}x = d.items()\n"));
    assert_eq!(
        ds[0].help.as_deref(),
        Some("何度も使うなら list(...) で包んでください")
    );
}

#[test]
fn in_fixed_tuple() {
    // R7：決まった長さのタプルの in。要素の型を左辺と単一化する。
    assert_eq!(
        types("c = input()\nb = c in (\"a\", \"b\")\nx = []\ny = 3 not in (x[0], 4)\n"),
        "c: str\nb: bool\nx: list[int]\ny: bool"
    );
    assert_eq!(
        op_of(
            "c = \"a\"\nb = c in (\"a\", \"b\")\n",
            "c in (\"a\", \"b\")"
        ),
        "Compare([In { negate: false }])"
    );
    assert_eq!(
        errs("b = \"a\" in (1, 2)\n"),
        vec!["in は str と tuple[int, int] の組み合わせに使えません"]
    );
    assert!(errs("b = 1 in ()\n").is_empty());
}

// ---- 繰り返しを作る関数と受け取る関数（計画の Step 1） ----

#[test]
fn iter_builtins() {
    assert_eq!(
        types(
            "a = [3, 1]\nb = sorted(a)\nc = list(range(3))\nd = tuple(a)\ne = sum(a)\nf = max(\"b\", \"ab\")\n"
        ),
        "a: list[int]\nb: list[int]\nc: list[int]\nd: tuple[int, ...]\ne: int\nf: str"
    );
    assert_eq!(
        types(
            "p = list(enumerate(\"ab\"))\nq = list(zip([1], [\"x\"]))\nr = dict(zip(\"ab\", [1, 2]))\n"
        ),
        "p: list[tuple[int, str]]\nq: list[tuple[int, str]]\nr: dict[str, int]"
    );
    assert_eq!(
        errs("r = range(3)\n"),
        vec!["range の値は、for や sum などにそのまま渡してください"]
    );
    assert_eq!(
        errs("a = [1]\nprint(zip(a, a))\n"),
        vec!["zip の値は、for や sum などにそのまま渡してください"]
    );
    assert_eq!(
        errs("print(sum([\"a\"]))\n"),
        vec!["sum は list[str] に使えません"]
    );
}

// ---- 繰り返しを作る関数と受け取る関数（計画の外のテスト） ----

#[test]
fn iter_builtin_ops_and_types() {
    let src = "a = [3, 1]\ns = \"ab\"\nd = {1: 2.5}\nb1 = list(a)\nb2 = tuple(s)\nb3 = set(a)\nb4 = dict(d)\nb5 = sorted(s, reverse=True)\nb6 = sum(d.values())\nb7 = min(a)\nb8 = max(s)\nb9 = any(a)\nc1 = all(d)\nc2 = list(enumerate(a, start=1))\nc3 = list(zip(a, s, a))\nc4 = list(reversed(a))\nc5 = list(reversed(range(1, =3)))\nc6 = 3 in range(5)\nc7 = list()\nc8 = tuple()\nc9 = min(1, 2)\n";
    let ops = [
        ("list(a)", "Builtin(List)"),
        ("tuple(s)", "Builtin(Tuple)"),
        ("set(a)", "Builtin(Set)"),
        ("dict(d)", "Builtin(Dict)"),
        ("sorted(s, reverse=True)", "Builtin(Sorted)"),
        ("sum(d.values())", "Builtin(Sum)"),
        ("min(a)", "Builtin(MinIter)"),
        ("max(s)", "Builtin(MaxIter)"),
        ("any(a)", "Builtin(Any)"),
        ("all(d)", "Builtin(All)"),
        ("enumerate(a, start=1)", "Builtin(Enumerate)"),
        ("zip(a, s, a)", "Builtin(Zip)"),
        ("reversed(a)", "Builtin(Reversed)"),
        ("reversed(range(1, =3))", "Builtin(ReversedRange)"),
        ("range(5)", "Builtin(Range)"),
        ("list()", "Builtin(List)"),
        ("tuple()", "Builtin(Tuple)"),
        ("min(1, 2)", "Builtin(Min)"),
    ];
    for (text, op) in ops {
        assert_eq!(op_of(src, text), op, "{text}");
    }
    has_types(
        src,
        &[
            "b1: list[int]",
            "b2: tuple[str, ...]",
            "b3: set[int]",
            "b4: dict[int, float]",
            "b5: list[str]",
            "b6: float",
            "b7: int",
            "b8: str",
            "b9: bool",
            "c1: bool",
            "c2: list[tuple[int, int]]",
            "c3: list[tuple[int, str, int]]",
            "c4: list[int]",
            "c5: list[int]",
            "c6: bool",
            "c7: list[int]",
            "c8: tuple[int, ...]",
            "c9: int",
        ],
    );
    assert_eq!(
        type_of(src, "zip(a, s, a)"),
        "Iterator[tuple[int, str, int]]"
    );
    assert_eq!(type_of(src, "range(5)"), "Iterator[int]");
    // range の呼び出しは、reversed の引数に直接書いたときも値を持たない（for と同じ）。
    assert_eq!(
        untyped("x = list(reversed(range(3)))\n"),
        vec!["list", "reversed", "range(3)", "range"]
    );
    // sum は bool を int として足し、空のリストの要素は int にする。
    assert_eq!(types("x = sum([True])\ny = sum([])\n"), "x: int\ny: int");
    // 決まった長さのタプル、文字列、辞書、集合も受け取る。
    assert_eq!(
        types(
            "a = sorted((2, 1))\nb = set(\"ab\")\nc = list({1: \"x\"})\nd = max({2, 7})\ne = min((2.5, 1.5))\n"
        ),
        "a: list[int]\nb: set[str]\nc: list[int]\nd: int\ne: float"
    );
    // dict の引数は2要素のタプルの繰り返しか、辞書（複製）。
    assert_eq!(
        types("d = dict([(1, \"a\")])\ne = dict({\"k\": [1]}.items())\nf = {tuple([1]): 1}\n"),
        "d: dict[int, str]\ne: dict[str, list[int]]\nf: dict[tuple[int, ...], int]"
    );
}

#[test]
fn iter_builtins_wait_for_arguments() {
    // 引数の型が後で決まっても、要素の型から結果の型を決める。
    assert_eq!(
        types(
            "def f(a):\n    return sorted(a)\ndef g(a):\n    return sum(a)\ndef h(a):\n    return list(reversed(a))\nx = f([2, 1])\ny = g([1.5])\nz = h(\"ab\")\nw = dict(enumerate(z))\n"
        ),
        "x: list[int]\ny: float\nz: list[str]\nw: dict[int, str]"
    );
    // 空のままのリストの sum の結果が float に決まっていれば、要素も float にする（Python では通る）。
    assert_eq!(
        types("x = []\ny = sum(x) + 1.5\n"),
        "x: list[float]\ny: float"
    );
    // min・max の繰り返しの要素は、決まってから並べられるかを確かめる。
    assert_eq!(
        errs("a = [[]]\nb = min(a)\na[0].append({1})\n"),
        vec!["min は list[list[set[int]]] に使えません"]
    );
}

#[test]
fn iter_builtin_errors() {
    let one = |src: &str, want: &str| assert_eq!(errs(src), vec![want.to_string()], "{src}");
    one("print(sum(\"ab\"))\n", "sum は str に使えません");
    one(
        "print(sorted([{1}]))\n",
        "sorted は list[set[int]] に使えません",
    );
    one(
        "print(max([{1: 2}]))\n",
        "max は list[dict[int, int]] に使えません",
    );
    one("print(list(5))\n", "int は繰り返しに使えません");
    one("print(min(1))\n", "int は繰り返しに使えません");
    one("print(any(1.5))\n", "float は繰り返しに使えません");
    one(
        "for x in reversed({1}):\n    print(x)\n",
        "reversed は set[int] に使えません",
    );
    one(
        "for x in reversed((1, 2)):\n    print(x)\n",
        "reversed は tuple[int, int] に使えません",
    );
    one("print(dict([1, 2]))\n", "dict は list[int] に使えません");
    one(
        "print(set([[1]]))\n",
        "list[int] は辞書のキーや集合の要素にできません",
    );
    one(
        "print(dict([([1], 2)]))\n",
        "list[int] は辞書のキーや集合の要素にできません",
    );
    one(
        "for i, c in enumerate(\"ab\", \"x\"):\n    pass\n",
        "enumerate は str に使えません",
    );
    one(
        "for i, c in enumerate(\"ab\", 1, start=2):\n    pass\n",
        "enumerate の引数の数が合いません（2 個のところに 3 個）",
    );
    one(
        "print(sorted([1], True))\n",
        "sorted の引数の数が合いません（1 個のところに 2 個）",
    );
    one(
        "print(sorted([1], reverse=\"x\"))\n",
        "型が合いません：bool と str",
    );
    one(
        "for p in zip():\n    pass\n",
        "zip の引数の数が合いません（1 個のところに 0 個）",
    );
    one("print(list(range(1.5)))\n", "range は float に使えません");
    one(
        "print(list(range(1, 9, =2)))\n",
        "= を付けられるのは range の始まりと終わりだけです",
    );
    one(
        "print(list([1], [2]))\n",
        "list の引数の数が合いません（1 個のところに 2 個）",
    );
    one(
        "print(sum([1], 2))\n",
        "sum の引数の数が合いません（1 個のところに 2 個）",
    );
    one(
        "print(max([1], key=1))\n",
        "型が合いません：(int) => ? と int",
    );
    // 作った繰り返しの値は、そのまま渡す。
    one(
        "x = enumerate(\"ab\")\n",
        "enumerate の値は、for や sum などにそのまま渡してください",
    );
    one(
        "x = reversed([1])\n",
        "reversed の値は、for や sum などにそのまま渡してください",
    );
    one(
        "x = reversed(range(3))\n",
        "reversed の値は、for や sum などにそのまま渡してください",
    );
    one(
        "a = [range(3)]\n",
        "range の値は、for や sum などにそのまま渡してください",
    );
    // 受け取る関数の引数には、繰り返しの値をそのまま置ける。
    for ok in [
        "d = {1: 2}\nprint(sorted(d.items()), sum(d.values()), min(d.keys()), list(range(3)))\n",
        "a = [1]\nfor i, (x, y) in enumerate(zip(a, reversed(a))):\n    print(i, x, y)\n",
        "print(any(range(3)), all(zip([1], [2])), set(enumerate(\"a\")), tuple(range(2)))\n",
        "a = [0]\na.extend(range(3))\na += reversed(a)\nprint(*range(5), 3 in range(5), (1,) in zip(a))\n",
    ] {
        assert_eq!(errs(ok), Vec::<String>::new(), "{ok}");
    }
}

#[test]
fn unpacking_iterators() {
    assert_eq!(
        types("x, y = reversed([1, 2])\na, b = range(2)\n[c, d] = zip(\"ab\", [1, 2])\n"),
        "x: int\ny: int\na: int\nb: int\nc: tuple[str, int]\nd: tuple[str, int]"
    );
    // 値の型が後で決まっても、同じ規則で分ける。
    assert_eq!(
        types("def f(a):\n    x, y = reversed(a)\n    return x\nz = f([\"s\"])\n"),
        "z: str"
    );
}

#[test]
fn slices() {
    assert_eq!(
        types("a = [1, 2]\nb = a[::-1]\ns = \"abc\"[1:]\nt = tuple(a)[:1]\n"),
        "a: list[int]\nb: list[int]\ns: str\nt: tuple[int, ...]"
    );
    assert_eq!(
        types("a = [1.5]\nb = a[True:2]\n"),
        "a: list[float]\nb: list[float]"
    );
    assert_eq!(
        errs("a = [1]\nb = a[\"x\":]\n"),
        vec!["[] は list[int] と str の組み合わせに使えません"]
    );
    assert_eq!(errs("x = 5\nb = x[1:]\n"), vec!["[] は int に使えません"]);
    assert_eq!(
        errs("a = [1]\na[0:1] = [2]\n"),
        vec!["スライスへの代入にはまだ対応していません"]
    );
}

#[test]
fn str_methods() {
    assert_eq!(
        types("s = \"a b\"\nw = s.split()\nn = s.count(\"o\")\nj = \",\".join(w)\nb = bin(5)\n"),
        "s: str\nw: list[str]\nn: int\nj: str\nb: str"
    );
    let src = "s = \"a\"\nx = s.split(\",\")\nt = s.strip()\nu = s.replace(\"a\", \"b\", 2)\n\
               c = s.center(5, \"*\")\nz = s.zfill(3)\np = s.startswith(\"a\")\nd = s.isdigit()\n\
               i = s.index(\"a\")\nf = s.rfind(\"a\")\n";
    assert_eq!(
        types(src),
        "s: str\nx: list[str]\nt: str\nu: str\nc: str\nz: str\np: bool\nd: bool\ni: int\nf: int"
    );
    assert_eq!(
        op_of("s = \"a\"\nprint(s.upper())\n", "s.upper()"),
        "Method(Str(Upper))"
    );
    assert_eq!(op_of("print(bin(3))\n", "bin(3)"), "Builtin(Bin)");
    // join は繰り返しを受け取る。
    let src = "s = \"abc\"\na = \",\".join(reversed(s))\nb = \",\".join(sorted(s))\nc = \",\".join(s)\n\
               d = \",\".join({\"x\": 1})\ne = \",\".join((\"a\", \"b\"))\n";
    assert_eq!(types(src), "s: str\na: str\nb: str\nc: str\nd: str\ne: str");
    // 型の誤り。
    assert_eq!(
        errs("x = \",\".join([1])\n"),
        vec!["型が合いません：str と int"]
    );
    assert_eq!(
        errs("x = \"a\".count(1)\n"),
        vec!["型が合いません：str と int"]
    );
    assert_eq!(
        errs("x = \"a\".zfill(\"3\")\n"),
        vec!["zfill は str に使えません"]
    );
    assert_eq!(
        errs("x = \"a\".upper(1)\n"),
        vec!["upper の引数の数が合いません（0 個のところに 1 個）"]
    );
    assert_eq!(
        errs("x = \"a\".replace(\"a\")\n"),
        vec!["replace の引数の数が合いません（2 個のところに 1 個）"]
    );
    assert_eq!(errs("x = \"a\".foo()\n"), vec!["str の foo は使えません"]);
    assert_eq!(
        errs("x = \"a\".startswith((\"a\", \"b\"))\n"),
        vec!["型が合いません：str と tuple[str, str]"]
    );
    assert_eq!(errs("x = bin(\"a\")\n"), vec!["bin は str に使えません"]);
    assert_eq!(errs("x = bin(1.5)\n"), vec!["bin は float に使えません"]);
}

#[test]
fn str_method_optional_arguments() {
    let src = "s = \"a\"\na = s.split(maxsplit=1)\nb = s.split(\",\", 2)\nc = s.split(sep=\",\", maxsplit=1)\n\
               d = s.find(\"a\", 1)\ne = s.rfind(\"a\", 1, -1)\nf = s.count(\"a\", 0, 5)\ng = s.index(\"a\", 1)\n\
               h = s.startswith(\"a\", 1)\ni = s.endswith(\"a\", 1, 2)\nj = s.replace(\"a\", \"b\", count=1)\n";
    assert_eq!(
        types(src),
        "s: str\na: list[str]\nb: list[str]\nc: list[str]\nd: int\ne: int\nf: int\ng: int\nh: bool\ni: bool\nj: str"
    );
    // 引数の数は、Python の最大の数で数える。
    assert_eq!(
        errs("x = \"a\".find(\"a\", 1, 2, 3)\n"),
        vec!["find の引数の数が合いません（3 個のところに 4 個）"]
    );
    assert_eq!(
        errs("x = \"a\".split(\",\", 1, 2)\n"),
        vec!["split の引数の数が合いません（2 個のところに 3 個）"]
    );
    assert_eq!(
        errs("x = \"a\".find()\n"),
        vec!["find の引数の数が合いません（1 個のところに 0 個）"]
    );
    assert_eq!(
        errs("x = \"a\".startswith(\"a\", 0, 1, 2)\n"),
        vec!["startswith の引数の数が合いません（3 個のところに 4 個）"]
    );
    // 型。
    assert_eq!(
        errs("x = \"a\".find(\"a\", \"1\")\n"),
        vec!["find は str に使えません"]
    );
    assert_eq!(
        errs("x = \"a\".split(maxsplit=\"1\")\n"),
        vec!["split は str に使えません"]
    );
    assert_eq!(
        errs("x = \"a\".replace(\"a\", \"b\", count=\"1\")\n"),
        vec!["replace は str に使えません"]
    );
    // None は値でないので、split(None, 1) は maxsplit= で書く。
    assert_eq!(
        errs("x = \"a b\".split(None, 1)\n"),
        vec!["型が合いません：str と None"]
    );
    // 名前で渡せるのは split の sep・maxsplit と replace の count だけ。
    assert_eq!(
        errs("x = \"a\".split(\",\", sep=\",\")\n"),
        vec!["書き方が正しくありません：`sep` に値を2回渡しています"]
    );
    assert_eq!(
        errs("x = \"a\".strip(chars=\"a\")\n"),
        vec!["strip に chars という引数はありません"]
    );
    assert_eq!(
        errs("x = \"a\".ljust(width=3)\n"),
        vec!["ljust に width という引数はありません"]
    );
    assert_eq!(
        errs("x = \"a\".find(\"a\", start=1)\n"),
        vec!["find に start という引数はありません"]
    );
    assert_eq!(
        errs("x = \"a\".replace(old=\"a\", new=\"b\")\n"),
        vec!["replace に old という引数はありません"]
    );
    assert_eq!(
        errs("x = \"a\".replace(\"a\", count=1)\n"),
        vec!["replace の引数の数が合いません（2 個のところに 1 個）"]
    );
}

// ---- 無名関数と関数の値（計画の Step 1 のテスト） ----

#[test]
fn function_values() {
    has_types("f = x => x * 2\ny = f(3)\n", &["f: (int) => int", "y: int"]);
    has_types(
        "a = [\"bb\", \"a\"]\nb = sorted(a, key=len)\nc = list(map(int, a))\nd = list(filter(x => x != \"a\", a))\n",
        &[
            "a: list[str]",
            "b: list[str]",
            "c: list[int]",
            "d: list[str]",
        ],
    );
    assert_eq!(
        types("def sq(x):\n    return x * x\nb = list(map(sq, [1, 2]))\n"),
        "b: list[int]"
    );
    assert_eq!(
        errs("fs = [x => x]\n"),
        vec!["関数の値をここには入れられません"]
    );
    assert_eq!(
        errs("def g():\n    return x => x\ng()\n"),
        vec!["関数の値をここには入れられません"]
    );
    assert_eq!(
        errs("f = x => x\nf = x => x + 1\n"),
        vec!["関数の値をここには入れられません"]
    );
    assert_eq!(
        errs("m = map(int, [\"1\"])\n"),
        vec!["map の値は、for や sum などにそのまま渡してください"]
    );
    assert_eq!(
        errs("b = sorted([\"a\"], key=str.lower)\n"),
        vec!["メソッドを値として使うことにはまだ対応していません"]
    );
    assert_eq!(
        errs("for x in map(print, [1]):\n    pass\n"),
        vec!["この関数を値として使うことにはまだ対応していません"]
    );
}

// ---- 無名関数と関数の値（計画の外のテスト） ----

#[test]
fn lambda_and_call_value_types() {
    has_types(
        "add = (a, b) => a + b\nz = () => 0\nu = add(1.5, 2)\nv = z()\nw = (x => x + 1)(2)\n",
        &[
            "add: (float, int) => float",
            "z: () => int",
            "u: float",
            "v: int",
            "w: int",
        ],
    );
    let src = "f = x => x * 2\ny = f(3)\n";
    assert_eq!(op_of(src, "f(3)"), "CallValue");
    assert_eq!(type_of(src, "x => x * 2"), "(int) => int");
    // 変数を取り込む無名関数。本体は書いたコードで検査する。
    has_types(
        "k = 10\ng = x => x + k\nh = g(1)\n",
        &["g: (int) => int", "h: int"],
    );
    // 関数ごとに型は1つ（無名関数も）。
    assert_eq!(
        errs("f = x => x\na = f(1)\nb = f(\"s\")\n"),
        vec!["型が合いません：int と str"]
    );
    // 引数の数が違う、関数でない値の呼び出し、名前つき引数。
    assert_eq!(
        errs("f = x => x\nb = f(1, 2)\n"),
        vec!["f の引数の数が合いません（1 個のところに 2 個）"]
    );
    assert_eq!(errs("n = 1\nb = n(2)\n"), vec!["() は int に使えません"]);
    assert_eq!(
        errs("f = x => x\nb = f(x=1)\n"),
        vec!["f に x という引数はありません"]
    );
}

#[test]
fn def_and_builtin_names_as_values() {
    // def の名前の型は、その def の型（引数の型と戻り値の型）。
    let src = "def sq(x):\n    return x * x\ng = sq\nb = g(3)\n";
    has_types(src, &["g: (int) => int", "b: int"]);
    assert_eq!(op_of(src, "sq"), "FuncRef { func: 0 }");
    // 値として使うだけの def も、使う関数（Checked::functions に入る）。
    let src = "def inc(x):\n    return x + 1\nb = list(map(inc, [1]))\n";
    assert_eq!(op_of(src, "inc"), "FuncRef { func: 0 }");
    // 組み込み関数の名前は、1引数の呼び出しと同じ規則で戻り値の型を決める。
    let src = "a = [\"1\"]\nb = list(map(int, a))\nc = list(map(len, a))\nd = list(map(float, [1]))\ne = list(map(sorted, a))\nf = list(map(sum, [[1.5]]))\ng = list(map(max, [(1, 2)]))\n";
    has_types(
        src,
        &[
            "b: list[int]",
            "c: list[int]",
            "d: list[float]",
            "e: list[list[str]]",
            "f: list[float]",
            "g: list[int]",
        ],
    );
    assert_eq!(op_of(src, "int"), "BuiltinRef(IntFromStr)");
    assert_eq!(op_of(src, "len"), "BuiltinRef(LenStr)");
    assert_eq!(op_of(src, "sorted"), "BuiltinRef(Sorted)");
    has_types(
        "a = list(map(str, [1]))\nb = list(map(bool, [0]))\nc = list(map(abs, [-1.5]))\nd = list(map(ord, \"a\"))\ne = list(map(chr, [97]))\nf = list(map(list, [\"ab\"]))\ng = list(map(tuple, [[1]]))\nh = list(map(set, [[1]]))\ni = list(map(min, [\"ab\"]))\n",
        &[
            "a: list[str]",
            "b: list[bool]",
            "c: list[float]",
            "d: list[int]",
            "e: list[str]",
            "f: list[list[str]]",
            "g: list[tuple[int, ...]]",
            "h: list[set[int]]",
            "i: list[str]",
        ],
    );
    // 1引数の呼び出しと同じ誤り。
    assert_eq!(
        errs("b = list(map(len, [1]))\n"),
        vec!["len は int に使えません"]
    );
    assert_eq!(
        errs("b = list(map(sorted, [[None]]))\n"),
        vec!["sorted は list[None] に使えません"]
    );
    // 関数の値を、値として使う str・bool に渡す（関数の値の引数として渡したので、置き場所の誤りには
    // ならない）。
    let apply = "def apply(g, x):\n    return g(x)\nf = x => x + 1\n";
    assert_eq!(
        errs(&format!("{apply}print(apply(str, f))\n")),
        vec!["str は (int) => int に使えません"]
    );
    assert_eq!(
        errs(&format!("{apply}print(apply(bool, f))\n")),
        vec!["bool は (int) => int に使えません"]
    );
    // 値として使えない組み込み関数とメソッド。
    let func = vec![msg::unsupported("この関数を値として使うこと")];
    assert_eq!(errs("f = print\n"), func);
    assert_eq!(errs("f = range\n"), func);
    assert_eq!(errs("b = list(map(input, [1]))\n"), func);
    let method = vec![msg::unsupported("メソッドを値として使うこと")];
    assert_eq!(errs("f = \"a\".upper\n"), method);
    assert_eq!(errs("a = [1]\nf = a.append\n"), method);
    assert_eq!(errs("x = str.lower(\"A\")\n"), method);
}

#[test]
fn map_and_filter() {
    has_types(
        "a = [1, 2]\nb = list(map(x => x * 0.5, a))\nc = list(map((x, y) => x + y, \"ab\", \"cd\"))\nd = list(filter(x => x % 2, a))\ne = sum(map(x => x * x, a))\n",
        &["b: list[float]", "c: list[str]", "d: list[int]", "e: int"],
    );
    // 分解の右辺にそのまま置ける。
    has_types("n, m = map(int, \"1 2\".split())\n", &["n: int", "m: int"]);
    assert_eq!(
        errs("b = list(map(x => x))\n"),
        vec!["map の引数の数が合いません（2 個のところに 1 個）"]
    );
    assert_eq!(
        errs("b = list(filter(x => x, [1], [2]))\n"),
        vec!["filter の引数の数が合いません（2 個のところに 3 個）"]
    );
    assert_eq!(
        errs("b = list(map(x => x, 5))\n"),
        vec!["int は繰り返しに使えません"]
    );
    assert_eq!(
        errs("b = list(map(x => x, [1], [2]))\n"),
        vec!["型が合いません：(int, int) => ? と (?) => ?"]
    );
    assert_eq!(
        errs("b = list(map(1, [1]))\n"),
        vec!["型が合いません：(int) => ? と int"]
    );
    assert_eq!(
        errs("x = filter(x => x, [1])\n"),
        vec!["filter の値は、for や sum などにそのまま渡してください"]
    );
}

#[test]
fn key_arguments() {
    has_types(
        "a = [3, -1]\nb = sorted(a, key=x => -x, reverse=True)\nc = min(a, key=abs)\nd = max(\"ab\", \"c\", key=len)\ne = min(1, -2, key=abs)\n",
        &["b: list[int]", "c: int", "d: str", "e: int"],
    );
    // key があれば、要素は並べられなくてよい（並べるのは key の値）。
    has_types(
        "a = [{1}]\na.sort(key=x => 0, reverse=True)\nb = sorted(a, key=x => 0)\nc = max(a, key=x => 0)\n",
        &["a: list[set[int]]", "b: list[set[int]]", "c: set[int]"],
    );
    // 要素の型が後で決まっても、key の引数の型と合わせる。
    has_types(
        "a = []\na.sort(key=x => x[0])\na.append(\"s\")\n",
        &["a: list[str]"],
    );
    assert_eq!(
        errs("b = sorted([1], key=x => None)\n"),
        vec!["sorted は (int) => None に使えません"]
    );
    assert_eq!(
        errs("a = [1]\na.sort(key=x => {x})\n"),
        vec!["sort は (int) => set[int] に使えません"]
    );
    assert_eq!(
        errs("b = max([1], key=x => [None])\n"),
        vec!["max は (int) => list[None] に使えません"]
    );
    // 合わない key の無名関数の引数に、unresolved を重ねない。
    assert_eq!(
        errs("a = [1]\na.sort(key=(x, y) => x)\n"),
        vec!["型が合いません：(int) => ? と (?, ?) => ?"]
    );
    assert_eq!(
        errs("b = sorted([1], key=(x, y) => x)\n"),
        vec!["型が合いません：(int) => ? と (?, ?) => ?"]
    );
    assert_eq!(
        errs("b = sorted([1], key=1)\n"),
        vec!["型が合いません：(int) => ? と int"]
    );
    assert_eq!(
        errs("b = sorted([1], key=x => x, reverse=\"x\")\n"),
        vec!["型が合いません：bool と str"]
    );
    // reverse= の誤りが key= より前に書いてあっても、key の無名関数の引数に unresolved を重ねない。
    for src in [
        "a = [1]\na.sort(reverse=\"x\", key=x => x)\n",
        "a = [1]\na.sort(key=x => x, reverse=\"x\")\n",
        "b = sorted([1], reverse=\"x\", key=x => x)\n",
    ] {
        assert_eq!(errs(src), vec!["型が合いません：bool と str"], "{src}");
    }
    assert_eq!(
        errs("b = min(1, 2.5, key=abs)\n"),
        vec!["min と max には int と float を混ぜて渡せません"]
    );
    assert_eq!(
        errs("b = sorted([\"a\"], key=len, cmp=1)\n"),
        vec!["sorted に cmp という引数はありません"]
    );
}

#[test]
fn function_value_positions() {
    let escape = vec!["関数の値をここには入れられません"];
    // 引数に渡すか、一度だけ代入する変数に入れて使う。ほかの場所には置けない。
    for src in [
        "f = x => x\nprint(f)\n",
        "f = x => x\nt = (f, 1)\n",
        "a = []\na.append(x => x)\n",
        "d = {}\nd[1] = x => x\n",
        "f = x => x\ng = x => f\n",
        "def h(f):\n    return f\nh(x => x)\n",
        "f = x => x\nif f:\n    pass\n",
        "f = x => x\nb = str(f)\n",
        "f = x => x\ndef g():\n    global f\n    f = x => x + 1\ng()\nprint(f(1))\n",
        "def g():\n    global f\n    f = x => x + 1\nf = x => x\ng()\nprint(f(1))\n",
        "def h(f):\n    f = x => x\n    return f(1)\nh(x => x)\n",
        "def h():\n    f = x => x\n    f = x => x + 1\n    return f(1)\nh()\n",
        "f = x => x\nx, y = f, 1\n",
        // 関数の値を作らずに、型だけがコンテナの要素の関数になったもの（要素を呼んだ）。
        "a = []\nfor x in a:\n    print(x(1) + 1)\n",
        "d = {}\nprint(d[1](2) + 1)\n",
    ] {
        assert_eq!(errs(src), escape, "{src}");
    }
    // 一度だけ代入する変数は、モジュール直下でも関数の中でもよい。関数の中の変数も、引数も。
    for src in [
        "f = x => x + 1\nb = f(1)\n",
        "def h(n):\n    f = x => x + n\n    return f(1)\nprint(h(2))\n",
        "def apply(f, x):\n    return f(x)\nprint(apply(x => x + 1, 2))\n",
        "a = b = x => x * 2\nprint(a(1), b(2))\n",
        "f = x => x + 1\ndef g():\n    return f(1)\nprint(g())\n",
        "for i in range(3):\n    f = x => x + i\n    print(f(1))\n",
    ] {
        assert_eq!(errs(src), Vec::<String>::new(), "{src}");
    }
    // 引数の関数を呼ぶ再帰。
    assert_eq!(
        errs(
            "def rec(f, n):\n    if n == 0:\n        return 0\n    return f(n) + rec(f, n - 1)\nprint(rec(x => x * x, 3))\n"
        ),
        Vec::<String>::new()
    );
    // 関数の型が合わなければ、ほかの引数と同じく型の食い違い（関数ごとに型は1つ）。無名関数の
    // 戻り値の型（x + 1）は、まだ決まっていない（本体の演算は、たどり終えた後に解く）。
    let apply = "def apply(f, x):\n    return f(x)\nprint(apply(x => x + 1, 2))\n";
    assert_eq!(
        errs(&format!(
            "{apply}def up(s: str) -> str:\n    return s.upper()\nprint(apply(up, 3))\n"
        )),
        vec!["型が合いません：(int) => ? と (str) => str"]
    );
    assert_eq!(
        errs(&format!("{apply}print(apply(x => x * 0.5, 3))\n")),
        vec!["型が合いません：int と float"]
    );
}

#[test]
fn function_value_cascades() {
    // 無名関数を入れた値の単一化に失敗したら、両側の決まっていない部分を毒にする（診断は1つ）。
    assert_eq!(
        errs("def apply(f, x):\n    return f(x)\n\n\nprint(apply(1, x => x))\n"),
        vec!["型が合いません：(?) => ? と int"]
    );
    assert_eq!(
        errs("n = 1\nn = x => x\n"),
        vec!["n は int の変数なので、(?) => ? は入れられません"]
    );
    // 名前解決が誤りを出した変数への代入。
    assert_eq!(
        errs("def g(f):\n    global h\n    h = f\n\n\ng(x => x)\n"),
        vec!["h は定義されていません"]
    );
    // 本体が毒の無名関数の引数。
    assert_eq!(
        errs("def h():\n    f = x => x + k\n    return f(1)\n\n\nprint(h())\n"),
        vec!["k は定義されていません"]
    );
}

#[test]
fn function_value_arity() {
    // 関数の値の呼び出しの引数の数の誤りは、def の呼び出しと同じ文言（関数の型の食い違いにしない）。
    assert_eq!(
        errs("f = x => x + 1\nprint(f(1, 2))\n"),
        vec!["f の引数の数が合いません（1 個のところに 2 個）"]
    );
    assert_eq!(
        errs("print((x => x)(1, 2))\n"),
        vec!["無名関数の引数の数が合いません（1 個のところに 2 個）"]
    );
    assert_eq!(
        errs("def f(x):\n    return x\n\n\ng = f\nprint(g())\n"),
        vec!["g の引数の数が合いません（1 個のところに 0 個）"]
    );
    // 渡した無名関数の引数に、unresolved を重ねない。
    assert_eq!(
        errs("f = x => x + 1\nprint(f(1, y => y))\n"),
        vec!["f の引数の数が合いません（1 個のところに 2 個）"]
    );
    // 既定値のある def を関数の値として使い、引数の数が合わなければ、ヒントを添える。
    let helps = |src: &str| -> Vec<(String, Option<String>)> {
        run(src)
            .3
            .into_iter()
            .map(|d| (d.message, d.help))
            .collect()
    };
    let hint = Some("既定値のある引数も、関数の値として使うときは省けません".to_string());
    let f = "def f(x, k=1):\n    return x + k\n\n\n";
    assert_eq!(
        helps(&format!("{f}print(list(map(f, [1, 2])))\n")),
        vec![(
            "型が合いません：(int) => ? と (?, int) => ?".to_string(),
            hint.clone()
        )]
    );
    assert_eq!(
        helps(&format!("{f}print(sorted([3, 1], key=f))\n")),
        vec![(
            "型が合いません：(int) => ? と (?, int) => ?".to_string(),
            hint.clone()
        )]
    );
    assert_eq!(
        helps(&format!(
            "{f}def apply(g):\n    return g(1)\n\n\nprint(apply(f))\n"
        )),
        vec![(
            "型が合いません：(int) => ? と (?, int) => ?".to_string(),
            hint
        )]
    );
    // 既定値のない def には添えない。
    assert_eq!(
        helps("def f(x, k):\n    return x + k\n\n\nprint(list(map(f, [1, 2])))\n"),
        vec![(
            "型が合いません：(int) => ? と (?, ?) => ?".to_string(),
            None
        )]
    );
}

// ---- 内包表記とジェネレータ式（計画の Step 1） ----

#[test]
fn comprehensions() {
    has_types(
        "a = [x * 2 for x in range(3) if x]\nb = {x: str(x) for x in a}\nc = {ch for ch in \"aba\"}\nd = sum(x for x in a)\ne = [[0] * 2 for _ in range(3)]\nf = sum(x > 1 for x in a)\n",
        &[
            "a: list[int]",
            "b: dict[int, str]",
            "c: set[str]",
            "d: int",
            "e: list[list[int]]",
            "f: int",
        ],
    );
    assert_eq!(
        errs("for x in (y for y in [1]):\n    pass\n"),
        vec!["ここでのジェネレータ式にはまだ対応していません"]
    );
    assert_eq!(
        errs("a = [x for x in [1]]\nprint(x)\n"),
        vec!["x は定義されていません"]
    );
}

// ---- 内包表記とジェネレータ式（計画の外のテスト） ----

#[test]
fn comprehension_types() {
    let a = "a = [3, 1, 2]\n";
    has_types(
        &format!(
            "{a}p = [(i, s) for i in range(3) if i for s in \"ab\" if s != \"a\"]\nq = [[i * j for j in range(3)] for i in range(3)]\nd = {{\"x\": 1}}\nr = {{v: k for k, v in d.items()}}\nz = [x for x in []]\nu = [y for x in a for y in range(x)]\n"
        ),
        &[
            "p: list[tuple[int, str]]",
            "q: list[list[int]]",
            "r: dict[int, str]",
            "z: list[int]",
            "u: list[int]",
        ],
    );
    // ジェネレータ式は、繰り返しを受け取る組み込み関数と join・extend の引数に置ける。
    has_types(
        &format!(
            "{a}t = tuple(x for x in a)\ns = set(str(x) for x in a)\nm = min(x for x in a)\nn = max((x for x in a), key=x => -x)\no = sorted((x for x in a), reverse=True)\nj = \"\".join(str(x) for x in a)\nl = list(x * 0.5 for x in a)\nk = dict((x, x > 1) for x in a)\ny = any(x > 2 for x in a)\nw = all(x for x in a)\na.extend(x + 1 for x in range(2))\n"
        ),
        &[
            "t: tuple[int, ...]",
            "s: set[str]",
            "m: int",
            "n: int",
            "o: list[int]",
            "j: str",
            "l: list[float]",
            "k: dict[int, bool]",
            "y: bool",
            "w: bool",
        ],
    );
    // 内包表記の変数は内包表記ごとに別の変数（型も別）。外の同じ名前の変数は変わらない。
    has_types(
        "x = 1.5\nb = [x for x in \"ab\"]\nc = [x for x in range(2)]\nd = x\n",
        &["b: list[str]", "c: list[int]", "d: float"],
    );
    // 関数の中でも使える。最初の in の式は外の変数を読む。
    assert!(errs("def f(x):\n    return [x * 2 for x in x if x]\nprint(f([1, 2]))\n").is_empty());
    // 本体の中の無名関数はよい。関数の値を要素にすれば置き場所の誤り。
    assert!(errs("a = [3, 1]\nb = [sorted(a, key=x => x * i) for i in range(2)]\n").is_empty());
    assert_eq!(
        errs("fs = [x => x + i for i in range(3)]\n"),
        vec!["関数の値をここには入れられません"]
    );
}

#[test]
fn comprehension_errors() {
    let one = |src: &str, want: &str| assert_eq!(errs(src), vec![want.to_string()], "{src}");
    let a = "a = [3, 1, 2]\n";
    let here = "ここでのジェネレータ式にはまだ対応していません";
    // 繰り返しを受け取るほかの場所と、値を置くほかの場所には書けない（診断は1つ）。
    // print(*x) の x には書ける（表示の前にリストに集める）。
    assert!(errs(&format!("{a}print(*(v for v in a), sep=\",\")\n")).is_empty());
    for bad in [
        "for x in (v for v in a):\n    pass\n",
        "b = [x for x in (v for v in a)]\n",
        "x, y = (v for v in a)\n",
        "print(1 in (v for v in a))\n",
        "print(list(map(str, (v for v in a))))\n",
        "print(list(filter(None, (v for v in a))))\n",
        "print(list(zip((v for v in a), a)))\n",
        "print(list(enumerate(v for v in a)))\n",
        "print(list(reversed(v for v in a)))\n",
        "print(v for v in a)\n",
        "print(len(v for v in a))\n",
        "a += (v for v in a)\n",
        "def f(x):\n    return 1\nprint(f(v for v in a))\n",
        "def f():\n    return (v for v in a)\nprint(f())\n",
        "b = [(v for v in a)]\n",
        "print(min((v for v in a), 5))\n",
    ] {
        one(&format!("{a}{bad}"), here);
    }
    // 変数に入れると、繰り返しの値の誤り（使う側には重ねない）。
    // for には置けないので、置ける場所は関数の引数とだけ言う。
    let stored = "ジェネレータ式は list や sum などの関数の引数にそのまま書いてください";
    one(&format!("{a}g = (v for v in a)\n"), stored);
    one(&format!("{a}g = (v for v in a)\nprint(sum(g))\n"), stored);
    one(
        &format!("{a}g = (v for v in a)\nfor x in g:\n    print(x)\n"),
        stored,
    );
    let (_, _, _, ds) = run(&format!("{a}g = (v for v in a)\n"));
    assert_eq!(
        ds[0].help.as_deref(),
        Some("何度も使うなら list(...) で包んでください")
    );
    // 中の式の誤り。
    one(
        &format!("{a}print(sum(x for x in 5))\n"),
        "int は繰り返しに使えません",
    );
    one(
        &format!("{a}b = {{[x] for x in a}}\n"),
        "list[int] は辞書のキーや集合の要素にできません",
    );
    one(
        &format!("{a}b = {{[x]: 1 for x in a}}\n"),
        "list[int] は辞書のキーや集合の要素にできません",
    );
    one(
        &format!("{a}print(sum(str(x) for x in a))\n"),
        "sum は Iterator[str] に使えません",
    );
    one(
        &format!("{a}print(\"\".join(x for x in a))\n"),
        "型が合いません：str と int",
    );
    one(
        &format!("{a}b = [x + \"s\" for x in a]\n"),
        "+ は int と str の組み合わせに使えません",
    );
}

#[test]
fn comprehension_targets() {
    // 内包表記の for の代入先は、名前と名前の組だけ（R35）。a[i] などは診断1つで、中の式は読まない。
    let r35 = msg::unsupported("内包表記の for で a[i] に入れる書き方");
    for src in [
        "a = [1, 2]\nprint(a[0] + sum(0 for a[0] in range(5)))\n",
        "g = [[1, 2]]\nprint(g[0][1] + sum(0 for g[0] in [[5, 6]]))\n",
        "a = [1, 2]\nprint([x for x, a[1] in [(1, 2)]])\n",
        "a = [1, 2]\nprint({x: 0 for x in a for a[0] in a})\n",
        "a = [1]\nprint([0 for a.x in [1]])\n",
        "print([0 for 1 in [1]])\n",
        "print([0 for len(x) in [1]])\n",
    ] {
        assert_eq!(errs(src), vec![r35.clone()], "{src}");
    }
    // 名前と名前の組は使える。for 文の a[i] は今までどおり。
    assert!(errs("print([x + y for x, [y, z] in [(1, [2, 3])]])\n").is_empty());
    assert!(errs("a = [0]\nfor a[0] in range(3):\n    print(a)\n").is_empty());
}

#[test]
fn comprehension_target_before_binding() {
    // 内包表記が後の for で値を入れる名前を、それより前の for の in と if で読むと誤り（R36）。
    // Python では UnboundLocalError になる。最初の in の式は外で読む。
    let before = |n: &str| vec![msg::comp_target_before(n)];
    assert_eq!(
        errs("y = [1, 2]\nprint([y for x in [1] for y in y])\n"),
        before("y")
    );
    assert_eq!(
        errs("y = 5\na = [1, 2]\nprint([x for x in a if y > 0 for y in a])\n"),
        before("y")
    );
    // 入れ子：内側の内包表記の最初の in の式は、外の内包表記の中で読む。
    assert_eq!(
        errs("y = [1]\na = [1, 2]\nprint([0 for x in a if [z for z in y] for y in a])\n"),
        before("y")
    );
    // 無名関数の中で読んでも同じ。
    assert_eq!(
        errs("y = 1\na = [1, 2]\nprint([0 for x in a if (k => k + y)(x) for y in a])\n"),
        before("y")
    );
    // def の中でも同じ。
    assert_eq!(
        errs("def f(y):\n    return [y for x in [1] for y in y]\n\n\nprint(f([1]))\n"),
        before("y")
    );
    // 読めるもの：最初の in の式（外の y）、前の for の変数、内側で作り直した同じ名前。
    for ok in [
        "y = [1, 2]\nprint([y for y in y])\n",
        "a = [[1], [2]]\nprint([y for x in a for y in x if y])\n",
        "a = [1, 2]\nprint([0 for x in a if (y => y)(x) for y in a])\n",
        "a = [1, 2]\nprint([0 for x in a if [y for y in a] for y in a])\n",
        "a = [1, 2]\nprint([x for x in a for x in [x, x]])\n",
    ] {
        assert!(errs(ok).is_empty(), "{ok}: {:?}", errs(ok));
    }
}

#[test]
fn format_specs() {
    assert_eq!(
        errs("x = 1.5\nprint(f\"{x:d}\")\n"),
        vec!["書式 \"d\" は float に使えません"]
    );
    // 書式のない部分と空の書式は str(x) と同じで、どの型でもよい。
    for ok in [
        "a = [1]\nd = {\"k\": (1, 2.5)}\nprint(f\"{a} {d} {True} {None} {a:} {True:}\")\n",
        "x = 1\ns = f\"{x:>3}{x:,}{x:#x}{x:.2f}{x:%}\" \"y\"\nt = f\"{1.5:+010.3e}{'a':^5}\"\n",
        // 使わない関数の本体では、引数の型が決まらなくても診断を出さない。
        "def f(x):\n    return f\"{x:.2f}\"\n",
    ] {
        assert!(errs(ok).is_empty(), "{ok}: {:?}", errs(ok));
    }
    has_types("x = 1\ns = f\"{x:>3}{x}\"\n", &["s: str"]);
    let bad = |src: &str, spec: &str, ty: &str| {
        assert_eq!(errs(src), vec![msg::bad_format_spec(spec, ty)], "{src}");
    };
    bad("print(f\"{1:abc}\")\n", "abc", "int");
    bad("print(f\"{1:.2}\")\n", ".2", "int");
    bad("print(f\"{1:,x}\")\n", ",x", "int");
    bad("print(f\"{1.5:.3}\")\n", ".3", "float");
    bad("print(f\"{'a':=5}\")\n", "=5", "str");
    bad("print(f\"{'a':05}\")\n", "05", "str");
    bad("print(f\"{True:>5}\")\n", ">5", "bool");
    bad("print(f\"{None:>5}\")\n", ">5", "None");
    bad("print(f\"{(1, 'a'):>5}\")\n", ">5", "tuple[int, str]");
    bad("print(f\"{1:★>5}\")\n", "★>5", "int");
    // 型がすべて決まってから確かめる（`list[?]` と出さない）。
    bad(
        "a = []\nprint(f\"{a:>3}\")\na.append(\"s\")\n",
        ">3",
        "list[str]",
    );
    // 最後まで決まらない空のリストの要素は int（判断4）。
    bad("a = []\nprint(f\"{a:>3}\")\n", ">3", "list[int]");
    bad(
        "def f(x):\n    return f\"{x:x}\"\n\n\nprint(f(2.5))\n",
        "x",
        "float",
    );
    // 関数の値と繰り返しの値にも、診断は1つ。
    bad(
        "def g():\n    return 1\n\n\nprint(f\"{g:>3}\")\n",
        ">3",
        "() => int",
    );
    bad(
        "a = [1]\nprint(f\"{map(str, a):>3}\")\n",
        ">3",
        "Iterator[str]",
    );
    assert_eq!(
        errs("a = [1]\nprint(f\"{map(str, a)}\")\n"),
        vec![msg::iter_value("map")]
    );
    // 名前の誤りには、書式の診断を重ねない。
    assert_eq!(errs("print(f\"{zz:>3}\")\n"), vec![msg::undefined("zz")]);
    // 式の型が決まらないときは「型が決まりません」の1つだけ。
    assert_eq!(errs("g = x => f\"{x:>3}\"\n"), vec![msg::unresolved()]);
}
