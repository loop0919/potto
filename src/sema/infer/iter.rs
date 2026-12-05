//! 繰り返し。繰り返したときの要素の型（`elem_of` の中身）と、繰り返しの値の置き場所の検査。
//!
//! - 繰り返しの値（型が `Iterator` の値。`d.keys()` など）は、それをそのまま受け取る場所にだけ
//!   置ける（判断1）：`for` の反復対象、`in` の右辺、`print(*x)` の x、分解の右辺、繰り返しを
//!   受け取る引数（`a.extend(x)`、`a += x`）。式をたどるときに、その場所の式を `consume` で覚える。
//! - 繰り返しの値を作るかもしれない式（`d.keys()` などの呼び出し）は `note_iter_value` で覚える。
//!   型がすべて決まった後、型が Iterator に決まった式のうち、`consume` していないものに
//!   `iter_value` を出す（`check_iter_positions`）。変数に入れた値は、作った式（代入の右辺）で
//!   1回だけ診断する。変数を使う式には出さない。その式を使った演算がもう誤りを出していれば
//!   （`len(d.keys())` の len）、重ねて出さない。

use super::{Impl, Infer, Outcome};
use crate::diag::{Diagnostic, Severity};
use crate::msg;
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

/// 繰り返しの値を作るかもしれない式。
pub(super) struct IterValue {
    id: NodeId,
    /// 値を作る関数の名前（診断に使う）。
    what: &'static str,
    span: Span,
    /// 式を書いたコードの slots の番号。
    body: usize,
}

impl Infer<'_> {
    /// e は、繰り返しの値をそのまま受け取る場所にある。
    pub(super) fn consume(&mut self, e: &Expr) {
        self.consumed.insert(e.id);
    }

    /// e は、型が Iterator に決まれば繰り返しの値を作る式（what はその関数の名前）。
    pub(super) fn note_iter_value(&mut self, e: &Expr, what: &'static str) {
        self.iter_values.push(IterValue {
            id: e.id,
            what,
            span: e.span,
            body: self.cur,
        });
    }

    /// 型が Iterator に決まった、繰り返しの値を作る式のうち、そのまま受け取る場所にないものに
    /// iter_value を出す。型がすべて決まった後、unresolved の前に呼ぶ。その式を含む位置にもう
    /// 誤りがあれば（式を使った演算の誤り）、出さない。どちらでも、式の型の決まっていない部分は毒に
    /// する（1つの誤りに診断は1つ）。
    pub(super) fn check_iter_positions(&mut self) {
        for v in std::mem::take(&mut self.iter_values) {
            if self.consumed.contains(&v.id) {
                continue;
            }
            let Some(t) = self.slots[v.body].body.expr_types.get(&v.id).cloned() else {
                continue;
            };
            if !matches!(self.store.resolve(&t), Type::Iter(_)) {
                continue;
            }
            self.mark_poison(&t);
            let reported = self.diags.iter().any(|d| {
                let at = d.primary_span();
                d.severity == Severity::Error && at.start <= v.span.start && v.span.end <= at.end
            });
            if !reported {
                let d =
                    Diagnostic::error(msg::iter_value(v.what), v.span).help(msg::iter_value_help());
                self.diags.push(d);
            }
        }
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
                    return Some(self.empty_elem(span));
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
}
