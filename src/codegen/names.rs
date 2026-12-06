//! C++ の名前・型・リテラルの書き方。
//!
//! - モジュールの変数は `g_<名前>`、関数の中の変数と引数は `v_<名前>`、関数は
//!   `f_<名前>_<番号>`、入れ子の def は `n_<名前>_<def 文の id>`。英数字と `_` 以外の文字は
//!   `_u<16進>_` に置き換える。
//! - 生成するコードの一時変数は `t_<番号>` で、利用者の名前（どれも `g_`・`v_`・`f_`・`n_` で始まる）と
//!   重ならない。

use crate::sema::resolve::{VarInfo, VarKind};
use crate::sema::types::Type;
use crate::syntax::ast::NodeId;

/// 名前の中の、英数字と `_` 以外の文字を `_u<16進>_` に置き換える。
pub(super) fn mangle(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push_str(&format!("_u{:x}_", c as u32));
        }
    }
    out
}

/// 利用者の変数と引数の宣言の頭に付ける属性。値として読まない変数を警告にしない。
pub(super) const UNUSED: &str = "[[maybe_unused]] ";

pub(super) fn var_name(info: &VarInfo) -> String {
    let prefix = match info.kind {
        VarKind::Global => "g_",
        VarKind::Local | VarKind::Param => "v_",
    };
    format!("{prefix}{}", mangle(&info.name))
}

/// 関数名。番号は `Checked::functions` の番号。
pub(super) fn func_name(name: &str, index: usize) -> String {
    format!("f_{}_{index}", mangle(name))
}

/// 入れ子の def のラムダの変数名。id は def 文の id。
pub(super) fn nested_name(name: &str, id: NodeId) -> String {
    format!("n_{}_{}", mangle(name), id.0)
}

/// C++ の型。`classes` は、クラスの番号ごとの C++ の型の綴り（`class_type`）。
pub(super) fn cpp_type(t: &Type, classes: &[String]) -> String {
    let cpp = |t: &Type| cpp_type(t, classes);
    match t {
        Type::Int => "pt::i64".to_string(),
        Type::Float => "double".to_string(),
        Type::Bool => "bool".to_string(),
        Type::Str => "pt::Str".to_string(),
        Type::None => "pt::None".to_string(),
        Type::Tuple(items) => {
            let items: Vec<String> = items.iter().map(cpp).collect();
            format!("std::tuple<{}>", items.join(", "))
        }
        Type::List(t) => format!("pt::List<{}>", cpp(t)),
        Type::Dict(k, v) => format!("pt::Dict<{}, {}>", cpp(k), cpp(v)),
        Type::Set(t) => format!("pt::Set<{}>", cpp(t)),
        Type::VarTuple(t) => format!("pt::VTuple<{}>", cpp(t)),
        Type::Func(ps, r) => {
            let ps: Vec<String> = ps.iter().map(cpp).collect();
            format!("std::function<{}({})>", cpp(r), ps.join(", "))
        }
        Type::Class(c) => classes[*c].clone(),
        // 一時変数にだけ使う。
        Type::Iter(_) => "auto".to_string(),
        // Checked の型に型変数は残らない。
        Type::Var(_) => unreachable!("型が決まっていない式を生成しようとした"),
    }
}

/// 引数（def・メソッド・無名関数・def を包むラムダ）の C++ の型。関数の値（`std::function`）は、呼ぶたびに
/// 取り込んだものをコピーしないように const 参照で受け取る（引数には代入しない。型検査が確かめた）。
/// クラスのオブジェクトは値で受け取る（`pt::Obj` のコピー。呼び出しの途中で、変数やリストから外れても
/// 受け手と引数のオブジェクトを消さないため。値の構造体もコピーする。`__init__` の self だけは参照で受け取る
/// （class.rs の `param_of`）。
pub(super) fn param_type(t: &Type, classes: &[String]) -> String {
    match t {
        Type::Func(..) => format!("const {}&", cpp_type(t, classes)),
        _ => cpp_type(t, classes),
    }
}

/// クラスの構造体の名前。
pub(super) fn class_struct(name: &str) -> String {
    format!("c_{}", mangle(name))
}

/// クラスの C++ の型。値の構造体（判断13）は構造体そのもの `c_P`、ほかは参照カウントで共有するハンドル
/// `pt::Obj<c_P>`。
pub(super) fn class_type(name: &str, value: bool) -> String {
    if value {
        class_struct(name)
    } else {
        format!("pt::Obj<{}>", class_struct(name))
    }
}

/// フィールドの名前。
pub(super) fn field_name(name: &str) -> String {
    format!("a_{}", mangle(name))
}

/// クラスを作る関数の名前。
pub(super) fn ctor_name(name: &str) -> String {
    format!("k_{}", mangle(name))
}

/// メソッドの関数名。番号は `Checked::functions` の番号。
pub(super) fn method_name(class: &str, method: &str, index: usize) -> String {
    func_name(&format!("{class}_{method}"), index)
}

pub(super) fn int_lit(v: i64) -> String {
    format!("INT64_C({v})")
}

/// Rust の `{:e}`（元の値に戻る最短の桁）で書く。無限大は numeric_limits で書く。
pub(super) fn float_lit(v: f64) -> String {
    if v.is_infinite() {
        let sign = if v < 0.0 { "-" } else { "" };
        return format!("{sign}std::numeric_limits<double>::infinity()");
    }
    format!("{v:e}")
}

/// C++ の文字列リテラル。印字できる ASCII 以外のバイトは3桁の8進のエスケープにする。
/// `?` は `\?` にする（`??=` などが3文字表記に読まれ、-Wtrigraphs の警告になるのを避ける）。
pub(super) fn c_string(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 2);
    out.push('"');
    for &b in bytes {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'?' => out.push_str("\\?"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push('"');
    out
}

/// C++ の char のリテラル。印字できる ASCII 以外は3桁の8進のエスケープにする（c_string と同じ）。
pub(super) fn char_lit(c: char) -> String {
    assert!(c.is_ascii(), "char にできるのは ASCII だけ: {c:?}");
    match c {
        '\'' => "'\\''".to_string(),
        '\\' => "'\\\\'".to_string(),
        '?' => "'\\?'".to_string(),
        ' '..='~' => format!("'{c}'"),
        _ => format!("'\\{:03o}'", c as u32),
    }
}

/// str のリテラル。長さを渡すので、途中の NUL も含められる。
pub(super) fn str_lit(s: &str) -> String {
    format!("pt::Str({}, {})", c_string(s.as_bytes()), s.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(mangle("abc_1"), "abc_1");
        assert_eq!(mangle("名前"), "_u540d__u524d_");
        assert_eq!(func_name("fib", 3), "f_fib_3");
        assert_eq!(func_name("あ", 0), "f__u3042__0");
        assert_eq!(nested_name("dfs", NodeId(12)), "n_dfs_12");
        assert_eq!(class_struct("UnionFind"), "c_UnionFind");
        assert_eq!(class_type("UnionFind", false), "pt::Obj<c_UnionFind>");
        assert_eq!(class_type("S", true), "c_S");
        assert_eq!(field_name("parent"), "a_parent");
        assert_eq!(ctor_name("P"), "k_P");
        assert_eq!(method_name("P", "__init__", 1), "f_P___init___1");
        assert_eq!(method_name("木", "find", 2), "f__u6728__find_2");
    }

    #[test]
    fn types() {
        let classes = ["pt::Obj<c_P>".to_string()];
        let cpp = |t: &Type| cpp_type(t, &classes);
        let t = Type::Tuple(vec![Type::Int, Type::Tuple(vec![Type::Str, Type::None])]);
        assert_eq!(
            cpp(&t),
            "std::tuple<pt::i64, std::tuple<pt::Str, pt::None>>"
        );
        assert_eq!(cpp(&Type::Tuple(vec![])), "std::tuple<>");
        assert_eq!(
            cpp(&Type::list(Type::list(Type::Int))),
            "pt::List<pt::List<pt::i64>>"
        );
        assert_eq!(
            cpp(&Type::dict(Type::Str, Type::Int)),
            "pt::Dict<pt::Str, pt::i64>"
        );
        assert_eq!(cpp(&Type::set(Type::Bool)), "pt::Set<bool>");
        assert_eq!(cpp(&Type::var_tuple(Type::Float)), "pt::VTuple<double>");
        assert_eq!(
            cpp(&Type::func(vec![Type::Int, Type::Str], Type::Bool)),
            "std::function<bool(pt::i64, pt::Str)>"
        );
        assert_eq!(cpp(&Type::Float), "double");
        assert_eq!(cpp(&Type::list(Type::Class(0))), "pt::List<pt::Obj<c_P>>");
        assert_eq!(param_type(&Type::Class(0), &classes), "pt::Obj<c_P>");
    }

    #[test]
    fn literals() {
        assert_eq!(char_lit('*'), "'*'");
        assert_eq!(char_lit('\''), "'\\''");
        assert_eq!(char_lit('\\'), "'\\\\'");
        assert_eq!(char_lit('\n'), "'\\012'");
        assert_eq!(int_lit(9223372036854775807), "INT64_C(9223372036854775807)");
        assert_eq!(float_lit(0.1), "1e-1");
        assert_eq!(float_lit(3.0), "3e0");
        assert_eq!(float_lit(1e16), "1e16");
        assert_eq!(float_lit(1.5e-7), "1.5e-7");
        assert_eq!(
            float_lit(f64::INFINITY),
            "std::numeric_limits<double>::infinity()"
        );
        assert_eq!(c_string(b"a\"b\\c\n\x00?"), "\"a\\\"b\\\\c\\012\\000\\?\"");
        assert_eq!(c_string(b"??="), "\"\\?\\?=\"");
        assert_eq!(str_lit("あ"), "pt::Str(\"\\343\\201\\202\", 3)");
        assert_eq!(str_lit(""), "pt::Str(\"\", 0)");
    }
}
