//! 組み込みの名前と、import できるモジュールの名前。

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Builtin {
    Print,
    Input,
    Int,
    Float,
    Str,
    Bool,
    Abs,
    Min,
    Max,
    Pow,
    Divmod,
    Len,
    Ord,
    Chr,
    Exit,
    Range,
}

/// `exit` と `quit` はどちらも `Exit`。
pub fn builtin_by_name(name: &str) -> Option<Builtin> {
    Some(match name {
        "print" => Builtin::Print,
        "input" => Builtin::Input,
        "int" => Builtin::Int,
        "float" => Builtin::Float,
        "str" => Builtin::Str,
        "bool" => Builtin::Bool,
        "abs" => Builtin::Abs,
        "min" => Builtin::Min,
        "max" => Builtin::Max,
        "pow" => Builtin::Pow,
        "divmod" => Builtin::Divmod,
        "len" => Builtin::Len,
        "ord" => Builtin::Ord,
        "chr" => Builtin::Chr,
        "exit" | "quit" => Builtin::Exit,
        "range" => Builtin::Range,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LibModule {
    Sys,
}

pub const KNOWN_MODULES: &[&str] = &[
    "sys",
    "math",
    "collections",
    "heapq",
    "itertools",
    "bisect",
    "random",
    "functools",
    "string",
    "typing",
    "more_itertools",
    "atcoder",
    "sortedcontainers",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(builtin_by_name("print"), Some(Builtin::Print));
        assert_eq!(builtin_by_name("exit"), Some(Builtin::Exit));
        assert_eq!(builtin_by_name("quit"), Some(Builtin::Exit));
        assert_eq!(builtin_by_name("range"), Some(Builtin::Range));
        assert_eq!(builtin_by_name("sum"), None);
        assert_eq!(builtin_by_name("sys"), None);
    }
}
