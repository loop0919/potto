//! コンテナの型。リスト・辞書・集合のリテラル、リストと集合の演算、代入の左辺と `del` の添字。
//!
//! - リストの要素、辞書のキーと値、集合の要素はそれぞれすべて同じ型（設計書の「型」）。`[]`・`{}`・
//!   `set()`・`dict()` と空のタプルの要素の型変数は `empty_elems` に覚える。
//! - 辞書のキーと集合の要素の型には、作った場所で `Rule::Hashable` を付ける（型注釈の型は、その場で
//!   確かめる）。
//! - 添字は読み出しと同じ規則（`Rule::Index`）で型を決める。代入の左辺は `Access::Store`
//!   （str・タプル・可変長タプルは `immutable_item`）、`del` は `Access::Del`（リストと辞書だけ）。
//! - `a += x` は、a がリストなら x は要素の型が合う繰り返しなら何でもよい（`ListExtend`）。
//!   `a = a + b` の b はリストだけ（`ListConcat`）。
//! - 集合の `|`・`&`・`-`・`^` は、両辺が同じ要素の型の集合（`SetOp`）。`s |= t` なども同じ規則で、
//!   文の id に入れる（その場で変える）。

use super::expr::{int_like, int_literal};
use super::{Access, Impl, Infer, Outcome, Rule};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::checked::{OpImpl, SetOp};
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

impl Infer<'_> {
    /// `[a, b, ...]`。要素の型をすべて単一化する。合わなければ型の食い違いを出し、毒にする。
    pub(super) fn list_literal(&mut self, xs: &[Expr], span: Span) -> Type {
        match self.elems(xs, span) {
            Some(elem) => Type::list(elem),
            None => self.poison(),
        }
    }

    /// `{a, b, ...}`。要素の型をすべて単一化し、ハッシュできる型であることを確かめる。
    pub(super) fn set_literal(&mut self, xs: &[Expr], span: Span) -> Type {
        let Some(elem) = self.elems(xs, span) else {
            return self.poison();
        };
        self.hashable(&elem, xs.first().map_or(span, |x| x.span));
        Type::set(elem)
    }

    /// `{k: v, ...}`（`{}` も）。キーの型と値の型をそれぞれ単一化する。キーと値は、Python と同じく
    /// キー、値の順にたどる。
    pub(super) fn dict_literal(&mut self, kvs: &[(Expr, Expr)], span: Span) -> Type {
        let (key, value) = if kvs.is_empty() {
            (self.empty_elem(span), self.empty_elem(span))
        } else {
            (self.store.fresh(), self.store.fresh())
        };
        let mut bad = false;
        for (k, v) in kvs {
            bad |= !self.unify_elem(&key, k);
            bad |= !self.unify_elem(&value, v);
        }
        if bad {
            return self.poison();
        }
        self.hashable(&key, kvs.first().map_or(span, |(k, _)| k.span));
        Type::dict(key, value)
    }

    /// リストと集合のリテラルの要素をたどり、その型を1つに単一化して返す。誤りがあれば None。
    fn elems(&mut self, xs: &[Expr], span: Span) -> Option<Type> {
        if let Some(s) = xs.iter().find(|x| matches!(x.kind, ExprKind::Starred(_))) {
            self.unsupported("* による展開", s.span);
            return None;
        }
        let elem = if xs.is_empty() {
            self.empty_elem(span)
        } else {
            self.store.fresh()
        };
        let mut bad = false;
        for x in xs {
            bad |= !self.unify_elem(&elem, x);
        }
        (!bad).then_some(elem)
    }

    /// 要素の式 x をたどり、その型を elem と単一化する。合わなければ型の食い違いを出す。x が毒か、
    /// 合わなければ false。
    fn unify_elem(&mut self, elem: &Type, x: &Expr) -> bool {
        let t = self.expr(x);
        if self.is_poisoned(&t) {
            return false;
        }
        if let Err(err) = self.store.unify(elem, &t, x.span) {
            let origin = self.store.origin(elem);
            self.mismatch(&err.left, &err.right, x.span, origin);
            return false;
        }
        true
    }

    /// 空のコンテナの要素の型変数（`empty_elems` に覚える）。
    pub(super) fn empty_elem(&mut self, span: Span) -> Type {
        let elem = self.store.fresh();
        self.empty_elems.push((elem.clone(), span, self.cur));
        elem
    }

    // ---- 辞書のキーと集合の要素 ----

    /// 辞書のキーか集合の要素の型 t に、ハッシュできることを確かめる規則（`Rule::Hashable`）を
    /// 付ける。span はそのコンテナを作った場所。
    pub(super) fn hashable(&mut self, t: &Type, span: Span) {
        self.rule_at(None, span, Rule::Hashable, vec![(t.clone(), span)]);
    }

    /// 型注釈の辞書のキーか集合の要素の型 t（span は型注釈）。型注釈の型はもう決まっているので、
    /// その場で確かめる。使えなければ診断を出し、代わりに毒の型を返す（`d: dict[list[int], int] = {}`
    /// の `{}` のキーの規則が、同じ誤りに診断を重ねないように）。
    pub(super) fn hashable_ann(&mut self, t: Type, span: Span) -> Type {
        match self.hash_ok(&t) {
            Some(true) => t,
            Some(false) => {
                let d = self.unhashable_diag(&t, span);
                self.diags.push(d);
                self.poison()
            }
            None => {
                self.hashable(&t, span);
                t
            }
        }
    }

    /// `Rule::Hashable`。使えない型の診断は、その型が決まった場所（なければ作った場所）に出す。
    pub(super) fn hashable_rule(&mut self, t: &Type, span: Span) -> Outcome {
        let z = self.store.zonk(t);
        match self.hash_ok(&z) {
            Some(true) => Outcome::Done(Type::None, Impl::None),
            None => Outcome::Wait,
            Some(false) => {
                let at = self.store.origin(t).unwrap_or(span);
                Outcome::Fail(self.unhashable_diag(&z, at))
            }
        }
    }

    /// ハッシュできる型（int・str・bool、辞書のキーや集合の要素にできるクラス（class.rs の
    /// `class_hashable`）と、それらのタプル・可変長タプル）なら Some(true)、できなければ Some(false)。
    /// 決まっていない部分があって、まだわからなければ None。
    fn hash_ok(&self, t: &Type) -> Option<bool> {
        match t {
            Type::Int | Type::Str | Type::Bool => Some(true),
            Type::Class(c) => Some(self.class_hashable(*c)),
            Type::Var(_) => None,
            Type::VarTuple(t) => self.hash_ok(t),
            Type::Tuple(items) => {
                let each: Vec<Option<bool>> = items.iter().map(|t| self.hash_ok(t)).collect();
                if each.contains(&Some(false)) {
                    Some(false)
                } else if each.contains(&None) {
                    None
                } else {
                    Some(true)
                }
            }
            Type::Float
            | Type::None
            | Type::List(_)
            | Type::Dict(..)
            | Type::Set(_)
            | Type::Func(..)
            | Type::Iter(_) => Some(false),
        }
    }

    /// 集合同士の `|`・`&`・`-`・`^`（`|=` なども）。集合の演算でなければ None（ほかの規則に任せる）。
    pub(super) fn set_binary(
        &mut self,
        op: BinOp,
        l: &Type,
        r: &Type,
        span: Span,
    ) -> Option<Outcome> {
        let set_op = match op {
            BinOp::BitOr => SetOp::Or,
            BinOp::BitAnd => SetOp::And,
            BinOp::Sub => SetOp::Sub,
            BinOp::BitXor => SetOp::Xor,
            _ => return None,
        };
        let (Type::Set(x), Type::Set(y)) = (l, r) else {
            return None;
        };
        Some(match self.store.unify(x, y, span) {
            Ok(()) => Outcome::Done(l.clone(), Impl::Op(OpImpl::SetOp(set_op))),
            Err(_) => self.fail_op(op.symbol(), l, Some(r), span),
        })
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
        if let ExprKind::Slice { .. } = index.kind {
            // del は呼び出し側（`del_target`）が先に断る。
            return self.unsupported("スライスへの代入", index.span);
        }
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

    /// `del` の1つの対象。リストの添字と辞書のキーだけ。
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
