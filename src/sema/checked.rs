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
//! - `Body::ops` の鍵は、単項・二項演算子、`and`・`or`、比較、呼び出し、添字の式の id。
//!   `x += v` は文の id（`Stmt::id`）を鍵にする。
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
    Builtin(BuiltinCall),
    /// def した関数の呼び出し。`instance` は `Checked::instances` の番号。
    Call {
        instance: usize,
    },
    SysSetRecursionLimit,
    SysExit,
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
    Ord,
    Chr,
    Exit,
}
