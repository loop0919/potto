//! 関数の値。無名関数 `x => e`、値として使う def と組み込み関数の名前、関数の値の呼び出し、
//! 関数の値の置き場所の検査。
//!
//! - 無名関数の型は `Func`。引数は新しい型変数（無名関数を書いたコードの Param）で、本体はそのコードの
//!   中で検査する。def と同じく、型は1つ（呼ぶたびに型を変えられない）。
//! - def の名前の型は、その def の引数の型と戻り値の型の `Func`。組み込み関数の名前は、決まった15個
//!   だけで、引数1つの `Func`。戻り値の型は、1引数の呼び出しと同じ規則（`Rule::BuiltinRef`）で、引数の
//!   型が決まってから決める。
//! - 関数の値は、呼び出しの関数の位置、def の呼び出しと関数の値の呼び出しの引数、`map`・`filter` の
//!   最初の引数、`key=` の値、名前だけを左辺にした代入の右辺にだけ置ける（判断2。生成する C++ で、
//!   無名関数が取り込んだ変数より長く生きないように）。式をたどるときに、その場所の式を `func_ok` に
//!   覚え、型がすべて決まった後、型が `Func` に決まった名前と無名関数のうち、覚えていないものに
//!   `func_escape` を出す（`check_func_values`）。
//! - `Func` の型の変数への代入は1か所だけ。引数には本体で代入しない。変数には、その持ち主でない
//!   コードから代入しない（モジュールの変数に def の中から、外側の関数の変数に入れ子の def の中から。
//!   入れ子の def を、外側の関数より長く生きる場所に置かないように）。
//! - 上の検査で何も見つからなければ、念のため、生成するコードの式の型の中の `Func`（コンテナの要素と
//!   `Func` の戻り値）も確かめる（`a = []` の要素を、後で関数として呼んだ場合など）。

use super::expr::{Allow, CallArgs, int_like, orderable};
use super::{Impl, Infer, Outcome, Rule, has_var};
use crate::diag::{Diagnostic, Severity, has_errors};
use crate::msg;
use crate::sema::builtins::Builtin;
use crate::sema::checked::{BuiltinCall, OpImpl};
use crate::sema::resolve::{Owner, Ref, VarId, VarKind};
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

/// `Func` の型になりうる式（名前と無名関数）。
pub(super) struct FuncExpr {
    id: NodeId,
    span: Span,
    /// 式を書いたコードの slots の番号。
    body: usize,
}

/// 変数への代入（`store_var`）。
pub(super) struct VarStore {
    var: VarId,
    /// 変数の型。
    ty: Type,
    /// 値の位置。
    span: Span,
    /// 代入を書いたコードの持ち主（モジュール直下か、どの def の本体か）。
    owner: Owner,
}

/// 値として使える組み込み関数か。
fn builtin_value(b: Builtin) -> bool {
    matches!(
        b,
        Builtin::Int
            | Builtin::Float
            | Builtin::Str
            | Builtin::Bool
            | Builtin::Len
            | Builtin::Abs
            | Builtin::Ord
            | Builtin::Chr
            | Builtin::Sum
            | Builtin::Sorted
            | Builtin::List
            | Builtin::Tuple
            | Builtin::Set
            | Builtin::Min
            | Builtin::Max
    )
}

impl Infer<'_> {
    /// 式 e は、関数の値を置ける場所にある。
    pub(super) fn allow_func(&mut self, e: &Expr) {
        self.func_ok.insert(e.id);
    }

    /// 名前か無名関数の式 e を、置き場所の検査のために覚える。
    pub(super) fn note_func_expr(&mut self, e: &Expr) {
        self.func_exprs.push(FuncExpr {
            id: e.id,
            span: e.span,
            body: self.cur,
        });
    }

    /// 変数 v（型 vt）に値を入れた（at は値の位置）。値が毒なら覚えない（診断は出した）。
    pub(super) fn note_store(&mut self, v: VarId, vt: &Type, t: &Type, at: Span) {
        if self.is_poisoned(t) {
            return;
        }
        self.var_stores.push(VarStore {
            var: v,
            ty: vt.clone(),
            span: at,
            owner: self.cur_owner,
        });
    }

    /// 無名関数 `(a, b) => body`。
    pub(super) fn lambda(&mut self, e: &Expr, params: &[Ident], body: &Expr) -> Type {
        self.note_func_expr(e);
        let mut ps = Vec::new();
        for p in params {
            let t = match self.res.refs.get(&p.id).copied() {
                Some(Ref::Var(v)) => self.var_type(v),
                // 名前解決がエラーを出した（同じ名前の引数など）。
                _ => self.poison(),
            };
            ps.push(t);
        }
        let r = self.expr(body);
        if self.is_poisoned(&r) {
            // 本体が誤りなら、引数の型も決まらない（unresolved を重ねない）。
            for p in &ps {
                self.mark_poison(p);
            }
        }
        Type::Func(ps, Box::new(r))
    }

    /// 値として使う def の名前（モジュール直下か入れ子）。
    pub(super) fn def_value(&mut self, e: &Expr, def: NodeId) -> Type {
        let Some((t, op, has_default)) = self.def_value_sig(def) else {
            // 入れ子の def の本体で、後で定義する入れ子の def を値として使った（設計判断10）。
            self.early_refs.insert(def);
            return self.unsupported("後で定義する入れ子の def を値として使うこと", e.span);
        };
        if has_default {
            // 引数の数の食い違いに、既定値は省けないというヒントを添える（`mismatch_diag`）。
            self.default_refs.insert(e.span);
        }
        self.note_func_expr(e);
        // 使わない関数の本体の中の名前（そのコードは Checked に入れない）には書かない。
        if let Some(op) = op {
            self.put_op(e.id, op);
        }
        t
    }

    /// 値として使う組み込み関数の名前。引数1つの `Func`。
    pub(super) fn builtin_value(&mut self, e: &Expr, b: Builtin) -> Type {
        if !builtin_value(b) {
            return self.unsupported("この関数を値として使うこと", e.span);
        }
        self.note_func_expr(e);
        let p = self.store.fresh();
        if b == Builtin::Str {
            // `map(str, ps)` は要素を表示する。
            self.note_print(&p, e.span);
        }
        let r = self.rule(e.id, e.span, Rule::BuiltinRef(b), vec![(p.clone(), e.span)]);
        Type::Func(vec![p], Box::new(r))
    }

    /// `Rule::BuiltinRef`。head は引数の型の先頭。1引数の呼び出しと同じ規則で、戻り値の型を決める。
    pub(super) fn builtin_ref_rule(&mut self, b: Builtin, head: &Type, span: Span) -> Outcome {
        use BuiltinCall as C;
        let done = |t: Type, c: C| Outcome::Done(t, Impl::Op(OpImpl::BuiltinRef(c)));
        match b {
            Builtin::Int | Builtin::Float | Builtin::Abs | Builtin::Len => {
                match self.builtin_rule(b, std::slice::from_ref(head), span) {
                    Outcome::Done(t, Impl::Op(OpImpl::Builtin(c))) => done(t, c),
                    out => out,
                }
            }
            // 関数の値と繰り返しの値の str・bool。ふつうはほかの場所の誤り（置けない場所に置いた関数の
            // 値など）になるので、ほかに誤りがなかったときだけ出す（`check_func_values`）。
            Builtin::Str | Builtin::Bool if matches!(head, Type::Func(..) | Type::Iter(_)) => {
                self.late_diags.push((b.name(), head.clone(), span));
                Outcome::Silent
            }
            Builtin::Str => done(Type::Str, C::StrOf),
            Builtin::Bool => done(Type::Bool, C::BoolOf),
            Builtin::Ord if *head == Type::Str => done(Type::Int, C::Ord),
            Builtin::Chr if int_like(head) => done(Type::Str, C::Chr),
            Builtin::Ord | Builtin::Chr => self.fail_op(b.name(), head, None, span),
            _ => {
                let Some(elem) = self.elem_of_head(head, span) else {
                    let shown = self.display(head);
                    return Outcome::Fail(Diagnostic::error(msg::not_iterable(&shown), span));
                };
                match b {
                    Builtin::List => done(Type::list(elem), C::List),
                    Builtin::Tuple => done(Type::var_tuple(elem), C::Tuple),
                    Builtin::Set => {
                        self.hashable(&elem, span);
                        done(Type::set(elem), C::Set)
                    }
                    Builtin::Sum => match self.store.resolve(&elem) {
                        Type::Int | Type::Bool => done(Type::Int, C::Sum),
                        Type::Float => done(Type::Float, C::Sum),
                        Type::Var(_) => Outcome::Wait,
                        _ => self.fail_op(b.name(), head, None, span),
                    },
                    Builtin::Sorted | Builtin::Min | Builtin::Max => {
                        let z = self.store.zonk(&elem);
                        if has_var(&z) {
                            return Outcome::Wait;
                        }
                        if !orderable(&z) {
                            return self.fail_op(b.name(), head, None, span);
                        }
                        match b {
                            Builtin::Sorted => done(Type::list(elem), C::Sorted),
                            Builtin::Min => done(elem, C::MinIter),
                            _ => done(elem, C::MaxIter),
                        }
                    }
                    _ => unreachable!("値として使えない組み込み関数: {b:?}"),
                }
            }
        }
    }

    /// 関数の値の呼び出し `f(x, ...)`（f は変数・無名関数・値として使う名前など）。f の型を
    /// `Func(引数の型, 新しい型変数)` と単一化する。名前つき引数は受け付けない。
    pub(super) fn call_value(&mut self, e: &Expr, func: &Expr, args: &[Arg]) -> Type {
        self.allow_func(func);
        for a in args {
            if let Arg::Positional(x) = a {
                self.allow_func(x);
            }
        }
        let ft = self.expr(func);
        let fname = match &func.kind {
            ExprKind::Name(n) => n.clone(),
            ExprKind::Lambda { .. } => "無名関数".to_string(),
            _ => "関数".to_string(),
        };
        let Some(CallArgs { pos, bad, .. }) = self.call_args(&fname, args, &[], Allow::Plain)
        else {
            self.mark_poison(&ft);
            return self.poison();
        };
        if bad || pos.iter().any(|(t, _)| self.is_poisoned(t)) {
            self.mark_poison(&ft);
            return self.poison();
        }
        if self.is_poisoned(&ft) {
            // 関数の一部（無名関数の本体の型など）が毒なら、残りの引数の型も決めない（unresolved を
            // 重ねない）。
            self.mark_poison(&ft);
            return self.poison();
        }
        match self.store.resolve(&ft) {
            // 引数の数が合えば、引数ごとに def の呼び出しと同じく単一化する。
            Type::Func(ps, r) if ps.len() == pos.len() => {
                let mut ok = true;
                for ((t, span), want) in pos.iter().zip(&ps) {
                    if let Err(err) = self.store.unify(want, t, *span) {
                        let origin = self.store.origin(want);
                        self.mismatch(&err.left, &err.right, *span, origin);
                        ok = false;
                    }
                }
                if !ok {
                    self.mark_poison(&ft);
                    return self.poison();
                }
                self.put_op(e.id, OpImpl::CallValue);
                *r
            }
            // 引数の数が違えば、def の呼び出しと同じ文言にする。
            Type::Func(ps, _) => {
                self.error(msg::arg_count(&fname, ps.len(), pos.len()), e.span);
                self.mark_poison(&ft);
                for (t, _) in &pos {
                    self.mark_poison(t);
                }
                self.poison()
            }
            Type::Var(_) => {
                let ret = self.store.fresh();
                let shape = Type::Func(
                    pos.iter().map(|(t, _)| t.clone()).collect(),
                    Box::new(ret.clone()),
                );
                if let Err(err) = self.store.unify(&ft, &shape, e.span) {
                    let origin = self.store.origin(&ft);
                    self.mismatch(&err.left, &err.right, e.span, origin);
                    self.mark_poison(&ft);
                    return self.poison();
                }
                self.put_op(e.id, OpImpl::CallValue);
                ret
            }
            head => {
                let shown = self.display(&head);
                self.error(msg::op_types("()", &shown, None), e.span);
                self.poison()
            }
        }
    }

    /// 関数を受け取る引数 f（`map`・`filter` の関数、`key=`）の型を、`Func(params, 新しい型変数)` と
    /// 単一化し、その型変数（関数の戻り値の型）を返す。合わなければ診断を出して None。
    pub(super) fn func_arg(&mut self, params: Vec<Type>, (f, span): &(Type, Span)) -> Option<Type> {
        if self.is_poisoned(f) || params.iter().any(|p| self.is_poisoned(p)) {
            self.mark_poison(f);
            return None;
        }
        let ret = self.store.fresh();
        let shape = Type::Func(params, Box::new(ret.clone()));
        if let Err(err) = self.store.unify(&shape, f, *span) {
            self.mismatch(&err.left, &err.right, *span, None);
            self.mark_poison(f);
            return None;
        }
        Some(ret)
    }

    /// `key=` の値 key（要素の型 elem を受け取る関数）。戻り値の型を並べられることを、決まってから
    /// 確かめる（`Rule::Orderable`）。
    pub(super) fn key_arg(&mut self, b: Builtin, elem: &Type, key: &(Type, Span)) {
        if let Some(k) = self.func_arg(vec![elem.clone()], key) {
            let args = vec![key.clone(), (k, key.1)];
            self.rule_at(None, key.1, Rule::Orderable(b), args);
        }
    }

    // ---- 置き場所の検査 ----

    /// 関数の値の置き場所と、`Func` の型の変数への代入を確かめる。型がすべて決まった後、unresolved の
    /// 前に呼ぶ。診断を出した式と変数の型の決まっていない部分は毒にする（1つの誤りに診断は1つ）。
    pub(super) fn check_func_values(&mut self) {
        let mut found = false;
        for x in std::mem::take(&mut self.func_exprs) {
            if self.func_ok.contains(&x.id) {
                continue;
            }
            let Some(t) = self.slots[x.body].body.expr_types.get(&x.id).cloned() else {
                continue;
            };
            if !matches!(self.store.resolve(&t), Type::Func(..)) || self.is_poisoned(&t) {
                continue;
            }
            found |= self.func_escape(&t, x.span);
        }
        // 引数への代入と、変数の持ち主でないコードからの代入（def の中からのモジュールの変数、入れ子の
        // def の中からの外側の関数の変数）は、どれも置けない。ほかの代入は、変数ごとに最初の1つだけを
        // 置ける。
        let mut seen: Vec<VarId> = Vec::new();
        for s in std::mem::take(&mut self.var_stores) {
            if !matches!(self.store.resolve(&s.ty), Type::Func(..)) || self.is_poisoned(&s.ty) {
                continue;
            }
            let info = &self.res.vars[s.var.0 as usize];
            let bad = info.kind == VarKind::Param || info.owner != s.owner || seen.contains(&s.var);
            if bad {
                found |= self.func_escape(&s.ty, s.span);
            } else {
                seen.push(s.var);
            }
        }
        let late = std::mem::take(&mut self.late_diags);
        if found || has_errors(&self.diags) {
            return;
        }
        if late.is_empty() {
            self.check_func_types();
        }
        // 型がすべて決まった後に文言を作る。
        for (name, t, span) in late {
            let shown = self.display(&t);
            self.error(msg::op_types(name, &shown, None), span);
        }
    }

    /// 生成するコードの式の型と、使う関数の戻り値の型の中に、置けない `Func`（コンテナの要素、
    /// `Func` の戻り値、関数の戻り値）があれば、最初の式に func_escape を出す。
    fn check_func_types(&mut self) {
        let mut bad: Option<Span> = None;
        for slot in &self.slots {
            if !slot.report_unresolved {
                continue;
            }
            for (id, span) in &slot.order {
                let t = self.store.zonk(&slot.body.expr_types[id]);
                if nested_func(&t, false) && bad.is_none_or(|b| span.start < b.start) {
                    bad = Some(*span);
                }
            }
        }
        let rets = self
            .defs
            .values()
            .filter(|info| info.func.is_some())
            .map(|info| (&info.ret, info.f.name.span))
            .chain(
                self.nested
                    .values()
                    .filter(|info| info.used)
                    .map(|info| (&info.ret, info.f.name.span)),
            );
        for (ret, at) in rets {
            let ret = self.store.zonk(ret);
            if nested_func(&ret, true) && bad.is_none_or(|b| at.start < b.start) {
                bad = Some(at);
            }
        }
        if let Some(span) = bad {
            self.diags
                .push(Diagnostic::error(msg::func_escape(), span).help(msg::func_escape_help()));
        }
    }

    /// 関数の値を置けない場所の診断を出し、t を毒にする。その位置にもう誤りがあれば（関数の値を
    /// 使った演算の誤り）、出さない。出したら true。
    fn func_escape(&mut self, t: &Type, span: Span) -> bool {
        self.mark_poison(t);
        let reported = self.diags.iter().any(|d| {
            let at = d.primary_span();
            d.severity == Severity::Error && at.start <= span.start && span.end <= at.end
        });
        if !reported {
            let d = Diagnostic::error(msg::func_escape(), span).help(msg::func_escape_help());
            self.diags.push(d);
        }
        !reported
    }
}

/// t の中に、置けない `Func` があるか。`top` が true なら、t そのものが `Func` でも置けない（関数の
/// 戻り値）。`Func` の引数は `Func` でもよい。
fn nested_func(t: &Type, top: bool) -> bool {
    match t {
        Type::Func(ps, r) => {
            top || ps.iter().any(|p| nested_func(p, false)) || nested_func(r, true)
        }
        Type::Tuple(items) => items.iter().any(|i| nested_func(i, true)),
        Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => nested_func(t, true),
        Type::Dict(k, v) => nested_func(k, true) || nested_func(v, true),
        Type::Var(_)
        | Type::Int
        | Type::Float
        | Type::Bool
        | Type::Str
        | Type::None
        | Type::Class(_) => false,
    }
}
