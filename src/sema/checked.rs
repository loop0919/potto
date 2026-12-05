//! 型検査の結果。コード生成はこれと構文木を読む。
//!
//! - `Body::expr_types` には、たどった式の型がすべて入る。入らないのは、呼び出しの
//!   関数の位置の式（`print`、`sys.exit` とその `sys`、def した関数の名前）と、`for` の反復対象の
//!   `range(...)` の呼び出しとその `range` である（値を持たないので型がない）。
//! - def の既定値の式（定数）の型は `main.expr_types` に入る。呼び出しで既定値を使うときは、
//!   その式を呼び出しの位置で書けばよい（型は `Instance::params` と同じ）。
//! - def の本体はインスタンスごとに検査する。本体の式の型と ops は `Instance::body` に、
//!   その def の Param と Local の型は `Instance::body.var_types` に入る。モジュールの変数
//!   （`global x` と書いたものを含む）は、どのインスタンスからも `Checked::globals` の型。
//!   呼ばれない関数（インスタンスのない def）は生成しなくてよい。
//! - メソッドの呼び出し `a.append(x)` は、受け手 `a` と引数の式に型が入る（関数の位置の
//!   `a.append` には入らない）。`OpImpl::Method` は呼び出しの式の id に入る。引数は位置引数と、
//!   `sort` の `reverse=` だけ。値を返さないメソッドの呼び出しの型は None。
//! - `Body::ops` の鍵は、単項・二項演算子、`and`・`or`、比較、呼び出し（メソッドの呼び出しを含む）、
//!   添字の式の id。
//!   代入の左辺と `del` の添字（`a[i] = v`、`a[i] += v`、`del a[i]`）も、その添字の式の id に
//!   読み出しと同じ OpImpl を入れる。`x += v` は文の id（`Stmt::id`）を鍵にする。
//! - 代入の左辺の添字の式の型は、要素の型。分解の左辺（タプルの式）の型は、右辺の型（タプル・
//!   リスト・可変長タプル）。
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
    /// 関数のインスタンス（作った順）。`OpImpl::Call { instance }` はこの番号。
    pub instances: Vec<Instance>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
    /// すべての式の型。
    pub expr_types: HashMap<NodeId, Type>,
    /// このコードの Local と Param の型。
    pub var_types: HashMap<VarId, Type>,
    /// 演算子・比較・呼び出し・添字の式の id → 解決結果。
    pub ops: HashMap<NodeId, OpImpl>,
}

/// 関数を、ある引数の型で呼んだときのもの。同じ def でも引数の型が違えば別のインスタンス。
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    /// def 文の `Stmt.id`。
    pub def: NodeId,
    /// 既定値で埋めた後の、すべての引数の型（def に書いた順）。
    pub params: Vec<Type>,
    pub ret: Type,
    pub body: Body,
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
    Builtin(BuiltinCall),
    /// def した関数の呼び出し。`instance` は `Checked::instances` の番号。
    Call {
        instance: usize,
    },
    SysSetRecursionLimit,
    SysExit,
    /// メソッドの呼び出し。呼び出しの式の id に入れる。
    Method(MethodCall),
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

/// 辞書のメソッド（Task 7 で入れる）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DictMethod {}

/// 集合のメソッド（Task 7 で入れる）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetMethod {}

/// 文字列のメソッド（Task 10 で入れる）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrMethod {}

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
    /// 右辺のコンテナか繰り返しの中に左辺があるか。どう調べるかは右辺の型で決める。
    In {
        negate: bool,
    },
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
    Exit,
}
