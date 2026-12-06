//! 生成する C++ の形のテスト。動きは tests/programs で確かめるので、ここでは出力を見ないと
//! わからない性質（要素をコピーしないこと）だけを確かめる。

use super::Mode;
use crate::driver::compile_program;
use crate::source::SourceFile;

fn build(src: &str) -> String {
    let file = SourceFile::new("t.pto", src);
    match compile_program(&file, Mode::Build) {
        Ok((cpp, _)) => cpp,
        Err(ds) => {
            let msgs: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
            panic!("診断が出た: {msgs:?}")
        }
    }
}

/// 型 ty の要素を値でコピーする一時変数の宣言（`ty t_N = ….get(…);`）の数。
fn element_copies(cpp: &str, ty: &str) -> usize {
    let head = format!("{ty} t_");
    cpp.match_indices(&head)
        .filter(|(i, _)| {
            let rest = &cpp[i + head.len()..];
            let decl = &rest[..rest.find(';').unwrap_or(rest.len())];
            decl.contains(".get(")
        })
        .count()
}

/// `… & t_N = 初期化;` のうち、初期化の式に文の式 `({ … })` があるものの数。参照が文の式の中の
/// 一時的な値を指しうる（解放後の読み出しや、g++ の -Wdangling-reference になる）。
fn refs_into_statement_exprs(cpp: &str) -> usize {
    cpp.match_indices("& t_")
        .filter(|(i, _)| {
            let rest = cpp[i + 4..].trim_start_matches(|c: char| c.is_ascii_digit());
            let Some(init) = rest.strip_prefix(" = ") else {
                return false;
            };
            init[..init.find(';').unwrap_or(init.len())].contains("({")
        })
        .count()
}

#[test]
fn element_read_is_not_copied() {
    // s[i] の行をコピーせずに参照で持って、j + 1 を評価する（2000×2000 の盤面で時間切れにしない）。
    let cpp = build("s = [\"ab\", \"cd\"]\ni = 0\nj = 0\nprint(s[i][j + 1])\n");
    assert_eq!(element_copies(&cpp, "pt::Str"), 0, "{cpp}");
    assert!(cpp.contains("const pt::Str& t_"), "{cpp}");
    // 関数の中の変数と、入れ子のリストの要素も同じ。
    let cpp = build(
        "def f(g: list[list[str]], i: int, j: int):\n    return g[i][j][j + 1]\n\n\nprint(f([[\"ab\"]], 0, 0))\n",
    );
    assert_eq!(element_copies(&cpp, "pt::Str"), 0, "{cpp}");
}

#[test]
fn element_read_is_copied_when_unsafe() {
    // 後の値が def した関数を呼ぶなら、関数がリストを変えうるので、読んだ要素をコピーして持つ。
    let src = "s = [\"ab\", \"cd\"]\ni = 0\n\n\ndef f():\n    return 1\n\n\nprint(s[i][f()])\n";
    assert_eq!(element_copies(&build(src), "pt::Str"), 1);
    // 関数の結果の要素は、文の終わりで消える一時的なリストを指すので、参照で持たない。
    let src = "def f():\n    return [\"ab\"]\n\n\nj = 0\nprint(f()[0][j + 1])\n";
    assert_eq!(element_copies(&build(src), "pt::Str"), 1);
}

#[test]
fn element_ref_only_to_plain_chain() {
    // 3次元の dp。dp[i][j + 1] は文の式の中で読むので、dp[i][j + 1][k] は参照で持たない。
    let src =
        "dp = [[[1, 2], [3, 4]]]\ni = 0\nj = 0\nk = 1\nprint(dp[i][j + 1][k] + dp[i][j][k])\n";
    let cpp = build(src);
    assert_eq!(refs_into_statement_exprs(&cpp), 0, "{cpp}");
    // 内側の添字の関数が変数に別のリストを入れる。参照は、文の式の中にだけあるリストを指す。
    let src = "g = [[1, 2], [3, 4]]\n\n\ndef f():\n    global g\n    g = [[9, 9], [9, 9]]\n    return 1\n\n\ndef run(j, m):\n    return g[f()][j] + (m + 1)\n\n\nprint(run(0, 2))\n";
    let cpp = build(src);
    assert_eq!(refs_into_statement_exprs(&cpp), 0, "{cpp}");
    assert!(!cpp.contains("const pt::i64& t_"), "{cpp}");
    // 文の式にならなくても、def した関数を呼ぶ要素の読み出しは参照で持たない。
    let src = "def f():\n    return 0\n\n\ndef run(a: list[list[int]], m: int):\n    return a[f()][0] + (m + 1)\n\n\nprint(run([[1]], 2))\n";
    let cpp = build(src);
    assert!(!cpp.contains("const pt::i64& t_"), "{cpp}");
}

#[test]
fn element_read_is_copied_before_list_change() {
    // 後の値がリストを変えるメソッドを呼ぶなら、前に読んだ要素はコピーして持つ。参照で持つと、
    // pop が要素を消した後に読む（Python は a[0] を先に読む）。
    let cpp = build("a = [\"x\"]\nprint(a[0] + a.pop())\n");
    assert_eq!(element_copies(&cpp, "pt::Str"), 1, "{cpp}");
    assert!(!cpp.contains("const pt::Str& t_"), "{cpp}");
    // 受け手の要素も同じ。g[1] を参照で持つと、g.pop() が消した要素に append する。
    let cpp = build("g = [[0], [1]]\ng[1].append(g.pop()[0])\nprint(g)\n");
    assert_eq!(element_copies(&cpp, "pt::List<pt::i64>"), 1, "{cpp}");
    assert!(!cpp.contains("const pt::List<pt::i64>& t_"), "{cpp}");
    // リストを変えないメソッドなら、参照で持ってよい。
    let cpp = build("s = [\"ab\", \"cd\"]\ni = 0\nprint(s[i][s.count(\"ab\")])\n");
    assert_eq!(element_copies(&cpp, "pt::Str"), 0, "{cpp}");
    assert!(cpp.contains("const pt::Str& t_"), "{cpp}");
    // 受け手の要素に値を足すだけなら、受け手を一時変数に入れない（g[u].append(v)）。
    let cpp = build("g = [[0], [1]]\nu = 1\nv = 2\ng[u].append(v)\n");
    assert!(cpp.contains("g_g.get(g_u).append(g_v);"), "{cpp}");
}

/// 生成した C++ にある、利用者の関数の名前（`f_<名前>_<番号>`）を、名前の順に重ねずに並べる。
fn func_names(cpp: &str) -> Vec<String> {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut names: Vec<String> = cpp
        .match_indices("f_")
        .filter(|(i, _)| !cpp[..*i].ends_with(ident))
        .map(|(i, _)| cpp[i..].chars().take_while(|c| ident(*c)).collect())
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn one_cpp_function_per_used_def() {
    // 使わない def（使わない def からだけ呼ぶ def も）の C++ の関数は作らない。番号は使う def の順。
    let cpp = build(
        "def g(a):\n    return h(a)\n\n\ndef h(b):\n    return b\n\n\ndef k():\n    return 1\n\n\nprint(k())\n",
    );
    assert_eq!(func_names(&cpp), ["f_k_0"], "{cpp}");
    // 相互再帰の2つの def は、何か所から呼んでも、それぞれ1つずつの C++ の関数になる。
    let cpp = build(
        "def ping(a, n):\n    a.append(1)\n    if n > 0:\n        pong([], n - 1)\n\n\ndef pong(b, n):\n    b.append(2)\n    if n > 0:\n        ping([], n - 1)\n\n\nx = []\nping(x, 3)\npong(x, 2)\nprint(x)\n",
    );
    assert_eq!(func_names(&cpp), ["f_ping_0", "f_pong_1"], "{cpp}");
}

#[test]
fn dict_element_read_is_copied_before_dict_change() {
    // d[1] を参照で持つと、pop が要素を消した後に読む（Python は d[1] を先に読む）。
    let cpp = build("d = {1: 10}\nprint(d[1] + d.pop(1, 0))\n");
    assert_eq!(element_copies(&cpp, "pt::i64"), 1, "{cpp}");
    assert!(!cpp.contains("const pt::i64& t_"), "{cpp}");
    // 受け手の要素も同じ。
    let cpp = build("q = {1: [0]}\nq[1].append(q.pop(1)[0])\n");
    assert_eq!(element_copies(&cpp, "pt::List<pt::i64>"), 1, "{cpp}");
}

#[test]
fn key_in_keys_is_key_in_dict() {
    // k in d.keys() は k in d と同じく、辞書の contains で探す（キーを先頭から回さない）。
    let cpp = build("d = {1: 10}\nprint(1 in d.keys(), 2 not in d)\n");
    assert!(cpp.contains("g_d.contains(INT64_C(1))"), "{cpp}");
    assert!(cpp.contains("g_d.contains(INT64_C(2))"), "{cpp}");
}

#[test]
fn in_range_does_not_loop() {
    // R28：range(...) を直接書いた in は、数で決める（要素を回さない）。Python と同じく、
    // `x in range(1, 10 ** 18)` もすぐに終わる。
    let cpp = build("x = int(input())\nprint(x in range(1, 10 ** 18), x not in range(0, =x, 3))\n");
    assert!(!cpp.contains("while (") && !cpp.contains("for ("), "{cpp}");
    assert_eq!(cpp.matches(".contains(").count(), 2, "{cpp}");
    // ほかの繰り返しの値は、先頭から探す。
    let cpp = build("a = [1]\nprint(1 in reversed(a))\n");
    assert!(cpp.contains("while ("), "{cpp}");
}

#[test]
fn element_read_is_copied_before_function_value_call() {
    // 関数の値の呼び出しと、関数の値を渡す呼び出しは、def した関数の呼び出しと同じに数える（関数の値が
    // リストを変えうる）。読んだ要素をコピーして持つ。
    for call in ["f(1)", "sum(map(f, [1]))", "min([1], key=f)"] {
        let src = format!("s = [\"ab\", \"cd\"]\ni = 0\nf = x => x\nprint(s[i][{call}])\n");
        assert_eq!(element_copies(&build(&src), "pt::Str"), 1, "{src}");
    }
}

#[test]
fn function_value_params_are_const_refs() {
    // 関数の値の引数（def・無名関数・def を包むラムダ）は const 参照で受け取る（呼ぶたびに取り込んだ
    // ものをコピーしない）。引数には代入しない（型検査が確かめた）。
    let src = "def apply(f, x):\n    return f(x)\ndef twice(g, x):\n    return g(g(x))\nh = twice\nprint(apply(x => x + 1, 2), h(x => x * 2, 3), (k => k(1))(x => x))\n";
    let cpp = build(src);
    // 値で受け取る std::function の引数（`std::function<R(P)> v_x`・`… t_N`）がない。
    assert!(!cpp.contains(")> v_") && !cpp.contains(")> t_"), "{cpp}");
    assert!(
        cpp.contains("const std::function<pt::i64(pt::i64)>& v_"),
        "{cpp}"
    );
    assert!(
        cpp.contains("const std::function<pt::i64(pt::i64)>& t_"),
        "{cpp}"
    );
}

#[test]
fn comprehension_loops() {
    // range を直接書いた for 節は、内包表記でもジェネレータ式でも RangeIter を作らずに数えて回す。
    let cpp = build(
        "n = int(input())\na = [x * 2 for x in range(n)]\nb = sum(i * i for i in range(1, n) if i % 2)\nprint(a, b)\n",
    );
    assert!(!cpp.contains("range_iter"), "{cpp}");
    assert!(cpp.contains("pt::gen<pt::i64>"), "{cpp}");
    // 内包表記の変数はループの中で宣言する。内側のリストは要素ごとに作る。
    let cpp = build("n = 3\ng = [[0] * 2 for _ in range(n)]\nprint(g)\n");
    assert!(cpp.contains("[[maybe_unused]] pt::i64 v__ = "), "{cpp}");
    // `.repeat(` は、ループの本体（`for (` の後の `{` から、対応する `}` まで）の中にある。
    let start = cpp.find("for (").expect("ループがない");
    let open = start + cpp[start..].find('{').expect("ループの本体がない");
    let mut depth = 0;
    let mut close = None;
    for (i, c) in cpp[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let body = &cpp[open..close.expect("ループの本体が閉じていない")];
    assert!(body.contains(".repeat("), "{cpp}");
    assert_eq!(cpp.matches(".repeat(").count(), 1, "{cpp}");
}

#[test]
fn fstring_parts_in_order() {
    // 書式は pt::Spec の値に読み直す。ないものは 0 か -1。
    let cpp = build("x = 1.5\nprint(f\"{x:*^+#010,.3f}|{x:'<5}|{x}\")\n");
    assert!(
        cpp.contains("pt::format(g_x, pt::Spec{'*', '^', '+', true, true, 10, ',', 3, 'f'})"),
        "{cpp}"
    );
    assert!(
        cpp.contains("pt::Spec{'\\'', '<', 0, false, false, 5, 0, -1, 0}"),
        "{cpp}"
    );
    // 部品は1つずつ文にして、左から順に文字列にする。
    let body = cpp
        .split("({ pt::Str t_")
        .nth(1)
        .expect("f 文字列の文の式がない");
    assert!(body.contains("+= pt::Str(\"|\", 1); "), "{cpp}");
    assert!(body.contains("+= pt::to_str(g_x); std::move(t_"), "{cpp}");
    // 部品が1つなら、文の式にしない。
    let cpp = build("x = 1\ns = f\"{x:>3}\"\nt = f\"{x}\"\nu = f\"a\"\nprint(s, t, u)\n");
    assert!(!cpp.contains("({ pt::Str t_"), "{cpp}");
    assert!(cpp.contains("pt::to_str(g_x)"), "{cpp}");
}

#[test]
fn classes_become_structs_and_handles() {
    let p = "class P:\n  def __init__(self, x):\n    self.x = x\n    self.ys = []\n  def add(self, y):\n    self.ys.append(y)\n    return len(self.ys)\n";
    let q = "class Q:\n  def __init__(self):\n    self.v = 0\n";
    let cpp = build(&format!("{p}{q}p = P(1)\nprint(p.add(2.5))\n"));
    for want in [
        "struct c_P",
        "pt::Obj<c_P>",
        "k_P(",
        "->a_ys",
        // index・remove の見つからないときの文言が使う（runtime/list.hpp の find）。
        "pt::Str pt_repr(const pt::Obj<c_P>& x)",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
    // 使わないクラスは書かない。
    assert!(!cpp.contains("c_Q"), "{cpp}");
    // self.a[i] の要素は、オブジェクトの中のリストを参照で持つ（コピーしない）。
    let cpp = build(
        "class S:\n  def __init__(self):\n    self.a = [\"ab\"]\n  def at(self, i):\n    return self.a[i][i + 1]\nprint(S().at(0))\n",
    );
    assert_eq!(element_copies(&cpp, "pt::Str"), 0, "{cpp}");
}

#[test]
fn special_method_hooks() {
    let e = "class E:\n  def __init__(self, v):\n    self.v = v\n  def __eq__(self, o):\n    return self.v == o.v\n  def __lt__(self, o):\n    return self.v < o.v\n";
    let p = "class P:\n  def __init__(self):\n    self.v = 0\n";
    let cpp = build(&format!(
        "{e}{p}print(E(1) == E(1), P() == P(), {{P()}} == {{P()}})\n"
    ));
    for want in [
        "{ return f_E___eq___",
        "bool pt_lt(const pt::Obj<c_E>& a, const pt::Obj<c_E>& b) { return f_E___lt___",
        "bool pt_eq(const pt::Obj<c_P>& a, const pt::Obj<c_P>& b) { return a.same(b); }",
        "pt::u64 pt_hash(const pt::Obj<c_P>& x) { return pt::hash(static_cast<pt::i64>(x.id())); }",
        // == は __eq__ を直に呼ぶ（同じオブジェクトかの近道は入れない）。
        "pt_eq(t_",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
    // __eq__ だけのクラスは辞書のキーや集合の要素にできないので、pt_hash を書かない。__lt__ のないクラスは pt_lt を書かない。
    assert!(!cpp.contains("pt_hash(const pt::Obj<c_E>&"), "{cpp}");
    assert!(!cpp.contains("pt_lt(const pt::Obj<c_P>&"), "{cpp}");
    let h = "class H:\n  def __init__(self):\n    self.v = 3\n  def __hash__(self):\n    return self.v\n  def __add__(self, o):\n    return H()\n";
    let cpp = build(&format!("{h}a = H()\na += H()\nprint(len({{a}}))\n"));
    for want in [
        "{ return pt::hash(pt::i64{f_H___hash___",
        "g_a = ({ pt::Obj<c_H> t_",
        "f_H___add___",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
}

#[test]
fn dataclass_hooks() {
    let s = "@dataclass\nclass S:\n  total: int\n  e: E\n  size: int = 1\n";
    let e = "class E:\n  def __init__(self):\n    self.v = 0\n  def __eq__(self, o):\n    return True\n  def __repr__(self):\n    return \"e\"\n";
    let cpp = build(&format!(
        "{e}{s}print(S(1, E()) == S(e=E(), total=2, size=3), S(1, E()))\n"
    ));
    for want in [
        // フィールドを引数にして、そのまま入れる。既定値は呼び出しの位置で埋める。
        "pt::Obj<c_S> k_S(pt::i64 p_0, pt::Obj<c_E> p_1, pt::i64 p_2)",
        "self->a_size = std::move(p_2);",
        "k_S(INT64_C(1), k_E(), INT64_C(1))",
        // 同じオブジェクトか、フィールドを順に比べる。クラスのフィールドは、利用者のコードの == と同じく pt_eq。
        "{ return a.same(b) || (a->a_total == b->a_total && pt_eq(a->a_e, b->a_e) && a->a_size == b->a_size); }",
        "pt::Str pt_repr(const pt::Obj<c_S>& x) { pt::ReprGuard guard(x.id());",
        "pt::Str pt_str(const pt::Obj<c_S>& x) { return pt_repr(x); }",
        "pt::Str pt_str(const pt::Obj<c_E>& x) { return pt_repr(x); }",
        "pt::Str pt_repr(const pt::Obj<c_E>& x) { return f_E___repr___",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
    // __hash__ を書いていない dataclass は、辞書のキーや集合の要素にできないので、pt_hash を書かない。
    assert!(!cpp.contains("pt_hash(const pt::Obj<c_S>&"), "{cpp}");
    // フィールドのない dataclass。
    let cpp = build("@dataclass\nclass Z:\n  pass\nprint(Z() == Z(), Z())\n");
    for want in [
        "bool pt_eq(const pt::Obj<c_Z>& a, const pt::Obj<c_Z>& b) { (void)a; (void)b; return true; }",
        "pt::Str pt_repr(const pt::Obj<c_Z>& x) { (void)x; return pt::Str(\"Z()\", 3); }",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
}
