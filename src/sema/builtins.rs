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
    Bin,
    Exit,
    Range,
    Set,
    Dict,
    List,
    Tuple,
    Sorted,
    Sum,
    Any,
    All,
    Enumerate,
    Zip,
    Reversed,
    Map,
    Filter,
}

impl Builtin {
    /// 位置引数の数の範囲（最小、最大）。最大が None なら上限なし。
    pub fn arity(self) -> (usize, Option<usize>) {
        match self {
            Builtin::Print => (0, None),
            Builtin::Input => (0, Some(0)),
            Builtin::Exit => (0, Some(1)),
            Builtin::Int => (1, Some(2)),
            Builtin::Float
            | Builtin::Str
            | Builtin::Bool
            | Builtin::Abs
            | Builtin::Len
            | Builtin::Ord
            | Builtin::Chr
            | Builtin::Bin => (1, Some(1)),
            // 繰り返し1つか、2つ以上の値。
            Builtin::Min | Builtin::Max => (1, None),
            Builtin::Pow => (2, Some(3)),
            Builtin::Divmod => (2, Some(2)),
            Builtin::Range => (1, Some(3)),
            // 引数のない set()・dict()・list()・tuple() は空のコンテナ。
            Builtin::Set | Builtin::Dict | Builtin::List | Builtin::Tuple => (0, Some(1)),
            Builtin::Sorted | Builtin::Sum | Builtin::Any | Builtin::All | Builtin::Reversed => {
                (1, Some(1))
            }
            // 始まりの番号は、位置でも start= でもよい。
            Builtin::Enumerate => (1, Some(2)),
            Builtin::Zip => (1, None),
            // 関数と、繰り返し1つ以上（map）か1つ（filter）。
            Builtin::Map => (2, None),
            Builtin::Filter => (2, Some(2)),
        }
    }

    /// 診断に使う名前。`Exit` は `exit`（`quit` と書いた呼び出しは、書いた名前を使う）。
    pub fn name(self) -> &'static str {
        match self {
            Builtin::Print => "print",
            Builtin::Input => "input",
            Builtin::Int => "int",
            Builtin::Float => "float",
            Builtin::Str => "str",
            Builtin::Bool => "bool",
            Builtin::Abs => "abs",
            Builtin::Min => "min",
            Builtin::Max => "max",
            Builtin::Pow => "pow",
            Builtin::Divmod => "divmod",
            Builtin::Len => "len",
            Builtin::Ord => "ord",
            Builtin::Chr => "chr",
            Builtin::Bin => "bin",
            Builtin::Exit => "exit",
            Builtin::Range => "range",
            Builtin::Set => "set",
            Builtin::Dict => "dict",
            Builtin::List => "list",
            Builtin::Tuple => "tuple",
            Builtin::Sorted => "sorted",
            Builtin::Sum => "sum",
            Builtin::Any => "any",
            Builtin::All => "all",
            Builtin::Enumerate => "enumerate",
            Builtin::Zip => "zip",
            Builtin::Reversed => "reversed",
            Builtin::Map => "map",
            Builtin::Filter => "filter",
        }
    }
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
        "bin" => Builtin::Bin,
        "exit" | "quit" => Builtin::Exit,
        "range" => Builtin::Range,
        "set" => Builtin::Set,
        "dict" => Builtin::Dict,
        "list" => Builtin::List,
        "tuple" => Builtin::Tuple,
        "sorted" => Builtin::Sorted,
        "sum" => Builtin::Sum,
        "any" => Builtin::Any,
        "all" => Builtin::All,
        "enumerate" => Builtin::Enumerate,
        "zip" => Builtin::Zip,
        "reversed" => Builtin::Reversed,
        "map" => Builtin::Map,
        "filter" => Builtin::Filter,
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
    "dataclasses",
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
        assert_eq!(builtin_by_name("set"), Some(Builtin::Set));
        assert_eq!(builtin_by_name("dict"), Some(Builtin::Dict));
        assert_eq!(builtin_by_name("sum"), Some(Builtin::Sum));
        assert_eq!(builtin_by_name("sorted"), Some(Builtin::Sorted));
        assert_eq!(builtin_by_name("map"), Some(Builtin::Map));
        assert_eq!(builtin_by_name("filter"), Some(Builtin::Filter));
        assert_eq!(builtin_by_name("lambda"), None);
        assert_eq!(builtin_by_name("sys"), None);
    }
}
