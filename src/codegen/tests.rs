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
fn plain_tuple_repr_is_unchanged() {
    // 利用者のクラスに届かないタプルの str・f 文字列・print は、計画3の前と同じ C++ のまま（コピーするか、repr の
    // 途中のタプルを覚えるかは、ランタイムの to_str が型で決める。runtime/print.hpp の ReachesUser）。
    let cpp = build("t = (1, \"a\", 2.5)\nu = [(t, 1)]\nprint(t, str(t), f\"{t}!\", u)\n");
    assert!(
        cpp.contains(
            "({ pt::Str t_1 = pt::to_str(g_t); pt::print(pt::Str(\" \", 1), pt::Str(\"\\012\", 1), g_t, t_1, ({ pt::Str t_2; t_2 += pt::to_str(g_t); t_2 += pt::Str(\"!\", 1); std::move(t_2); }), g_u); });"
        ),
        "{cpp}"
    );
    // 値の構造体のないプログラムには、pt_same を書かない。
    assert!(!cpp.contains("pt_same"), "{cpp}");
}

#[test]
fn print_copies_args_only_when_user_str_runs() {
    // 表示の途中で利用者のコードが動かなければ、引数は参照のまま渡す（コピーしない）。
    let cpp = build("a = [\"x\"]\ns = \"y\"\nprint(a, a[0], s)\n");
    assert!(
        cpp.contains(
            "pt::print(pt::Str(\" \", 1), pt::Str(\"\\012\", 1), g_a, g_a.get(INT64_C(0)), g_s)"
        ),
        "{cpp}"
    );
    // __str__ が動くなら、どの引数も表示の前に一時変数に持つ（最後の引数も、要素の読み出しも）。
    let p =
        "class P:\n  def __init__(self):\n    self.v = 1\n  def __str__(self):\n    return \"P\"\n";
    let cpp = build(&format!(
        "{p}a = [\"x\"]\ns = \"y\"\np = P()\nprint(p, a[0], s)\n"
    ));
    for want in [
        "= g_p; ",
        "pt::Str t_",
        "= g_a.get(INT64_C(0)); ",
        "= g_s; ",
    ] {
        assert!(cpp.contains(want), "{want}: {cpp}");
    }
    assert!(!cpp.contains("const pt::Str& t_"), "{cpp}");
    // * の展開は、リストをコピーしてから並べる。
    let cpp = build(&format!("{p}ps = [P()]\nprint(*ps)\n"));
    assert!(cpp.contains("= g_ps.copy();"), "{cpp}");
}

#[test]
fn print_star_collects_lazy_iterators() {
    let f = "def f(x):\n  print(x)\n  return x\n";
    // range 以外の繰り返しの値の * は、表示の前にリストに集める。
    let cpp = build(&format!("{f}a = [1]\nprint(*map(f, a))\n"));
    assert!(
        cpp.contains("({ pt::List<pt::i64> t_2{}; { auto t_3 = pt::map_iter(")
            && cpp.contains("while (t_3.next(t_4)) { t_2.append(t_4); } } bool t_5 = true;"),
        "{cpp}"
    );
    let cpp = build("a = [1]\nprint(*map(x => print(x), a))\n");
    assert!(cpp.contains("({ pt::List<pt::None> t_1{};"), "{cpp}");
    // 利用者のコードを呼ばない map・zip・enumerate・reversed・keys も集める。
    for (src, want) in [
        ("print(*map(str, a))", "({ pt::List<pt::Str> t_2{};"),
        ("print(*map(x => x + 1, a))", "({ pt::List<pt::i64> t_1{};"),
        ("print(*map(int, [\"1\"]))", "({ pt::List<pt::i64> t_"),
        (
            "print(*zip(a, a))",
            "({ pt::List<std::tuple<pt::i64, pt::i64>> t_1{};",
        ),
        (
            "print(*enumerate(a))",
            "({ pt::List<std::tuple<pt::i64, pt::i64>> t_1{};",
        ),
        ("print(*reversed(a))", "({ pt::List<pt::i64> t_1{};"),
        ("print(*{1: 2}.keys())", "({ pt::List<pt::i64> t_"),
    ] {
        let cpp = build(&format!("a = [1]\n{src}\n"));
        assert!(
            cpp.contains(want) && cpp.contains(".append("),
            "{src}: {cpp}"
        );
    }
    // ジェネレータ式は pt::to_list で集める。
    let cpp = build("a = [1]\nprint(*(x + 1 for x in a))\n");
    assert!(
        cpp.contains(
            "({ pt::List<pt::i64> t_5 = pt::to_list(({ auto t_2 = pt::iter(g_a); pt::gen<pt::i64>("
        ) && cpp.contains("bool t_6 = true; { auto t_7 = pt::iter(t_5);"),
        "{cpp}"
    );
    // リストと range の * は、今までどおり表示しながら回す。
    for src in [
        "print(*a)",
        "print(*range(3))",
        "print(*reversed(range(3)))",
    ] {
        let cpp = build(&format!("a = [1]\n{src}\n"));
        assert!(!cpp.contains(".append("), "{src}: {cpp}");
        assert!(!cpp.contains("pt::to_list("), "{src}: {cpp}");
        assert!(!cpp.contains(".copy()"), "{src}: {cpp}");
    }
}

#[test]
fn classes_become_structs_and_handles() {
    let p = "class P:\n  def __init__(self, x):\n    self.x = x\n    self.ys = []\n  def add(self, y):\n    self.ys.append(y)\n    return len(self.ys)\n";
    let q = "class Q:\n  def __init__(self):\n    self.v = 0\n";
    // フィールドに代入するので、ハンドルのまま（判断13）。
    let cpp = build(&format!("{p}{q}p = P(1)\np.x = 2\nprint(p.add(2.5))\n"));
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
        // E は利用者のコードの == だけで比べるので、値の構造体になる。
        "bool pt_lt(const c_E& a, const c_E& b) { return f_E___lt___",
        "bool pt_eq(const pt::Obj<c_P>& a, const pt::Obj<c_P>& b) { return a.same(b); }",
        "pt::u64 pt_hash(const pt::Obj<c_P>& x) { return pt::hash(static_cast<pt::i64>(x.id())); }",
        // == は __eq__ を直に呼ぶ（同じオブジェクトかの近道は入れない）。
        "pt_eq(t_",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
    // __eq__ だけのクラスは辞書のキーや集合の要素にできないので、pt_hash を書かない。__lt__ のないクラスは pt_lt を書かない。
    assert!(!cpp.contains("pt_hash(const c_E&"), "{cpp}");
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
        // フィールドを引数にして、そのまま入れる。既定値は呼び出しの位置で埋める。S は __eq__ を書いたクラスの
        // フィールドを持つのでハンドルのまま、E は値の構造体（判断13）。
        "pt::Obj<c_S> k_S(pt::i64 p_0, c_E p_1, pt::i64 p_2)",
        "self->a_size = std::move(p_2);",
        "k_S(INT64_C(1), k_E(), INT64_C(1))",
        // 同じオブジェクトか、フィールドを順に比べる。クラスのフィールドは、利用者のコードの == と同じく pt_eq。
        "{ return a.same(b) || (a->a_total == b->a_total && pt_eq(a->a_e, b->a_e) && a->a_size == b->a_size); }",
        // フィールドの repr が利用者の __repr__ を呼ぶので、x（リストの要素などの参照でありうる）のコピーを持つ。
        "pt::Str pt_repr(const pt::Obj<c_S>& x) { const pt::Obj<c_S> o = x; pt::ReprGuard guard(o.id());",
        "s += pt::repr(o->a_e);",
        "pt::Str pt_str(const pt::Obj<c_S>& x) { return pt_repr(x); }",
        "pt::Str pt_str(const c_E& x) { return pt_repr(x); }",
        "pt::Str pt_repr(const c_E& x) { return f_E___repr___",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
    // __hash__ を書いていない dataclass は、辞書のキーや集合の要素にできないので、pt_hash を書かない。
    assert!(!cpp.contains("pt_hash(const pt::Obj<c_S>&"), "{cpp}");
    // フィールドの repr が利用者のコードに届かないハンドルの dataclass は、コピーを持たない（今までと同じ）。
    let cpp = build(
        "@dataclass\nclass C:\n  n: int\n  xs: list[int]\nc = C(1, [2])\nc.n = 3\nprint(c)\n",
    );
    assert!(!is_value(&cpp, "C"), "{cpp}");
    assert!(
        cpp.contains("pt::Str pt_repr(const pt::Obj<c_C>& x) { pt::ReprGuard guard(x.id()); if (guard.busy()) return pt::Str(\"...\", 3); pt::Str s = pt::Str(\"C(\", 2); s += pt::Str(\"n=\", 2); s += pt::repr(x->a_n);"),
        "{cpp}"
    );
    assert!(!cpp.contains(" o = x;"), "{cpp}");
    // フィールドのない dataclass（値の構造体）。
    let cpp = build("@dataclass\nclass Z:\n  pass\nprint(Z() == Z(), Z())\n");
    for want in [
        "bool pt_eq(const c_Z& a, const c_Z& b) { (void)a; (void)b; return true; }",
        "pt::Str pt_repr(const c_Z& x) { (void)x; return pt::Str(\"Z()\", 3); }",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
}

/// クラス name の C++ の型が、値の構造体（`struct c_名前 : pt::ValueObj`）か。値の構造体でなければ、ハンドル
/// （`pt::Obj<c_名前>`）であることも確かめる。
fn is_value(cpp: &str, name: &str) -> bool {
    let value = cpp.contains(&format!("struct c_{name} : pt::ValueObj"));
    let handle = cpp.contains(&format!("pt::Obj<c_{name}>"));
    assert!(
        value != handle,
        "{name} が値の構造体とハンドルのどちらでもない（両方）：\n{cpp}"
    );
    value
}

#[test]
fn value_classes() {
    // 書き換えない dataclass のモノイドは、値の構造体にする。
    let s = "@dataclass\nclass S:\n  total: int\n  size: int\n";
    let op = "def op(a, b):\n  return S(a.total + b.total, a.size + b.size)\n";
    let cpp = build(&format!(
        "{s}{op}a = op(S(1, 1), S(2, 1))\nprint(a.total, a, a == S(3, 2), [a].count(a))\n"
    ));
    assert!(is_value(&cpp, "S"), "{cpp}");
    for want in [
        "  const c_S* operator->() const { return this; }\n  c_S* operator->() { return this; }\n",
        "c_S k_S(pt::i64 p_0, pt::i64 p_1) {\n  c_S self{};\n",
        // dataclass の == はフィールドだけを比べる（同じオブジェクトがない）。
        "bool pt_eq(const c_S& a, const c_S& b) { return (a->a_total == b->a_total && a->a_size == b->a_size); }",
        // 自分を含められないので、repr の途中かどうかを覚えない。
        "pt::Str pt_repr(const c_S& x) { pt::Str s = ",
        // 中身が同一か（長さの決まったタプルの repr が、repr の途中のタプルを見分けるのに使う）。
        "bool pt_same(const c_S& a, const c_S& b) { return pt::detail::same_item(a.a_total, b.a_total) && pt::detail::same_item(a.a_size, b.a_size); }",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
    // 同じオブジェクトかどうか（`same`・`id`）は使わない。
    assert!(!cpp.contains(".same("), "{cpp}");
    assert!(!cpp.contains(".id()"), "{cpp}");

    // __init__ の self は参照で受け取り、ほかのメソッドは値で受け取る。
    let r = "class R:\n  def __init__(self, lo, hi):\n    self.lo = lo\n    self.hi = hi\n    self.w = self.hi - self.lo\n  def has(self, x):\n    return self.lo <= x < self.hi\n  def __str__(self):\n    return str(self.w)\n";
    let cpp = build(&format!("{r}print(R(1, 5), R(1, 5).has(3))\n"));
    assert!(is_value(&cpp, "R"), "{cpp}");
    for want in [
        "pt::None f_R___init___0(c_R&, pt::i64, pt::i64);",
        "bool f_R_has_1(c_R, pt::i64);",
        "  c_R self{};\n  f_R___init___0(self, p_0, p_1);\n  return self;\n",
        // __repr__ のないクラスの repr は、実行時エラーの文言にだけ出る。値の構造体には id がない。
        "pt::Str pt_repr(const c_R& x) { (void)x; return pt::Str(\"<__main__.R object>\", 19); }",
    ] {
        assert!(cpp.contains(want), "{want} がない：\n{cpp}");
    }
    // __eq__ のない、dataclass でないクラスの同じオブジェクトかどうかの == とハッシュは、値の構造体には書かない。
    assert!(!cpp.contains("pt_eq(const c_R&"), "{cpp}");
    assert!(!cpp.contains("pt_hash(const c_R&"), "{cpp}");

    // フィールドを書き換えるメソッドを持つ UnionFind は、ハンドルのまま。
    let uf = "class UnionFind:\n  def __init__(self, n):\n    self.parent = list(range(n))\n    self.count = n\n  def union(self, a, b):\n    self.parent[a] = b\n    self.count -= 1\n";
    let cpp = build(&format!(
        "{uf}u = UnionFind(3)\nu.union(0, 1)\nprint(u.count)\n"
    ));
    assert!(!is_value(&cpp, "UnionFind"), "{cpp}");
    // リストの中身だけを変える UnionFind は、値の構造体にする（リストはハンドルなので共有する）。
    let uf2 = "class UF:\n  def __init__(self, n):\n    self.parent = list(range(n))\n  def union(self, a, b):\n    self.parent[a] = b\n";
    let cpp = build(&format!("{uf2}u = UF(3)\nu.union(0, 1)\nprint(u.parent)\n"));
    assert!(is_value(&cpp, "UF"), "{cpp}");

    // 次のそれぞれでは、値の構造体にしない（判断13）。
    let p = "class P:\n  def __init__(self, x):\n    self.x = x\n";
    let e = "class E:\n  def __init__(self, x):\n    self.x = x\n  def __eq__(self, o):\n    return self.x == o.x\n";
    let eh = "class H:\n  def __init__(self, x):\n    self.x = x\n  def __eq__(self, o):\n    return self.x == o.x\n  def __hash__(self):\n    return self.x\n";
    let k = "@dataclass\nclass K:\n  a: int\n  def __hash__(self):\n    return self.a\n";
    let hr = "class H:\n  def __repr__(self):\n    return \"H\" + str(gs)\n";
    let gs = "gs: list[V] = []\n";
    let l = "class L:\n  def __init__(self, v):\n    self.v = v\n  def __lt__(self, o):\n    return self.v < o.v\n";
    let handles = [
        // __init__ の外でフィールドに代入する。
        ("P", format!("{p}p = P(1)\np.x = 2\nprint(p.x)\n")),
        ("P", format!("{p}p = P(1)\np.x += 2\nprint(p.x)\n")),
        ("P", format!("{p}def f(q):\n  q.x = 0\n  return q\nprint(f(P(1)).x)\n")),
        ("P", format!("{p}ps = [P(1)]\nfor ps[0].x in range(3):\n  pass\nprint(ps[0].x)\n")),
        ("P", format!("{p}p = P(1)\np.x, y = 2, 3\nprint(p.x, y)\n")),
        // __init__ の中でも、ほかのオブジェクトのフィールドに代入する（C は値の構造体でよい）。
        ("O", "class C:\n  def __init__(self, x, o):\n    self.x = x\n    o.x = 0\n  def __str__(self):\n    return str(self.x)\nclass O:\n  def __init__(self):\n    self.x = 1\no = O()\nprint(C(1, o), o.x)\n".to_string()),
        // is で比べる。
        ("P", format!("{p}a = P(1)\nprint(a is a, a is not P(1))\n")),
        // __eq__ のない、dataclass でないクラスの ==・in・count・index・remove。
        ("P", format!("{p}print(P(1) == P(1))\n")),
        ("P", format!("{p}a = P(1)\nprint(a in [a], [a].count(a), [a].index(a))\n")),
        ("P", format!("{p}a = P(1)\nb = [a]\nb.remove(a)\nprint(len(b))\n")),
        ("P", format!("{p}a = P(1)\nprint((a, 1) == (a, 1), [a] == [a])\n")),
        // __eq__ のないクラスを集合に入れる、辞書のキーにする。
        ("P", format!("{p}print(len({{P(1)}}))\n")),
        ("P", format!("{p}print(len({{P(1): 1}}))\n")),
        // __init__ で self を関数に渡す・メソッドを呼ぶ・リストに入れる。
        ("Q", "seen = []\ndef reg(q):\n  seen.append(q.v)\nclass Q:\n  def __init__(self):\n    self.v = 1\n    reg(self)\nQ()\nprint(len(seen))\n".to_string()),
        ("Q", "class Q:\n  def __init__(self):\n    self.v = 1\n    self.w = 0\n    self.w = self.get()\n  def get(self):\n    return self.v\nprint(Q().w)\n".to_string()),
        ("Q", "qs = []\nclass Q:\n  def __init__(self):\n    self.v = 1\n    qs.append(self)\nQ()\nprint(len(qs))\n".to_string()),
        // フィールドの型に自分が出てくる（ほかのクラスを通しても）。
        ("Node", "class Node:\n  def __init__(self):\n    self.children: list[Node] = []\nprint(len(Node().children))\n".to_string()),
        ("A", "class A:\n  def __init__(self):\n    self.b = B()\nclass B:\n  def __init__(self):\n    self.as_: list[A] = []\nprint(len(A().b.as_))\n".to_string()),
        // __eq__ を書いたクラスでも、コンテナの中で比べる（Python は同じオブジェクトなら __eq__ を呼ばない）。
        ("E", format!("{e}a = E(1)\nprint(a in [a], [a].count(a))\n")),
        ("H", format!("{eh}d = {{H(1): 1}}\nprint(d[H(1)])\n")),
        // タプルの並べ替えと min（最初に == でない要素を探す）。key の値も同じ。
        ("L", format!("{l}ts = [(L(2), 1), (L(1), 2)]\nts.sort()\nprint(ts[0][1], min(ts)[1])\n")),
        ("L", format!("{l}def key(x):\n  return (x, 0)\nprint(sorted([L(2), L(1)], key=key)[0].v)\n")),
        // __repr__ のない dataclass のフィールドの型に、__repr__ を書いたクラスがある（コンテナの中も、dataclass の
        // フィールドを通しても）。利用者の __repr__ から同じオブジェクトの repr に戻ると、Python は ... にする。
        ("V", format!("{hr}@dataclass\nclass V:\n  tag: int\n  h: H\n{gs}v = V(1, H())\ngs.append(v)\nprint(v)\n")),
        ("V", format!("{hr}@dataclass\nclass V:\n  tag: int\n  hs: list[H]\n{gs}v = V(1, [H()])\ngs.append(v)\nprint(v)\n")),
        ("V", format!("{hr}@dataclass\nclass W:\n  h: H\n@dataclass\nclass V:\n  tag: int\n  w: W\n{gs}v = V(1, W(H()))\ngs.append(v)\nprint(v)\n")),
        // dataclass のフィールドのクラスが __eq__ を書いている（dataclass の == は、同じオブジェクトなら等しい）。
        ("D", format!("{e}@dataclass\nclass D:\n  e: E\nd = D(E(1))\nprint(d == d)\n")),
        // コピーに長さに比例する時間がかかるフィールドがある（str。タプルの中も）。
        ("T", "class T:\n  def __init__(self, s):\n    self.s = s\n    self.n = len(s)\n  def at(self, i):\n    return self.s[i]\nt = T(\"ab\")\nprint(t.at(1), t.n)\n".to_string()),
        ("T", "@dataclass\nclass T:\n  p: tuple[int, tuple[str, int]]\nprint(T((1, (\"a\", 2))).p)\n".to_string()),
    ];
    for (name, src) in &handles {
        let cpp = build(src);
        assert!(
            !is_value(&cpp, name),
            "{name} がハンドルでない：\n{src}\n{cpp}"
        );
    }
    // クラスそのものの並べ替え・min・max と < は、__lt__ だけを使うので、値の構造体でもよい。
    let cpp = build(&format!(
        "{l}xs = sorted([L(2), L(1)])\nprint(xs[0].v, max(L(1), L(3)).v, min(xs).v, L(1) < L(2))\n"
    ));
    assert!(is_value(&cpp, "L"), "{cpp}");
    // repr が利用者の __repr__ を呼ばない dataclass（フィールドのクラスは __str__ だけ）と、__repr__ を書いた
    // dataclass（Python も repr の途中のオブジェクトを覚えない）は、値の構造体でよい。
    let n = "class N:\n  def __str__(self):\n    return \"n\"\n";
    let cpp = build(&format!(
        "{n}@dataclass\nclass V:\n  tag: int\n  n: N\nprint(V(1, N()).tag, V(2, N()).n)\n"
    ));
    assert!(is_value(&cpp, "V"), "{cpp}");
    let cpp = build(&format!(
        "{hr}@dataclass\nclass V:\n  h: H\n  def __repr__(self):\n    return \"V\"\n{gs}gs.append(V(H()))\nprint(gs, gs[0].h)\n"
    ));
    assert!(is_value(&cpp, "V"), "{cpp}");
    // __eq__ を書いたクラスの、利用者のコードの == は、値の構造体でもよい。
    let cpp = build(&format!("{e}print(E(1) == E(1), E(1) != E(2))\n"));
    assert!(is_value(&cpp, "E"), "{cpp}");
    // __hash__ を書いた dataclass は、辞書のキーと集合の要素にしても値の構造体にする。
    let cpp = build(&format!(
        "{k}d = {{K(1): 1}}\nd[K(1)] += 1\nprint(d, K(1) in {{K(1)}})\n"
    ));
    assert!(is_value(&cpp, "K"), "{cpp}");
    // 値の構造体のフィールドの値の構造体は、先に定義する。ハンドルのフィールドもよい。
    let cpp = build(&format!(
        "@dataclass\nclass Pair:\n  a: S\n  b: S\n  c: P\n{s}{p}print(Pair(S(1, 1), S(2, 2), P(3)).b)\n"
    ));
    assert!(is_value(&cpp, "Pair") && is_value(&cpp, "S"), "{cpp}");
    // dataclass の == は P を同じオブジェクトかどうかで比べるので、P はハンドルのまま。
    assert!(!is_value(&cpp, "P"), "{cpp}");
    let (sd, pd) = (
        cpp.find("struct c_S : pt::ValueObj").unwrap(),
        cpp.find("struct c_Pair : pt::ValueObj").unwrap(),
    );
    assert!(sd < pd, "{cpp}");
    // コピーが安いフィールド（数と bool、コンテナとオブジェクトのハンドル、それらのタプル）だけなら値の構造体。
    // str のフィールドのあるクラスがハンドルなら、そのクラスのフィールドも安い。
    let cpp = build(
        "class W:\n  def __init__(self, s):\n    self.s = s\nclass U:\n  def __init__(self, n):\n    self.a = [\"x\"] * n\n    self.t = (n, 1.5, (True, [n]))\n    self.d = {n: \"y\"}\n    self.w = W(\"z\")\nu = U(2)\nprint(u.a, u.t, u.d, u.w.s)\n",
    );
    assert!(is_value(&cpp, "U") && !is_value(&cpp, "W"), "{cpp}");
}
