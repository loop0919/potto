//! メソッドの型。`受け手.name(引数)` は、受け手の型の外側が決まってから（`Rule::Method`）、受け手の
//! 型ごとの関数（`list_method`・`dict_method`・`set_method`）で型を決める。
//!
//! - 引数は、受け手、位置引数、名前つき引数の順に評価する（生成も同じ順）。
//! - 名前つき引数の名前は、受け手の型が決まってから確かめる（`unknown_kw`）。同じ名前を2回
//!   書いたものは、呼び出しの場所で診断を出す。
//! - 知らないメソッドは `method_unavailable`。文字列のメソッドの引数は位置引数だけ（`split(sep)` の
//!   `maxsplit` や `count` の `start`・`end` は使えない）。`join` の引数は繰り返しで、要素は str。
//! - 受け手の要素の型を決める引数（`append(x)` の x、`d.get(k, v)` の k と v）は、要素（キー・値）の
//!   型と単一化する。int の引数（`pop(i)`・`insert(i, x)` の i）と `sort` の `reverse=` は、
//!   決まっていなければ int・bool にする。`sort` の `key=` は、要素の型を受け取る関数。
//! - 辞書の `keys`・`values`・`items` は繰り返しの値（Iterator）を返す。置き場所は iter.rs が確かめる。
//!   既定値のない `get` は使えない（判断7）。
//! - `extend` は引数の型の先頭が決まるまで待つ。`sort` の値（None）はすぐに決め、要素（`key=` が
//!   あれば key の戻り値）を並べられるかだけを、その型がすべて決まるまで待つ（`Rule::Sortable`）。

use super::expr::{Allow, CallArgs, int_like, orderable};
use super::iter::GenPlace;
use super::{Impl, Infer, Outcome, Rule, has_var};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::checked::{DictMethod, ListMethod, MethodCall, OpImpl, SetMethod, StrMethod};
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

/// メソッドの呼び出しの引数（受け手を除く）。
pub(super) struct MethodArgs<'x> {
    pub(super) name: &'x str,
    pub(super) pos: &'x [(Type, Span)],
    /// 名前つき引数の名前と、その値の型と位置。
    pub(super) kw: Vec<(&'x str, &'x (Type, Span))>,
    /// 呼び出しの位置。
    pub(super) span: Span,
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
        if matches!(attr.name.as_str(), "extend" | "join")
            && let Some(Arg::Positional(x)) = args.first()
        {
            // a.extend(x) と s.join(x) の x には、繰り返しの値とジェネレータ式をそのまま置ける。
            self.consume(x);
            self.gen_place(x, GenPlace::Argument);
        }
        if attr.name == "sort" {
            // a.sort(key=f) の f には、関数の値を置ける。
            for a in args {
                if let Arg::Keyword(k, x) = a
                    && k.name == "key"
                {
                    self.allow_func(x);
                }
            }
        }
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
        // 引数の式の id（位置引数、名前つき引数の順。call_args が返す順と同じ）。
        let mut ids: Vec<NodeId> = args
            .iter()
            .filter_map(|a| match a {
                Arg::Positional(x) => Some(x.id),
                _ => None,
            })
            .collect();
        ids.extend(args.iter().filter_map(|a| match a {
            Arg::Keyword(_, x) => Some(x.id),
            _ => None,
        }));
        let mut all = vec![(recv.clone(), base.span)];
        all.extend(pos);
        let mut kws = Vec::new();
        let mut key = None;
        for (k, t, span) in kw {
            if k == "key" {
                key = Some((t.clone(), span));
            }
            kws.push(k);
            all.push((t, span));
        }
        let rule = Rule::Method {
            name: attr.name.clone(),
            kws,
            ids,
        };
        let t = self.rule(e.id, e.span, rule, all);
        match attr.name.as_str() {
            "keys" => self.note_iter_value(e, "keys"),
            "values" => self.note_iter_value(e, "values"),
            "items" => self.note_iter_value(e, "items"),
            _ => {}
        }
        if attr.name == "sort" {
            // 要素の型は、後の append か、空のリテラルの既定の int で決まることがある
            // （`a = []; a.sort()`）。メソッドの呼び出しが毒なら（受け手が sort のない型、引数の
            // 誤り）、何もしない。
            let mut args = vec![(recv, base.span), (t.clone(), e.span)];
            args.extend(key);
            self.rule_at(None, e.span, Rule::Sortable, args);
        }
        t
    }

    /// `Rule::Sortable`。heads は受け手、sort の値、（あれば）key の関数の型の先頭。sort の値が
    /// 決まったので、受け手はリスト（ほかの型の sort は、メソッドの呼び出しが診断を出し、毒になる）、
    /// key は関数（メソッドの呼び出しが要素の型を受け取る関数と単一化した）。key があれば、要素の
    /// 代わりに key の戻り値の型を並べられるか確かめる。
    pub(super) fn sortable_rule(&mut self, heads: &[Type], span: Span) -> Outcome {
        let recv = &heads[0];
        let (shown, ordered) = match (recv, heads.get(2)) {
            (Type::List(_), Some(key @ Type::Func(_, k))) => (key, (**k).clone()),
            (Type::List(elem), None) => (recv, (**elem).clone()),
            _ => return Outcome::Done(Type::None, Impl::None),
        };
        let ordered = self.store.zonk(&ordered);
        if has_var(&ordered) {
            Outcome::Wait
        } else if orderable(&ordered) {
            Outcome::Done(Type::None, Impl::None)
        } else {
            let shown = self.display(shown);
            Outcome::Fail(Diagnostic::error(msg::op_types("sort", &shown, None), span))
        }
    }

    /// `Rule::Method`。args は、受け手、位置引数、名前つき引数（kws の順）。受け手の型の先頭が
    /// まだ変数なら Wait。ids は引数の式の id（受け手を除く。args と同じ順）。受け手がクラスなら
    /// class.rs の `class_method`。
    pub(super) fn method_rule(
        &mut self,
        (name, kws, ids): (&str, &[String], &[NodeId]),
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
            Type::Dict(k, v) => self.dict_method(&call, &recv, k, v),
            Type::Set(elem) => self.set_method(&call, &recv, elem),
            Type::Str => self.str_method(&call, &recv),
            Type::Class(c) => self.class_method(*c, &call, ids),
            _ => self.method_unavailable(&recv, name, span),
        }
    }

    pub(super) fn method_unavailable(&self, recv: &Type, name: &str, span: Span) -> Outcome {
        let d = Diagnostic::error(msg::method_unavailable(&self.display(recv), name), span);
        Outcome::Fail(d)
    }

    /// 名前つき引数がすべて `kw_ok` のどれかで、位置引数の数が lo 以上 hi 以下か。
    fn method_shape(
        &self,
        call: &MethodArgs,
        (lo, hi): (usize, usize),
        kw_ok: &[&str],
    ) -> Result<(), Diagnostic> {
        if let Some((k, _)) = call.kw.iter().find(|(k, _)| !kw_ok.contains(k)) {
            return Err(Diagnostic::error(msg::unknown_kw(call.name, k), call.span));
        }
        let n = call.pos.len();
        if n < lo || n > hi {
            let expected = if n < lo { lo } else { hi };
            let d = Diagnostic::error(msg::arg_count(call.name, expected, n), call.span);
            return Err(d);
        }
        Ok(())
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
            "sort" => (L::Sort, (0, 0), &["key", "reverse"]),
            "reverse" => (L::Reverse, (0, 0), &[]),
            "copy" => (L::Copy, (0, 0), &[]),
            "clear" => (L::Clear, (0, 0), &[]),
            _ => return self.method_unavailable(recv, call.name, call.span),
        };
        if let Err(d) = self.method_shape(call, (lo, hi), kw_ok) {
            return Outcome::Fail(d);
        }
        // extend の引数は、要素の型を見るので、先頭が決まるまで待つ。
        if m == L::Extend && matches!(self.store.resolve(&call.pos[0].0), Type::Var(_)) {
            return Outcome::Wait;
        }
        if let Err(d) = self.list_method_args(m, call, elem) {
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

    /// 辞書のメソッド。recv は受け手の型（`dict[key, value]`）。
    fn dict_method(&mut self, call: &MethodArgs, recv: &Type, key: &Type, value: &Type) -> Outcome {
        use DictMethod as D;
        let (m, arity) = match call.name {
            "get" => (D::Get, (2, 2)),
            "keys" => (D::Keys, (0, 0)),
            "values" => (D::Values, (0, 0)),
            "items" => (D::Items, (0, 0)),
            "pop" => (D::Pop, (1, 2)),
            "setdefault" => (D::Setdefault, (2, 2)),
            "clear" => (D::Clear, (0, 0)),
            "copy" => (D::Copy, (0, 0)),
            _ => return self.method_unavailable(recv, call.name, call.span),
        };
        if m == D::Get && call.pos.len() == 1 && call.kw.is_empty() {
            // 判断7：見つからないときに返す None を、値として持てない。
            let d = Diagnostic::error(msg::unsupported("既定値のない get"), call.span);
            return Outcome::Fail(d);
        }
        if let Err(d) = self.method_shape(call, arity, &[]) {
            return Outcome::Fail(d);
        }
        // 1つ目の引数はキー、2つ目の引数（既定値）は値。
        for (want, arg) in [(key, call.pos.first()), (value, call.pos.get(1))] {
            if let Some(arg) = arg
                && let Err(d) = self.elem_arg(want, arg)
            {
                return Outcome::Fail(d);
            }
        }
        let ret = match m {
            D::Get | D::Pop | D::Setdefault => value.clone(),
            D::Keys => Type::iter(key.clone()),
            D::Values => Type::iter(value.clone()),
            D::Items => Type::iter(Type::Tuple(vec![key.clone(), value.clone()])),
            D::Clear => Type::None,
            D::Copy => recv.clone(),
        };
        Outcome::Done(ret, Impl::Op(OpImpl::Method(MethodCall::Dict(m))))
    }

    /// 集合のメソッド。recv は受け手の型（`set[elem]`）。
    fn set_method(&mut self, call: &MethodArgs, recv: &Type, elem: &Type) -> Outcome {
        use SetMethod as S;
        let (m, arity) = match call.name {
            "add" => (S::Add, (1, 1)),
            "remove" => (S::Remove, (1, 1)),
            "discard" => (S::Discard, (1, 1)),
            "clear" => (S::Clear, (0, 0)),
            "copy" => (S::Copy, (0, 0)),
            _ => return self.method_unavailable(recv, call.name, call.span),
        };
        if let Err(d) = self.method_shape(call, arity, &[]) {
            return Outcome::Fail(d);
        }
        if let Some(arg) = call.pos.first()
            && let Err(d) = self.elem_arg(elem, arg)
        {
            return Outcome::Fail(d);
        }
        let ret = match m {
            S::Copy => recv.clone(),
            S::Add | S::Remove | S::Discard | S::Clear => Type::None,
        };
        Outcome::Done(ret, Impl::Op(OpImpl::Method(MethodCall::Set(m))))
    }

    /// 文字列のメソッド。recv は `str`。引数の名前・並びは `StrMethod::params`（Python の引数と同じ）。
    /// 名前つき引数で渡せるのは `split` の sep・maxsplit と `replace` の count だけ。
    fn str_method(&mut self, call: &MethodArgs, recv: &Type) -> Outcome {
        use StrMethod as S;
        // (メソッド, 省けない引数の数, 名前つきで渡せる引数, 結果の型)
        let (m, lo, kw_ok, ret): (StrMethod, usize, &[&str], Type) = match call.name {
            "split" => (S::Split, 0, &["sep", "maxsplit"], Type::list(Type::Str)),
            "strip" => (S::Strip, 0, &[], Type::Str),
            "lstrip" => (S::Lstrip, 0, &[], Type::Str),
            "rstrip" => (S::Rstrip, 0, &[], Type::Str),
            "join" => (S::Join, 1, &[], Type::Str),
            "count" => (S::Count, 1, &[], Type::Int),
            "find" => (S::Find, 1, &[], Type::Int),
            "rfind" => (S::Rfind, 1, &[], Type::Int),
            "index" => (S::Index, 1, &[], Type::Int),
            "replace" => (S::Replace, 2, &["count"], Type::Str),
            "startswith" => (S::Startswith, 1, &[], Type::Bool),
            "endswith" => (S::Endswith, 1, &[], Type::Bool),
            "upper" => (S::Upper, 0, &[], Type::Str),
            "lower" => (S::Lower, 0, &[], Type::Str),
            "isdigit" => (S::Isdigit, 0, &[], Type::Bool),
            "isalpha" => (S::Isalpha, 0, &[], Type::Bool),
            "isupper" => (S::Isupper, 0, &[], Type::Bool),
            "islower" => (S::Islower, 0, &[], Type::Bool),
            "zfill" => (S::Zfill, 1, &[], Type::Str),
            "ljust" => (S::Ljust, 1, &[], Type::Str),
            "rjust" => (S::Rjust, 1, &[], Type::Str),
            "center" => (S::Center, 1, &[], Type::Str),
            _ => return self.method_unavailable(recv, call.name, call.span),
        };
        let slots = match Self::str_slots(call, m.params(), lo, kw_ok) {
            Ok(slots) => slots,
            Err(d) => return Outcome::Fail(d),
        };
        // join の引数は、要素の型を見るので、先頭が決まるまで待つ。
        if m == S::Join && matches!(self.store.resolve(&call.pos[0].0), Type::Var(_)) {
            return Outcome::Wait;
        }
        for (name, arg) in m.params().iter().zip(slots) {
            let Some(arg) = arg else { continue };
            let checked = if m == S::Join {
                self.join_arg(arg)
            } else if m.int_params().contains(name) {
                self.int_arg(call.name, arg)
            } else {
                self.elem_arg(&Type::Str, arg)
            };
            if let Err(d) = checked {
                return Outcome::Fail(d);
            }
        }
        Outcome::Done(ret, Impl::Op(OpImpl::Method(MethodCall::Str(m))))
    }

    /// 位置引数と名前つき引数を、`params` の並びの引数に割り当てる。`kw_ok` 以外の名前、多すぎる引数、
    /// 同じ引数への2回の値、省けない引数（先頭の lo 個）の不足は診断にする。
    fn str_slots<'a>(
        call: &MethodArgs<'a>,
        params: &[&str],
        lo: usize,
        kw_ok: &[&str],
    ) -> Result<Vec<Option<&'a (Type, Span)>>, Diagnostic> {
        if let Some((k, _)) = call.kw.iter().find(|(k, _)| !kw_ok.contains(k)) {
            return Err(Diagnostic::error(msg::unknown_kw(call.name, k), call.span));
        }
        let given = call.pos.len() + call.kw.len();
        if call.pos.len() > params.len() {
            let d = msg::arg_count(call.name, params.len(), given);
            return Err(Diagnostic::error(d, call.span));
        }
        let mut slots: Vec<Option<&(Type, Span)>> = vec![None; params.len()];
        for (slot, arg) in slots.iter_mut().zip(call.pos) {
            *slot = Some(arg);
        }
        for (k, arg) in &call.kw {
            // kw_ok は params の名前だけ。
            let i = params
                .iter()
                .position(|p| p == k)
                .expect("名前つき引数の名前");
            if slots[i].is_some() {
                let d = msg::syntax(&msg::detail_arg_twice(k));
                return Err(Diagnostic::error(d, call.span));
            }
            slots[i] = Some(arg);
        }
        let filled = slots[..lo].iter().flatten().count();
        if filled < lo {
            let d = msg::arg_count(call.name, lo, filled);
            return Err(Diagnostic::error(d, call.span));
        }
        Ok(slots)
    }

    /// `sep.join(x)` の x。要素が str の繰り返し（先頭は決まっている）。
    fn join_arg(&mut self, (t, span): &(Type, Span)) -> Result<(), Diagnostic> {
        let head = self.store.resolve(t);
        let Some(x) = self.elem_of_head(&head, *span) else {
            let shown = self.display(&head);
            return Err(Diagnostic::error(msg::not_iterable(&shown), *span));
        };
        self.elem_arg(&Type::Str, &(x, *span))
    }

    /// リストのメソッドの引数の型を確かめる（数は確かめた）。
    fn list_method_args(
        &mut self,
        m: ListMethod,
        call: &MethodArgs,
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
            // 要素（key の戻り値）を並べられるかは `Rule::Sortable` が確かめる。
            // 名前つき引数はすべて当てはめてから、最初の誤りを返す（reverse= の誤りで key の無名関数の
            // 引数の型を決めそこねない）。
            L::Sort => {
                let mut first = Ok(());
                for (k, arg) in &call.kw {
                    let r = match *k {
                        "key" => self.key_fn(elem, arg),
                        _ => self.bool_arg(arg),
                    };
                    if first.is_ok() {
                        first = r;
                    }
                }
                first
            }
            L::Reverse | L::Copy | L::Clear => Ok(()),
        }
    }

    /// `sort` の `key=`。要素の型を受け取る関数。合わなければ、関数の型の決まっていない部分を毒に
    /// する（無名関数の引数に unresolved を重ねない）。
    fn key_fn(&mut self, elem: &Type, (t, span): &(Type, Span)) -> Result<(), Diagnostic> {
        let shape = Type::Func(vec![elem.clone()], Box::new(self.store.fresh()));
        let Err(err) = self.store.unify(&shape, t, *span) else {
            return Ok(());
        };
        let d = self.mismatch_diag(&err.left, &err.right, *span, None);
        self.mark_poison(t);
        Err(d)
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
    pub(super) fn bool_arg(&mut self, (t, span): &(Type, Span)) -> Result<(), Diagnostic> {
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
