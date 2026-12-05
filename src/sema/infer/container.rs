//! コンテナの型。リストのリテラル、繰り返しの要素、リストの演算、代入の左辺と `del` の添字。
//!
//! - リストの要素はすべて同じ型（設計書の「型」）。`[]` と空のタプルの要素の型変数は
//!   `empty_elems` に覚える。
//! - 添字は読み出しと同じ規則（`Rule::Index`）で型を決める。代入の左辺は `Access::Store`
//!   （str・タプル・可変長タプルは `immutable_item`）、`del` は `Access::Del`（リストだけ）。
//! - `a += x` は、a がリストなら x は要素の型が合う繰り返しなら何でもよい（`ListExtend`）。
//!   `a = a + b` の b はリストだけ（`ListConcat`）。

use super::expr::{int_like, int_literal};
use super::{Access, Impl, Infer, Outcome, Rule};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::checked::OpImpl;
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

impl Infer<'_> {
    /// `[a, b, ...]`。要素の型をすべて単一化する。合わなければ型の食い違いを出し、毒にする。
    pub(super) fn list_literal(&mut self, xs: &[Expr], span: Span) -> Type {
        if let Some(s) = xs.iter().find(|x| matches!(x.kind, ExprKind::Starred(_))) {
            return self.unsupported("* による展開", s.span);
        }
        let elem = self.store.fresh();
        if xs.is_empty() {
            self.empty_elems.push((elem.clone(), span, self.cur));
        }
        let mut bad = false;
        for x in xs {
            let t = self.expr(x);
            if self.is_poisoned(&t) {
                bad = true;
                continue;
            }
            if let Err(err) = self.store.unify(&elem, &t, x.span) {
                let origin = self.store.origin(&elem);
                self.mismatch(&err.left, &err.right, x.span, origin);
                bad = true;
            }
        }
        if bad { self.poison() } else { Type::list(elem) }
    }

    /// 先頭が決まった型を繰り返したときの要素の型（`elem_of` の中身）。繰り返せなければ None。
    /// 決まった長さのタプルは、要素の型をすべて単一化する。空のタプルの要素の型変数は、
    /// 空のリテラルと同じく `empty_elems` に覚える。
    pub(super) fn elem_of_head(&mut self, head: &Type, span: Span) -> Option<Type> {
        Some(match head {
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => (**t).clone(),
            Type::Dict(k, _) => (**k).clone(),
            Type::Str => Type::Str,
            Type::Tuple(items) => {
                let Some(first) = items.first() else {
                    let elem = self.store.fresh();
                    self.empty_elems.push((elem.clone(), span, self.cur));
                    return Some(elem);
                };
                for t in &items[1..] {
                    self.store.unify(first, t, span).ok()?;
                }
                first.clone()
            }
            Type::Var(_) | Type::Int | Type::Float | Type::Bool | Type::None | Type::Func(..) => {
                return None;
            }
        })
    }

    /// `Rule::Elem`。
    pub(super) fn elem_rule(&mut self, args: &[(Type, Span)], heads: &[Type]) -> Outcome {
        match self.elem_of_head(&heads[0], args[0].1) {
            Some(t) => Outcome::Done(t, Impl::None),
            None => {
                let shown = self.display(&heads[0]);
                Outcome::Fail(Diagnostic::error(msg::not_iterable(&shown), args[0].1))
            }
        }
    }

    /// リストの `+` と `*`。リストの演算でなければ None（ほかの規則に任せる）。
    pub(super) fn list_binary(
        &mut self,
        op: BinOp,
        l: &Type,
        r: &Type,
        span: Span,
    ) -> Option<Outcome> {
        let done = |t: &Type, op: OpImpl| Some(Outcome::Done(t.clone(), Impl::Op(op)));
        match (op, l, r) {
            (BinOp::Add, Type::List(x), Type::List(y)) => match self.store.unify(x, y, span) {
                Ok(()) => done(l, OpImpl::ListConcat),
                Err(_) => Some(self.fail_op("+", l, Some(r), span)),
            },
            (BinOp::Mul, Type::List(_), t) if int_like(t) => {
                done(l, OpImpl::ListRepeat { list_on_left: true })
            }
            (BinOp::Mul, t, Type::List(_)) if int_like(t) => done(
                r,
                OpImpl::ListRepeat {
                    list_on_left: false,
                },
            ),
            _ => None,
        }
    }

    /// `Rule::AugAssign`。代入先がリストの `+=`・`*=` はその場で変える。ほかは二項演算子と同じ。
    pub(super) fn aug_rule(
        &mut self,
        op: BinOp,
        args: &[(Type, Span)],
        heads: &[Type],
        span: Span,
    ) -> Outcome {
        let (l, r) = (&heads[0], &heads[1]);
        let Type::List(elem) = l else {
            return self.binary_outcome(op, l, r, span);
        };
        let value_span = args[1].1;
        match op {
            BinOp::Add => {
                let Some(x) = self.elem_of_head(r, value_span) else {
                    let shown = self.display(r);
                    let d = Diagnostic::error(msg::not_iterable(&shown), value_span);
                    return Outcome::Fail(d);
                };
                match self.store.unify(elem, &x, value_span) {
                    Ok(()) => Outcome::Done(l.clone(), Impl::Op(OpImpl::ListExtend)),
                    Err(err) => {
                        let origin = self.store.origin(elem);
                        let d = self.mismatch_diag(&err.left, &err.right, value_span, origin);
                        Outcome::Fail(d)
                    }
                }
            }
            BinOp::Mul if int_like(r) => {
                Outcome::Done(l.clone(), Impl::Op(OpImpl::ListRepeatInPlace))
            }
            _ => self.fail_op(op.symbol(), l, Some(r), span),
        }
    }

    // ---- 代入の左辺と del ----

    /// 代入先か del の添字 `base[index]`。対象と添字の型を決め、要素の型を target の型として
    /// 記録して返す（OpImpl は target の id に入る）。
    pub(super) fn item_target(
        &mut self,
        target: &Expr,
        base: &Expr,
        index: &Expr,
        access: Access,
    ) -> Type {
        let bt = self.expr(base);
        let it = self.expr(index);
        let args = vec![(bt, base.span), (it, index.span)];
        let rule = Rule::Index(int_literal(index), access);
        let elem = self.rule(target.id, target.span, rule, args);
        self.record(target.id, target.span, elem)
    }

    /// `base[index] = 値`。値の型 t を要素の型と単一化する。`at` は値の位置。
    pub(super) fn store_item(
        &mut self,
        target: &Expr,
        base: &Expr,
        index: &Expr,
        t: &Type,
        at: Span,
    ) {
        let elem = self.item_target(target, base, index, Access::Store);
        if self.is_poisoned(&elem) || self.is_poisoned(t) {
            return;
        }
        if let Err(err) = self.store.unify(&elem, t, at) {
            let origin = self.store.origin(&elem);
            self.mismatch(&err.left, &err.right, at, origin);
        }
    }

    /// `base[index] op= value`。演算の OpImpl は文の id に入る。
    pub(super) fn aug_item(
        &mut self,
        s: &Stmt,
        target: &Expr,
        (base, index): (&Expr, &Expr),
        op: BinOp,
        value: &Expr,
    ) {
        let elem = self.item_target(target, base, index, Access::Store);
        let rt = self.expr(value);
        let args = vec![(elem.clone(), target.span), (rt, value.span)];
        let result = self.rule(s.id, s.span, Rule::AugAssign(op), args);
        if self.is_poisoned(&elem) || self.is_poisoned(&result) {
            return;
        }
        if let Err(err) = self.store.unify(&elem, &result, s.span) {
            let origin = self.store.origin(&elem);
            self.mismatch(&err.left, &err.right, s.span, origin);
        }
    }

    /// `del` の1つの対象。リストの添字だけ（Task 7 で辞書のキーも）。
    pub(super) fn del_target(&mut self, t: &Expr) {
        match &t.kind {
            ExprKind::Subscript(base, index) if !matches!(index.kind, ExprKind::Slice { .. }) => {
                self.item_target(t, base, index, Access::Del);
            }
            ExprKind::Subscript(..) => {
                self.unsupported("この del", t.span);
            }
            _ => {
                self.expr(t);
                self.unsupported("この del", t.span);
            }
        }
    }
}
