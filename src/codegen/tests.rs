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
