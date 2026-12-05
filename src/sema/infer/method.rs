//! メソッドの型。`受け手.name(引数)` は、受け手の型の外側が決まってから（`Rule::Method`）、受け手の
//! 型ごとの関数（`list_method`）で型を決める。
//!
//! - 引数は、受け手、位置引数、名前つき引数の順に評価する（生成も同じ順）。
//! - 名前つき引数の名前は、受け手の型が決まってから確かめる（`unknown_kw`）。同じ名前を2回
//!   書いたものは、呼び出しの場所で診断を出す。
//! - 知らないメソッドは `method_unavailable`。文字列・辞書・集合のメソッドは Task 7・10 で入れる
//!   （それまでは `unsupported("このメソッド")`）。
//! - 受け手の要素の型を決める引数（`append(x)` の x）は、要素の型と単一化する。int の引数
//!   （`pop(i)`・`insert(i, x)` の i）と `sort` の `reverse=` は、決まっていなければ int・bool にする。
//! - `extend` は引数の型の先頭が、`sort` は要素の型のすべてが決まるまで待つ。

use super::expr::{Allow, CallArgs, int_like, orderable};
use super::{Impl, Infer, Outcome, Rule, has_var};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::checked::{ListMethod, MethodCall, OpImpl};
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

/// メソッドの呼び出しの引数（受け手を除く）。
struct MethodArgs<'x> {
    name: &'x str,
    pos: &'x [(Type, Span)],
    /// 名前つき引数の名前と、その値の型と位置。
    kw: Vec<(&'x str, &'x (Type, Span))>,
    /// 呼び出しの位置。
    span: Span,
}

impl Infer<'_> {
    /// 値のメソッドの呼び出し `base.attr(args)`。受け手と引数をたどり、`Rule::Method` を当てはめる。
    pub(super) fn value_method_call(
        &mut self,
        e: &Expr,
        base: &Expr,
        attr: &Ident,
        args: &[Arg],
    ) -> Type {
        let recv = self.expr(base);
        // どの名前つき引数を受け付けるかは受け手の型で決まるので、ここでは書いた名前をすべて通す。
        let names: Vec<&str> = args
            .iter()
            .filter_map(|a| match a {
                Arg::Keyword(k, _) => Some(k.name.as_str()),
                _ => None,
            })
            .collect();
        let Some(CallArgs { pos, kw, bad }) =
            self.call_args(&attr.name, args, &names, Allow::Plain)
        else {
            return self.poison();
        };
        if bad {
            return self.poison();
        }
        let mut all = vec![(recv, base.span)];
        all.extend(pos);
        let mut kws = Vec::new();
        for (k, t, span) in kw {
            kws.push(k);
            all.push((t, span));
        }
        let rule = Rule::Method {
            name: attr.name.clone(),
            kws,
        };
        self.rule(e.id, e.span, rule, all)
    }

    /// `Rule::Method`。args は、受け手、位置引数、名前つき引数（kws の順）。受け手の型の先頭が
    /// まだ変数なら Wait。
    pub(super) fn method_rule(
        &mut self,
        name: &str,
        kws: &[String],
        args: &[(Type, Span)],
        span: Span,
    ) -> Outcome {
        let recv = self.store.resolve(&args[0].0);
        let split = args.len() - kws.len();
        let call = MethodArgs {
            name,
            pos: &args[1..split],
            kw: kws.iter().map(String::as_str).zip(&args[split..]).collect(),
            span,
        };
        match &recv {
            Type::Var(_) => Outcome::Wait,
            Type::List(elem) => self.list_method(&call, &recv, elem),
            // Task 7（辞書・集合）と Task 10（文字列）で入れる。
            Type::Str | Type::Dict(..) | Type::Set(_) => {
                Outcome::Fail(Diagnostic::error(msg::unsupported("このメソッド"), span))
            }
            _ => self.method_unavailable(&recv, name, span),
        }
    }

    fn method_unavailable(&self, recv: &Type, name: &str, span: Span) -> Outcome {
        let d = Diagnostic::error(msg::method_unavailable(&self.display(recv), name), span);
        Outcome::Fail(d)
    }

    /// リストのメソッド。recv は受け手の型（`list[elem]`）。
    fn list_method(&mut self, call: &MethodArgs, recv: &Type, elem: &Type) -> Outcome {
        use ListMethod as L;
        // (メソッド, 位置引数の数の下限と上限, 受け付ける名前つき引数)
        let (m, (lo, hi), kw_ok): (ListMethod, (usize, usize), &[&str]) = match call.name {
            "append" => (L::Append, (1, 1), &[]),
            "pop" => (L::Pop, (0, 1), &[]),
            "extend" => (L::Extend, (1, 1), &[]),
            "insert" => (L::Insert, (2, 2), &[]),
            "remove" => (L::Remove, (1, 1), &[]),
            "index" => (L::Index, (1, 1), &[]),
            "count" => (L::Count, (1, 1), &[]),
            // key= は Task 11 で入れる。
            "sort" => (L::Sort, (0, 0), &["reverse"]),
            "reverse" => (L::Reverse, (0, 0), &[]),
            "copy" => (L::Copy, (0, 0), &[]),
            "clear" => (L::Clear, (0, 0), &[]),
            _ => return self.method_unavailable(recv, call.name, call.span),
        };
        if let Some((k, _)) = call.kw.iter().find(|(k, _)| !kw_ok.contains(k)) {
            let d = Diagnostic::error(msg::unknown_kw(call.name, k), call.span);
            return Outcome::Fail(d);
        }
        let n = call.pos.len();
        if n < lo || n > hi {
            let expected = if n < lo { lo } else { hi };
            let d = Diagnostic::error(msg::arg_count(call.name, expected, n), call.span);
            return Outcome::Fail(d);
        }
        // extend の引数は、要素の型を見るので、先頭が決まるまで待つ。sort は、要素を並べられるか
        // （`<` があるか）を見るので、要素の型がすべて決まるまで待つ（`a = []; a.sort()` の要素は、
        // 後の `append` か、空のリテラルの既定の int で決まる）。
        let wait = match m {
            L::Extend => matches!(self.store.resolve(&call.pos[0].0), Type::Var(_)),
            L::Sort => has_var(&self.store.zonk(elem)),
            _ => false,
        };
        if wait {
            return Outcome::Wait;
        }
        if let Err(d) = self.list_method_args(m, call, recv, elem) {
            return Outcome::Fail(d);
        }
        let ret = match m {
            L::Pop => elem.clone(),
            L::Index | L::Count => Type::Int,
            L::Copy => recv.clone(),
            L::Append | L::Extend | L::Insert | L::Remove | L::Sort | L::Reverse | L::Clear => {
                Type::None
            }
        };
        Outcome::Done(ret, Impl::Op(OpImpl::Method(MethodCall::List(m))))
    }

    /// リストのメソッドの引数の型を確かめる（数は確かめた）。
    fn list_method_args(
        &mut self,
        m: ListMethod,
        call: &MethodArgs,
        recv: &Type,
        elem: &Type,
    ) -> Result<(), Diagnostic> {
        use ListMethod as L;
        let pos = call.pos;
        match m {
            L::Append | L::Remove | L::Index | L::Count => self.elem_arg(elem, &pos[0]),
            L::Insert => {
                self.int_arg(call.name, &pos[0])?;
                self.elem_arg(elem, &pos[1])
            }
            L::Pop => match pos.first() {
                Some(i) => self.int_arg(call.name, i),
                None => Ok(()),
            },
            L::Extend => {
                // a += x と同じく、要素の型が合う繰り返しなら何でもよい。
                let (t, span) = &pos[0];
                let head = self.store.resolve(t);
                let Some(x) = self.elem_of_head(&head, *span) else {
                    let shown = self.display(&head);
                    return Err(Diagnostic::error(msg::not_iterable(&shown), *span));
                };
                self.elem_arg(elem, &(x, *span))
            }
            L::Sort => {
                if !orderable(&self.store.zonk(elem)) {
                    let shown = self.display(recv);
                    return Err(Diagnostic::error(
                        msg::op_types(call.name, &shown, None),
                        call.span,
                    ));
                }
                match call.kw.first() {
                    Some((_, reverse)) => self.bool_arg(reverse),
                    None => Ok(()),
                }
            }
            L::Reverse | L::Copy | L::Clear => Ok(()),
        }
    }

    /// 要素の型と単一化する。
    fn elem_arg(&mut self, elem: &Type, (t, span): &(Type, Span)) -> Result<(), Diagnostic> {
        self.store.unify(elem, t, *span).map_err(|err| {
            let origin = self.store.origin(elem);
            self.mismatch_diag(&err.left, &err.right, *span, origin)
        })
    }

    /// int（か bool）の引数。決まっていなければ int にする。違えば `{name} は {型} に使えません`。
    fn int_arg(&mut self, name: &str, (t, span): &(Type, Span)) -> Result<(), Diagnostic> {
        match self.store.resolve(t) {
            Type::Var(_) => {
                // 決まっていない型変数と int の単一化は失敗しない。
                let _ = self.store.unify(t, &Type::Int, *span);
                Ok(())
            }
            h if int_like(&h) => Ok(()),
            h => {
                let shown = self.display(&h);
                Err(Diagnostic::error(msg::op_types(name, &shown, None), *span))
            }
        }
    }

    /// bool（か int）の引数。決まっていなければ bool にする。
    fn bool_arg(&mut self, (t, span): &(Type, Span)) -> Result<(), Diagnostic> {
        match self.store.resolve(t) {
            Type::Var(_) => {
                let _ = self.store.unify(t, &Type::Bool, *span);
                Ok(())
            }
            h if int_like(&h) => Ok(()),
            h => Err(self.mismatch_diag(&Type::Bool, &h, *span, None)),
        }
    }
}
