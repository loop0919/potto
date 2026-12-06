//! 値の構造体にするクラスを決める（判断13）。値の構造体は、オブジェクトを共有せずにコピーする（生成は
//! codegen/class.rs）。コピーと共有の違いがどのプログラムからも見えないクラスだけを、値の構造体にする。
//!
//! 使うクラスのうち、次をすべて満たすものを値の構造体にする。調べるのは、生成するコード（モジュール直下、
//! 使う関数とメソッドの本体、その中の生成する入れ子の def・無名関数・内包表記）の式と型である。
//! - `__init__` の外で、フィールドに代入しない（`p.x = v`・`p.x += v`・`for p.x in …`・分解の代入先）。
//!   `__init__` の中でも、代入してよいのはその `self` のフィールドだけ（ほかのオブジェクトのフィールドは、
//!   そのクラスの `__init__` の外になる）。
//! - `__init__` が `self` を `self.x`（x はフィールド）の読み書きにしか使わない。メソッドを呼ぶ、引数に渡す、
//!   変数やリストに入れる、返すと、作り終える前のコピーが残る。入れ子の def・無名関数・内包表記の中の
//!   `self.x` はよい（`__init__` の self を参照で取り込む）。
//! - `is` で比べない。
//! - 同じオブジェクトかどうかで比べる `==` に使わない。`__eq__` のない、dataclass でないクラスの、利用者の
//!   コードの `==`・`!=` と、下の「コンテナの中の比べ」のすべて。
//! - `__eq__` を書いたクラスは、コンテナの中で比べない。Python のコンテナは、同じオブジェクトなら `__eq__` を
//!   呼ばずに等しいとする。値の構造体には同じオブジェクトがないので、`__eq__` が同じオブジェクトに False を
//!   返すと結果が変わる。利用者のコードの `a == b` は、Python も `__eq__` を呼ぶのでよい。
//! - `__eq__` のない dataclass は、フィールドのクラス（フィールドの dataclass のフィールドをたどったものも）に
//!   `__eq__` を書いたクラスがない。Python の dataclass の `==` は同じオブジェクトなら等しいとし、値の構造体は
//!   フィールドを比べるので、その `__eq__` が同じオブジェクトに False を返すと結果が変わる。float のフィールドの
//!   NaN でも同じことが起きるが、これは値の構造体にしたまま、README の「出力が違うもの」に書く。
//! - `__repr__` を書いていない dataclass は、フィールドの型（コンテナの中と、`__repr__` のない dataclass の
//!   フィールドも）に `__repr__` を書いたクラスがない。Python の dataclass の repr は、repr の途中の同じオブジェクトを
//!   `...` にする（reprlib.recursive_repr）。値の構造体には同じオブジェクトがないので、利用者の `__repr__` から
//!   （モジュールの変数などを通って）同じオブジェクトの repr に戻ると止まらない。利用者の `__repr__` を呼ばなければ、
//!   生成する repr は利用者のコードを呼ばないので、戻ることはない。生成する `pt_eq` と `pt_hash` は、上の決まりで、
//!   同じオブジェクトのコピーどうしの比べに利用者のコードを呼ばず（クラスのフィールドとコンテナの要素は、ハンドルの
//!   `same` か、同じ決まりを満たす値の構造体）、ハッシュは利用者の `__hash__` だけ（Python も同じオブジェクトを
//!   覚えない）なので、戻っても結果は変わらない。
//! - フィールドの型に、そのクラス自身が（ほかのクラスのフィールドを通しても）出てこない。
//! - どのフィールドも、コピーが長さによらず安い（`cheap_copy`）。値の構造体は、関数とメソッドの呼び出しのたびに
//!   コピーするので、str のフィールドがあると、呼ぶたびに文字列全体をコピーする。
//!
//! コンテナの中の比べ：`in`、リストの `count`・`index`・`remove`、タプル・リスト・辞書・集合どうしの比べ
//! （大小も、最初に `==` でない要素を探す）、要素がクラスでない並べ替え・`min`・`max`（タプルの要素など。
//! key= があれば key の値）、辞書のキーと集合の要素（その型の中のクラスすべて）、dataclass のフィールドの
//! タプルやリストの `==`。並べ替え・`min`・`max` の要素がクラスそのものなら、`__lt__` だけを使う。
//!
//! 辞書のキーと集合の要素にする値の構造体は、上の決まりから、`__hash__` を書いた dataclass だけになる
//! （ハッシュも `==` も、同じオブジェクトかどうかによらない）。
//!
//! 使う dataclass の `pt_eq`（フィールドを比べる）は、比べなくても生成するので、そのフィールドはいつも比べると
//! みなす（`__eq__` のないクラスのフィールドの比べは、そのクラスの同じオブジェクトかどうかの比べになる）。

use std::collections::HashMap;

use crate::sema::checked::{Body, BuiltinCall, Checked, CmpImpl, ListMethod, MethodCall, OpImpl};
use crate::sema::resolve::{ClassRes, Ref, VarId};
use crate::sema::types::Type;
use crate::syntax::ast::*;

/// クラスの番号ごとに、値の構造体にするか（使わないクラスは false）。
pub fn value_classes(checked: &Checked, module: &Module) -> Vec<bool> {
    let mut s = Scan::new(checked);
    for (c, info) in checked.classes.iter().enumerate() {
        if info.used && s.kind[c] == EqKind::Fields {
            s.compared(&Type::Class(c), false);
        }
    }
    each_type(checked, &mut |t| s.keys(t));
    let mut defs = HashMap::new();
    each_def_in(&module.body, &mut |st, f| {
        defs.insert(st.id, f);
    });
    s.code(&module.body, &checked.main, None);
    for (k, func) in checked.functions.iter().enumerate() {
        let f: &FuncDef = defs[&func.def];
        // __init__ なら、そのクラスと self の変数。
        let init = func
            .class
            .filter(|c| checked.classes[*c].init == Some(k))
            .and_then(|c| match checked.res.refs.get(&f.params[0].name.id) {
                Some(Ref::Var(v)) => Some((c, *v)),
                _ => None,
            });
        s.code(&f.body.stmts, &func.body, init);
    }
    (0..checked.classes.len())
        .map(|c| {
            checked.classes[c].used
                && !s.written[c]
                && !s.self_used[c]
                && !s.is_used[c]
                && match s.kind[c] {
                    EqKind::Identity => !s.compared[c],
                    EqKind::User => !s.in_container[c],
                    EqKind::Fields => !s.user_eq_field(c, &mut vec![false; s.kind.len()]),
                }
                && !repr_calls_user(checked, c)
                && !contains_self(checked, c)
                && checked.classes[c].fields.iter().all(|(_, t)| cheap_copy(t))
        })
        .collect()
}

/// 型 t の値のコピーが、長さによらず安いか。int・float・bool、コンテナとオブジェクトのハンドル、それらのタプル。
/// クラスはどれでもよい（値の構造体になるのは、フィールドがこの決まりを満たすクラスだけ。ほかはハンドル）。str は
/// 長さに比例するので、安くない（関数の値は、フィールドに入れられない）。
fn cheap_copy(t: &Type) -> bool {
    match t {
        Type::Int
        | Type::Float
        | Type::Bool
        | Type::Class(_)
        | Type::List(_)
        | Type::Dict(..)
        | Type::Set(_)
        | Type::VarTuple(_) => true,
        Type::Tuple(items) => items.iter().all(cheap_copy),
        Type::Str | Type::Func(..) | Type::Iter(_) | Type::None | Type::Var(_) => false,
    }
}

/// クラスの `==` の決め方（`pt_eq`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EqKind {
    /// `__eq__` のない、dataclass でないクラス。同じオブジェクトかどうか。
    Identity,
    /// `__eq__` を書いたクラス（dataclass も）。
    User,
    /// `__eq__` のない dataclass。フィールドを順に比べる。
    Fields,
}

fn eq_kind(res: &ClassRes) -> EqKind {
    if res.wrote("__eq__") {
        EqKind::User
    } else if res.dataclass {
        EqKind::Fields
    } else {
        EqKind::Identity
    }
}

/// 生成するコードをたどって集めた、クラスごとの使い方。
struct Scan<'a> {
    checked: &'a Checked,
    kind: Vec<EqKind>,
    /// どこかで `==` で比べる。
    compared: Vec<bool>,
    /// コンテナの中で `==` で比べる（Python は同じオブジェクトを先に見る）。
    in_container: Vec<bool>,
    /// フィールドを `compared` に入れた dataclass。
    fields_seen: Vec<bool>,
    /// `is` で比べる。
    is_used: Vec<bool>,
    /// `__init__` の外（ほかのオブジェクトの `__init__` も）でフィールドに代入する。
    written: Vec<bool>,
    /// `__init__` が self を `self.x` の読み書き以外に使う。
    self_used: Vec<bool>,
    /// 今たどっているコードの型と ops。
    body: &'a Body,
    /// 今たどっているコードが `__init__` なら、そのクラスと self の変数。
    init: Option<(usize, VarId)>,
}

impl<'a> Scan<'a> {
    fn new(checked: &'a Checked) -> Scan<'a> {
        let n = checked.classes.len();
        Scan {
            checked,
            kind: checked.res.classes.iter().map(eq_kind).collect(),
            compared: vec![false; n],
            in_container: vec![false; n],
            fields_seen: vec![false; n],
            is_used: vec![false; n],
            written: vec![false; n],
            self_used: vec![false; n],
            body: &checked.main,
            init: None,
        }
    }

    // ---- 比べとハッシュ ----

    /// 型 t の値を `==` で比べる。`in_container` は、t がクラスならその比べがコンテナの中のものか。
    fn compared(&mut self, t: &Type, in_container: bool) {
        match t {
            Type::Class(c) => {
                let c = *c;
                self.compared[c] = true;
                self.in_container[c] |= in_container;
                // dataclass の == は、フィールドを利用者のコードの == と同じく比べる。
                if self.kind[c] == EqKind::Fields && !self.fields_seen[c] {
                    self.fields_seen[c] = true;
                    let checked = self.checked;
                    for (_, ft) in &checked.classes[c].fields {
                        self.compared(ft, false);
                    }
                }
            }
            Type::Tuple(items) => items.iter().for_each(|t| self.compared(t, true)),
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => {
                self.compared(t, true)
            }
            Type::Dict(k, v) => {
                self.compared(k, true);
                self.compared(v, true);
            }
            Type::Func(..)
            | Type::Int
            | Type::Float
            | Type::Bool
            | Type::Str
            | Type::None
            | Type::Var(_) => {}
        }
    }

    /// 型 t の値を `<` で比べる（並べ替え・`min`・`max`）。クラスそのものは `__lt__` だけを使う。タプルと
    /// リストは、最初に `==` でない要素を探す。
    fn ordered(&mut self, t: &Type) {
        if !matches!(t, Type::Class(_)) {
            self.compared(t, true);
        }
    }

    /// 型 t の中の辞書のキーと集合の要素の型は、ハッシュと `==` で引く。
    fn keys(&mut self, t: &Type) {
        match t {
            Type::Dict(k, v) => {
                self.compared(k, true);
                self.keys(k);
                self.keys(v);
            }
            Type::Set(t) => {
                self.compared(t, true);
                self.keys(t);
            }
            Type::Tuple(items) => items.iter().for_each(|t| self.keys(t)),
            Type::List(t) | Type::VarTuple(t) | Type::Iter(t) => self.keys(t),
            Type::Func(ps, r) => {
                ps.iter().for_each(|t| self.keys(t));
                self.keys(r);
            }
            Type::Class(_)
            | Type::Int
            | Type::Float
            | Type::Bool
            | Type::Str
            | Type::None
            | Type::Var(_) => {}
        }
    }

    /// `__eq__` のない dataclass c のフィールドのクラスに（`__eq__` のない dataclass のフィールドをたどっても）、
    /// `__eq__` を書いたクラスがあるか。seen はたどった dataclass。
    fn user_eq_field(&self, c: usize, seen: &mut Vec<bool>) -> bool {
        seen[c] = true;
        self.checked.classes[c].fields.iter().any(|(_, t)| match t {
            Type::Class(d) => match self.kind[*d] {
                EqKind::User => true,
                EqKind::Fields => !seen[*d] && self.user_eq_field(*d, seen),
                EqKind::Identity => false,
            },
            _ => false,
        })
    }

    // ---- コード ----

    /// 1つのコード（文の並び ss、その型と ops の body）をたどる。init は `__init__` のクラスと self の変数。
    fn code(&mut self, ss: &[Stmt], body: &'a Body, init: Option<(usize, VarId)>) {
        self.body = body;
        self.init = init;
        self.block(ss);
    }

    /// 文の並び。モジュール直下の def とクラス（別のコード）と、生成しない入れ子の def には入らない。
    fn block(&mut self, ss: &[Stmt]) {
        for s in ss {
            match &s.kind {
                StmtKind::Expr(e) | StmtKind::Return(Some(e)) => self.expr(e),
                StmtKind::Assign { targets, value } => {
                    for t in targets {
                        self.store(t);
                        self.expr(t);
                    }
                    self.expr(value);
                }
                StmtKind::AnnAssign { target, value, .. } => {
                    if let Some(v) = value {
                        self.store(target);
                        self.expr(v);
                    }
                    self.expr(target);
                }
                StmtKind::AugAssign { target, value, .. } => {
                    self.store(target);
                    self.expr(target);
                    self.expr(value);
                }
                StmtKind::If { branches, orelse } => {
                    for (c, b) in branches {
                        self.expr(c);
                        self.block(&b.stmts);
                    }
                    if let Some(b) = orelse {
                        self.block(&b.stmts);
                    }
                }
                StmtKind::While { cond, body } => {
                    self.expr(cond);
                    self.block(&body.stmts);
                }
                StmtKind::For { target, iter, body } => {
                    self.store(target);
                    self.expr(target);
                    self.expr(iter);
                    self.block(&body.stmts);
                }
                StmtKind::Del(xs) => xs.iter().for_each(|x| self.expr(x)),
                StmtKind::Assert { test, msg } => {
                    self.expr(test);
                    msg.iter().for_each(|m| self.expr(m));
                }
                StmtKind::Input(_) => {
                    each_stmt_expr_in(std::slice::from_ref(s), &mut |e| self.expr(e))
                }
                StmtKind::Def(f) if self.body.nested.contains_key(&s.id) => {
                    for p in &f.params {
                        p.default.iter().for_each(|d| self.expr(d));
                    }
                    self.block(&f.body.stmts);
                }
                StmtKind::Def(_)
                | StmtKind::Class(_)
                | StmtKind::Return(None)
                | StmtKind::Break
                | StmtKind::Continue
                | StmtKind::Pass
                | StmtKind::Global(_)
                | StmtKind::Nonlocal(_)
                | StmtKind::Import { .. }
                | StmtKind::Error => {}
            }
        }
    }

    /// 代入先 t（分解の要素も）のフィールドへの代入。
    fn store(&mut self, t: &Expr) {
        match &t.kind {
            ExprKind::Attribute(base, _) => {
                if let Some(Type::Class(c)) = self.body.expr_types.get(&base.id)
                    && !(self.init.is_some_and(|(ic, _)| ic == *c) && self.is_init_self(base))
                {
                    self.written[*c] = true;
                }
            }
            ExprKind::Tuple(xs) | ExprKind::List(xs) => xs.iter().for_each(|x| self.store(x)),
            ExprKind::Starred(x) => self.store(x),
            _ => {}
        }
    }

    /// e が、今の `__init__` の self の変数か。
    fn is_init_self(&self, e: &Expr) -> bool {
        matches!(e.kind, ExprKind::Name(_))
            && self
                .init
                .is_some_and(|(_, v)| self.checked.res.refs.get(&e.id) == Some(&Ref::Var(v)))
    }

    /// e とその中の式。
    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            // `__init__` の self.x（x はフィールド）は、self を読み書きに使うだけ。
            ExprKind::Attribute(base, name) if self.is_init_self(base) => {
                let (c, _) = self.init.expect("__init__ の self");
                let field = self.checked.classes[c]
                    .fields
                    .iter()
                    .any(|(n, _)| *n == name.name);
                if field {
                    return;
                }
            }
            ExprKind::Name(_) if self.is_init_self(e) => {
                let (c, _) = self.init.expect("__init__ の self");
                self.self_used[c] = true;
            }
            ExprKind::Compare(first, rest) => self.compare(e, first, rest),
            ExprKind::Call { func, args } => self.call(e, func, args),
            _ => {}
        }
        let body = self.body;
        if let Some(OpImpl::BuiltinRef(b)) = body.ops.get(&e.id)
            && let Some(Type::Func(_, ret)) = body.expr_types.get(&e.id)
        {
            self.sorts(*b, ret);
        }
        children(e, &mut |x| self.expr(x));
    }

    /// 比べの式 e（`first op x op y …`）。
    fn compare(&mut self, e: &Expr, first: &Expr, rest: &[(CmpOp, Expr)]) {
        let body = self.body;
        let Some(OpImpl::Compare(stages)) = body.ops.get(&e.id) else {
            return;
        };
        let mut left = first;
        for ((op, right), imp) in rest.iter().zip(stages) {
            if let Some(t) = body.expr_types.get(&left.id) {
                match imp {
                    CmpImpl::Is => {
                        if let Type::Class(c) = t {
                            self.is_used[*c] = true;
                        }
                    }
                    CmpImpl::Object if matches!(op, CmpOp::Eq | CmpOp::Ne) => {
                        self.compared(t, false)
                    }
                    // in は左辺を右辺の要素と比べる。ほかは同じ型どうし。
                    CmpImpl::In { .. } | CmpImpl::Tuple | CmpImpl::Seq | CmpImpl::Unordered => {
                        self.compared(t, true)
                    }
                    CmpImpl::Object
                    | CmpImpl::Int
                    | CmpImpl::Float
                    | CmpImpl::Bool
                    | CmpImpl::Str
                    | CmpImpl::None
                    | CmpImpl::StrIn { .. } => {}
                }
            }
            left = right;
        }
    }

    /// 呼び出しの式 e。要素を `==` で探すリストのメソッドと、並べ替え・`min`・`max`。
    fn call(&mut self, e: &Expr, func: &Expr, args: &[Arg]) {
        let key = args.iter().find_map(|a| match a {
            Arg::Keyword(k, x) if k.name == "key" => Some(x),
            _ => None,
        });
        let body = self.body;
        let ty = |x: &Expr| body.expr_types.get(&x.id);
        match body.ops.get(&e.id) {
            Some(OpImpl::Method(MethodCall::List(
                ListMethod::Count | ListMethod::Index | ListMethod::Remove,
            ))) => {
                if let Some(Arg::Positional(x)) = args.first()
                    && let Some(t) = ty(x)
                {
                    self.compared(t, true);
                }
            }
            Some(OpImpl::Method(MethodCall::List(ListMethod::Sort))) => match key {
                Some(k) => self.key_values(k),
                None => {
                    if let ExprKind::Attribute(recv, _) = &func.kind
                        && let Some(Type::List(t)) = ty(recv)
                    {
                        self.ordered(t);
                    }
                }
            },
            Some(OpImpl::Builtin(
                b @ (BuiltinCall::Sorted
                | BuiltinCall::Min
                | BuiltinCall::Max
                | BuiltinCall::MinIter
                | BuiltinCall::MaxIter),
            )) => match key {
                Some(k) => self.key_values(k),
                None => {
                    if let Some(t) = ty(e) {
                        self.sorts(*b, t);
                    }
                }
            },
            _ => {}
        }
    }

    /// key= の関数 k の値を `<` で比べる。
    fn key_values(&mut self, k: &Expr) {
        let body = self.body;
        if let Some(Type::Func(_, ret)) = body.expr_types.get(&k.id) {
            self.ordered(ret);
        }
    }

    /// 組み込み関数 b（の呼び出しか、値として使う名前）の結果の型が ret のときの、要素の `<` の比べ。
    fn sorts(&mut self, b: BuiltinCall, ret: &Type) {
        match (b, ret) {
            (BuiltinCall::Sorted, Type::List(t)) => self.ordered(t),
            (
                BuiltinCall::Min | BuiltinCall::Max | BuiltinCall::MinIter | BuiltinCall::MaxIter,
                t,
            ) => self.ordered(t),
            _ => {}
        }
    }
}

/// クラス c のフィールドの型に、c 自身が（ほかのクラスのフィールドを通しても）出てくるか。
fn contains_self(checked: &Checked, c: usize) -> bool {
    let mut seen = vec![false; checked.classes.len()];
    let mut stack = vec![c];
    while let Some(d) = stack.pop() {
        for (_, t) in &checked.classes[d].fields {
            let mut found = Vec::new();
            classes_in(t, &mut found);
            for x in found {
                if x == c {
                    return true;
                }
                if !seen[x] {
                    seen[x] = true;
                    stack.push(x);
                }
            }
        }
    }
    false
}

/// クラス c が、生成する repr（`__repr__` を書いていない dataclass。Python では reprlib.recursive_repr で同じ
/// オブジェクトに戻るのを止める）から、利用者の `__repr__` を呼びうるか。フィールドの型に出てくるクラスのうち、
/// `__repr__` を書いたものがあるか（`__repr__` のない dataclass は、そのフィールドもたどる。ほかのクラスの repr は
/// Python の object.__repr__ と同じ形で、利用者のコードを呼ばない）。
fn repr_calls_user(checked: &Checked, c: usize) -> bool {
    let res = &checked.res.classes;
    let generated = |d: usize| res[d].dataclass && !res[d].wrote("__repr__");
    if !generated(c) {
        return false;
    }
    let mut seen = vec![false; checked.classes.len()];
    seen[c] = true;
    let mut stack = vec![c];
    while let Some(d) = stack.pop() {
        for (_, t) in &checked.classes[d].fields {
            let mut found = Vec::new();
            classes_in(t, &mut found);
            for x in found {
                if res[x].wrote("__repr__") {
                    return true;
                }
                if generated(x) && !seen[x] {
                    seen[x] = true;
                    stack.push(x);
                }
            }
        }
    }
    false
}

/// 型 t に出てくるクラス（フィールドには入らない。同じクラスを何度も入れうる）。
pub fn classes_in(t: &Type, out: &mut Vec<usize>) {
    match t {
        Type::Class(c) => out.push(*c),
        Type::Tuple(items) => items.iter().for_each(|t| classes_in(t, out)),
        Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => classes_in(t, out),
        Type::Dict(k, v) => {
            classes_in(k, out);
            classes_in(v, out);
        }
        Type::Func(ps, r) => {
            ps.iter().for_each(|t| classes_in(t, out));
            classes_in(r, out);
        }
        Type::Int | Type::Float | Type::Bool | Type::Str | Type::None | Type::Var(_) => {}
    }
}

/// 生成するコードに出てくる型（変数・式・引数・戻り値・入れ子の def・使うクラスのフィールド）。
fn each_type(checked: &Checked, f: &mut dyn FnMut(&Type)) {
    checked.globals.iter().for_each(|(_, t)| f(t));
    let mut body = |b: &Body| {
        b.expr_types
            .values()
            .chain(b.var_types.values())
            .for_each(&mut *f);
        for (ps, r) in b.nested.values() {
            ps.iter().for_each(&mut *f);
            f(r);
        }
    };
    body(&checked.main);
    for func in &checked.functions {
        body(&func.body);
    }
    for func in &checked.functions {
        func.params.iter().for_each(&mut *f);
        f(&func.ret);
    }
    for c in checked.classes.iter().filter(|c| c.used) {
        c.fields.iter().for_each(|(_, t)| f(t));
    }
}
