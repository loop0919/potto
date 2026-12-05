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

pub(super) fn cpp_type(t: &Type) -> String {
    match t {
        Type::Int => "pt::i64".to_string(),
        Type::Float => "double".to_string(),
        Type::Bool => "bool".to_string(),
        Type::Str => "pt::Str".to_string(),
        Type::None => "pt::None".to_string(),
        Type::Tuple(items) => {
            let items: Vec<String> = items.iter().map(cpp_type).collect();
            format!("std::tuple<{}>", items.join(", "))
        }
        Type::List(t) => format!("pt::List<{}>", cpp_type(t)),
        Type::Dict(k, v) => format!("pt::Dict<{}, {}>", cpp_type(k), cpp_type(v)),
        Type::Set(t) => format!("pt::Set<{}>", cpp_type(t)),
        Type::VarTuple(t) => format!("pt::VTuple<{}>", cpp_type(t)),
        Type::Func(ps, r) => {
            let ps: Vec<String> = ps.iter().map(cpp_type).collect();
            format!("std::function<{}({})>", cpp_type(r), ps.join(", "))
        }
        // 一時変数にだけ使う。
        Type::Iter(_) => "auto".to_string(),
        // Checked の型に型変数は残らない。
        Type::Var(_) => unreachable!("型が決まっていない式を生成しようとした"),
    }
}

/// 引数（def・無名関数・def を包むラムダ）の C++ の型。関数の値（`std::function`）は、呼ぶたびに取り込んだ
/// ものをコピーしないように const 参照で受け取る（引数には代入しない。型検査が確かめた）。
pub(super) fn param_type(t: &Type) -> String {
    match t {
        Type::Func(..) => format!("const {}&", cpp_type(t)),
        _ => cpp_type(t),
    }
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
    }

    #[test]
    fn types() {
        let t = Type::Tuple(vec![Type::Int, Type::Tuple(vec![Type::Str, Type::None])]);
        assert_eq!(
            cpp_type(&t),
            "std::tuple<pt::i64, std::tuple<pt::Str, pt::None>>"
        );
        assert_eq!(cpp_type(&Type::Tuple(vec![])), "std::tuple<>");
        assert_eq!(
            cpp_type(&Type::list(Type::list(Type::Int))),
            "pt::List<pt::List<pt::i64>>"
        );
        assert_eq!(
            cpp_type(&Type::dict(Type::Str, Type::Int)),
            "pt::Dict<pt::Str, pt::i64>"
        );
        assert_eq!(cpp_type(&Type::set(Type::Bool)), "pt::Set<bool>");
        assert_eq!(
            cpp_type(&Type::var_tuple(Type::Float)),
            "pt::VTuple<double>"
        );
        assert_eq!(
            cpp_type(&Type::func(vec![Type::Int, Type::Str], Type::Bool)),
            "std::function<bool(pt::i64, pt::Str)>"
        );
        assert_eq!(cpp_type(&Type::Float), "double");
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
