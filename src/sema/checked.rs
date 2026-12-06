//! 型検査の結果。コード生成はこれと構文木を読む。
//!
//! - `Body::expr_types` には、たどった式の型がすべて入る。入らないのは、呼び出しの
//!   関数の位置の式（`print`、`sys.exit` とその `sys`、def した関数の名前）と、`for` の反復対象と
//!   `reversed(...)` の引数に直接書いた `range(...)` の呼び出しとその `range` である（値を持たないので
//!   型がない）。関数の値を呼ぶ `f(x)` の `f`（変数・無名関数・値として使う名前）には型が入る。
//! - def の既定値の式（定数）の型は `main.expr_types` に入る。呼び出しで既定値を使うときは、
//!   その式を呼び出しの位置で書けばよい（型は `Function::params` と同じ）。
//! - 関数の型は def ごとに1つ。使う def（モジュール直下のコードから、呼び出しと値としての参照を
//!   たどって届く def）だけが `Checked::functions` に入る。本体の式の型と ops は `Function::body` に、
//!   その def の Param と Local の型は `Function::body.var_types` に入る。モジュールの変数（`global x` と
//!   書いたものを含む）は、どの関数からも `Checked::globals` の型。使わない def は生成しない。
//! - 入れ子の def（def の中の def）も、型は def ごとに1つ。使う入れ子の def（使う関数の本体から、
//!   呼び出しと値としての参照をたどって届くもの）は、それを含むモジュール直下の def の
//!   `Function::body` に入る：本体の式の型と ops、その def の Param と Local の型、
//!   `Body::nested` の引数と戻り値の型。使わない入れ子の def は生成しない。入れ子の def の既定値の
//!   式の型は、def 文を書いたコードに入る。外側の関数の変数への代入は、その関数の本体（と、`nonlocal`
//!   と書いた入れ子の def の本体）にだけある。
//! - メソッドの呼び出し `a.append(x)` は、受け手 `a` と引数の式に型が入る（関数の位置の
//!   `a.append` には入らない）。`OpImpl::Method` は呼び出しの式の id に入る。引数は位置引数と、
//!   `sort` の `key=`・`reverse=` だけ。値を返さないメソッドの呼び出しの型は None。
//! - `d.keys()`・`d.values()`・`d.items()`、`range(...)`（`for` の外）・`enumerate`・`zip`・`reversed`・
//!   `map`・`filter` の呼び出しの型は `Iterator[...]`。型が Iterator の式は、`for` の反復対象、`in` の
//!   右辺、`print(*x)` の x、`a.extend(x)` と `a += x` の x（a はリスト）、分解の右辺、繰り返しを受け取る
//!   組み込み関数（`list`・`tuple`・`set`・`dict`・`sorted`・`sum`・繰り返し1つの `min`・`max`・`any`・
//!   `all`・`enumerate`・`zip`、`map`・`filter` の2番目からの引数）の引数にだけある（型検査が確かめた）。`in` の右辺の `d.keys()` は、`d` の `in` と
//!   同じに生成してよい。
//! - 繰り返しを受け取る組み込み関数の引数の型は、繰り返せる型（`elem_of` が要素の型を決めた）。
//!   `reversed` の引数はリスト・文字列・可変長タプル。`enumerate` の start は、2番目の位置引数か、
//!   名前つき引数 `start=` のどちらか（なければ 0）。`sorted` の名前つき引数は `key=` と `reverse=`、
//!   `min`・`max` は `key=`、`a.sort` は `key=` と `reverse=`。名前つき引数は、名前で探す。
//! - 関数の値（型が `Func`）：無名関数 `x => e`、`OpImpl::FuncRef`・`OpImpl::NestedRef`・
//!   `OpImpl::BuiltinRef` を入れた名前、`Func` の型の変数と引数。関数の値の式は、呼び出しの関数の
//!   位置、def の呼び出しと関数の値の呼び出しの引数、`map`・`filter` の最初の引数、`key=` の値、
//!   名前だけを左辺にした代入の右辺にだけある（型検査が確かめた）。コンテナの要素の型と、`Func`・def
//!   の戻り値の型に `Func` はない（`Func` の引数の型にはある）。`Func` の型の変数への代入は1か所だけで、
//!   その変数の持ち主のコード（モジュール直下か、その def の本体）にある。引数には本体で代入しない。
//!   無名関数の引数は、無名関数を書いたコードの Param（そのコードの `var_types` に型が入る）。
//! - `Body::ops` の鍵は、単項・二項演算子、`and`・`or`、比較、呼び出し（メソッドの呼び出しを含む）、
//!   添字の式の id。
//!   代入の左辺と `del` の添字（`a[i] = v`、`a[i] += v`、`del a[i]`、`del d[k]`）も、その添字の式の
//!   id に読み出しと同じ OpImpl を入れる。`x += v` と `s |= t` は文の id（`Stmt::id`）を鍵にする。
//! - 代入の左辺の添字の式の型は、要素の型。分解の左辺（タプルの式）の型は、右辺の型（タプル・
//!   リスト・可変長タプル・Iterator）。
//! - `print(*x)` の x の型は繰り返せる型（`elem_of` が要素の型を決めた）。
//! - `print` の名前つき引数は `sep=`・`end=`・`flush=`。`flush=` は型（bool）を確かめただけで、
//!   生成するコードでは飛ばす（ランタイムは入力を読む前と終わりに必ず出力を流す）。
//! - `BuiltinCall::IntFromStrBase` の base は、2番目の位置引数か、名前つき引数 `base=` のどちらか。

use std::collections::HashMap;

use crate::sema::resolve::{Resolution, VarId};
use crate::sema::types::Type;
use crate::syntax::ast::NodeId;

#[derive(Clone, Debug)]
pub struct Checked {
    pub res: Resolution,
    /// モジュール直下の変数（`VarKind::Global`）。VarId の順。型に Var は残らない。
    pub globals: Vec<(VarId, Type)>,
    /// モジュール直下のコード。モジュールの for・while・if の中で作った変数
    /// （`VarKind::Local`、`Owner::Module`）の型は `main.var_types` に入る。
    pub main: Body,
    /// 使う def の関数とメソッド（def 文の順）。`OpImpl::Call { func }`・`OpImpl::MethodCall { func }` は
    /// この番号。
    pub functions: Vec<Function>,
    /// モジュール直下のクラス（`Resolution::classes` の番号の順。`Type::Class` の番号）。
    pub classes: Vec<ClassInfo>,
}

/// クラス。
#[derive(Clone, Debug, PartialEq)]
pub struct ClassInfo {
    /// class 文の `Stmt.id`。
    pub stmt: NodeId,
    pub name: String,
    /// 使うクラスか（判断8）。使わないクラスは fields が空で、生成しない。生成するコードの型に出てくる
    /// クラスも使うクラスにする（使わないコードで作ったオブジェクトの型が、使うコードの型に出てくるとき）。
    pub used: bool,
    pub dataclass: bool,
    /// 値の構造体にするか（判断13。sema/value_class.rs）。使わないクラスは false。
    pub value: bool,
    /// フィールドの名前と型（`ClassRes::fields` の順）。
    pub fields: Vec<(String, Type)>,
    /// __init__ の Checked::functions の番号。
    pub init: Option<usize>,
    /// 使う特殊メソッドの名前（"__eq__" など。__init__ は除く）と Checked::functions の番号。
    pub specials: Vec<(String, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    /// すべての式の型。
    pub expr_types: HashMap<NodeId, Type>,
    /// このコードの Local と Param の型。
    pub var_types: HashMap<VarId, Type>,
    /// 演算子・比較・呼び出し・添字の式の id → 解決結果。
    pub ops: HashMap<NodeId, OpImpl>,
    /// このコードの中の、生成する入れ子の def（def 文の id → 既定値で埋めた後のすべての引数の型と、
    /// 戻り値の型）。
    pub nested: HashMap<NodeId, (Vec<Type>, Type)>,
}

/// 使う def の関数。
#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    /// def 文の `Stmt.id`。
    pub def: NodeId,
    /// 既定値で埋めた後の、すべての引数の型（def に書いた順）。
    pub params: Vec<Type>,
    pub ret: Type,
    pub body: Body,
    /// メソッドなら、クラスの番号（`Checked::classes`）。最初の引数の型は `Type::Class(番号)`。
    pub class: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitOp {
    And,
    Or,
    Xor,
    LShift,
    RShift,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OpImpl {
    /// int と int（bool は int として扱う）。Div はここに来ない。
    IntArith(ArithOp),
    /// どちらかが float。int のオペランドは float に直す。int / int もここ。
    FloatArith(ArithOp),
    IntPow,
    FloatPow,
    IntNeg,
    FloatNeg,
    IntPos,
    FloatPos,
    IntInvert,
    Not,
    IntBit(BitOp),
    BoolBit(BitOp),
    StrConcat,
    StrRepeat {
        str_on_left: bool,
    },
    TupleConcat,
    /// 連鎖の段ごと。
    Compare(Vec<CmpImpl>),
    /// 両方 bool なら && と ||。
    AndOr {
        bool_only: bool,
    },
    StrIndex,
    /// 負の添字は足し直した後の位置。
    TupleIndex(usize),
    /// リストの添字（読み出し・代入・del）。添字は int か bool。
    ListIndex,
    /// 可変長タプルの添字（読み出しだけ）。
    VarTupleIndex,
    /// 辞書の添字（読み出し・代入・del）。添字の型はキーの型。
    DictIndex,
    /// スライス `base[lo:hi:step]`（リスト・str・可変長タプル）。値は添字の式（`Slice`）の id。
    Slice(NodeId),
    /// リスト同士の `+`。新しいリストを作る。
    ListConcat,
    /// リストと int の `*`。
    ListRepeat {
        list_on_left: bool,
    },
    /// `a += x`（a はリスト、x は要素の型が合う繰り返し）。その場で足す。文の id に入れる。
    ListExtend,
    /// `a *= n`（a はリスト）。その場で繰り返す。文の id に入れる。
    ListRepeatInPlace,
    /// 集合同士の `|`・`&`・`-`・`^`。二項の式の id では新しい集合を作る。`s |= t` などの文の id
    /// では、s をその場で変える。
    SetOp(SetOp),
    Builtin(BuiltinCall),
    /// def した関数の呼び出し。`func` は `Checked::functions` の番号。
    Call {
        func: usize,
    },
    /// 値として使う def の名前（名前の式の id）。型はその def の `Func`。
    FuncRef {
        func: usize,
    },
    /// 入れ子の def の呼び出し。`def` は def 文の id（今のコードの `Body::nested` にある）。
    NestedCall {
        def: NodeId,
    },
    /// 値として使う入れ子の def の名前（名前の式の id）。型はその def の `Func`。
    NestedRef {
        def: NodeId,
    },
    /// 値として使う組み込み関数の名前（名前の式の id）。中身は、その名前を値の型の引数1つで
    /// 呼んだときの `BuiltinCall`（`IntFromStr`・`LenStr`・`Sorted` など）。
    BuiltinRef(BuiltinCall),
    /// 関数の値の呼び出し `f(x, ...)`（呼び出しの式の id）。f の型は `Func`。名前つき引数はない。
    CallValue,
    SysSetRecursionLimit,
    SysExit,
    /// メソッドの呼び出し。呼び出しの式の id に入れる。
    Method(MethodCall),
    /// 利用者のクラスのメソッドの呼び出し `受け手.m(...)`（呼び出しの式の id）。`func` はメソッドの
    /// `Checked::functions` の番号。受け手は、呼び出しの関数の位置の Attribute の左。引数は def の呼び出しと
    /// 同じく、位置引数、名前つき引数、既定値の順に、self の後の引数を埋める。
    MethodCall {
        func: usize,
    },
    /// クラスの名前の呼び出し（オブジェクトを作る）。`class` は `Checked::classes` の番号。引数は
    /// `__init__` の self の後の引数を、def の呼び出しと同じく埋める（`__init__` がなければ引数はない）。
    Construct {
        class: usize,
    },
    /// 左がクラスの `+`・`-`・`*`（`+=` などの文の id にも入る）。`func` は、左のクラスの `__add__`・`__sub__`・
    /// `__mul__` の `Checked::functions` の番号。引数は左、右の順（右は other の型）。
    ClassBinary {
        func: usize,
    },
}

/// 集合の演算。結果の順は判断6（`|` は左の順の後に右にだけある要素、`&` と `-` は左の順、`^` は
/// 左にだけある要素の後に右にだけある要素）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetOp {
    Or,
    And,
    Sub,
    Xor,
}

/// 受け手の型ごとのメソッド。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodCall {
    List(ListMethod),
    Dict(DictMethod),
    Set(SetMethod),
    Str(StrMethod),
}

/// リストのメソッド。`pop()` と `pop(i)` は、引数の数で見分ける。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListMethod {
    Append,
    Pop,
    Extend,
    Insert,
    Remove,
    Index,
    Count,
    Sort,
    Reverse,
    Copy,
    Clear,
}

/// 辞書のメソッド。`get` はいつも既定値つき（`get(k, d)`）。`pop(k)` と `pop(k, d)` は、引数の
/// 数で見分ける。`setdefault` はいつも2引数。`keys`・`values`・`items` は Iterator を返す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DictMethod {
    Get,
    Keys,
    Values,
    Items,
    Pop,
    Setdefault,
    Clear,
    Copy,
}

/// 集合のメソッド。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetMethod {
    Add,
    Remove,
    Discard,
    Clear,
    Copy,
}

/// 文字列のメソッド。どれも文字列を変えず、値を返す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrMethod {
    Split,
    Strip,
    Lstrip,
    Rstrip,
    Join,
    Count,
    Find,
    Rfind,
    Index,
    Replace,
    Startswith,
    Endswith,
    Upper,
    Lower,
    Isdigit,
    Isalpha,
    Isupper,
    Islower,
    Zfill,
    Ljust,
    Rjust,
    Center,
}

impl StrMethod {
    /// 引数の名前（Python の引数の並び）。位置で渡す順で、`split` の sep・maxsplit と `replace` の
    /// count だけは名前でも渡せる。
    pub fn params(self) -> &'static [&'static str] {
        use StrMethod as S;
        match self {
            S::Split => &["sep", "maxsplit"],
            S::Strip | S::Lstrip | S::Rstrip => &["chars"],
            S::Join => &["iterable"],
            S::Count | S::Find | S::Rfind | S::Index | S::Startswith | S::Endswith => {
                &["sub", "start", "end"]
            }
            S::Replace => &["old", "new", "count"],
            S::Upper | S::Lower | S::Isdigit | S::Isalpha | S::Isupper | S::Islower => &[],
            S::Zfill => &["width"],
            S::Ljust | S::Rjust | S::Center => &["width", "fillchar"],
        }
    }

    /// `params` のうち int の引数。ほかは str（`join` の引数は繰り返し）。
    pub fn int_params(self) -> &'static [&'static str] {
        &["maxsplit", "start", "end", "count", "width"]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpImpl {
    /// 両方 int、または int と bool。
    Int,
    /// どちらかが float で、もう片方が数。
    Float,
    /// 両方 bool。
    Bool,
    Str,
    Tuple,
    None,
    StrIn {
        negate: bool,
    },
    /// リスト同士・可変長タプル同士（辞書順）。
    Seq,
    /// 辞書同士・集合同士の `==`・`!=`（順によらない）。
    Unordered,
    /// 右辺のコンテナか繰り返しの中に左辺があるか。どう調べるかは右辺の型で決める（リスト・
    /// 可変長タプル・決まった長さのタプル・辞書のキー・集合・Iterator）。左辺の型は右辺の要素の型。
    In {
        negate: bool,
    },
    /// 同じクラスのオブジェクトどうしの `==`・`!=`・`<`・`>`（`pt_eq`・`pt_lt`）。`<` と `>` は、クラスに `__lt__`
    /// があるときだけ。
    Object,
    /// 同じクラスのオブジェクトどうしの `is`・`is not`（同じオブジェクトか）。
    Is,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinCall {
    Print,
    Input,
    IntFromStr,
    IntFromStrBase,
    IntFromFloat,
    /// int か bool から。
    IntFromInt,
    FloatFromStr,
    /// int・float・bool から。
    FloatFromNum,
    StrOf,
    BoolOf,
    AbsInt,
    AbsFloat,
    Min,
    Max,
    PowInt,
    PowFloat,
    PowMod,
    DivmodInt,
    DivmodFloat,
    LenStr,
    LenTuple,
    /// リスト・辞書・集合・可変長タプルの長さ。
    Len,
    Ord,
    Chr,
    /// `bin(i)`。
    Bin,
    Exit,
    /// `list(x)`。引数がなければ空のリスト。
    List,
    /// `tuple(x)`（`tuple[T, ...]`）。引数がなければ空。
    Tuple,
    /// `set(x)`。引数がなければ空の集合。
    Set,
    /// `dict(x)`（x は2要素のタプルの繰り返しか、辞書）。引数がなければ空の辞書。
    Dict,
    /// `sorted(x)`。名前つき引数 `key=`・`reverse=` を付けられる。
    Sorted,
    /// `sum(x)`。要素は int・bool（結果は int）か float（結果は float）。
    Sum,
    /// 繰り返し1つの `min(x)`・`max(x)`（値を2つ以上並べた形は `Min`・`Max`）。どちらの形も
    /// `key=` を付けられる。
    MinIter,
    MaxIter,
    Any,
    All,
    /// `enumerate(x)`・`enumerate(x, s)`・`enumerate(x, start=s)`。
    Enumerate,
    /// `zip(x, ...)`（1つ以上）。
    Zip,
    /// `reversed(x)`（x はリスト・文字列・可変長タプル）。
    Reversed,
    /// `reversed(range(...))`。range の呼び出しは値を持たない（`for` の反復対象と同じ）。
    ReversedRange,
    /// `for` の外の `range(...)`（`Iterator[int]`）。引数の書き方は `for` と同じ（`=` も付けられる）。
    Range,
    /// `map(f, x, ...)`（繰り返し1つ以上）。`Iterator`。
    Map,
    /// `filter(f, x)`。`Iterator`。
    Filter,
}
