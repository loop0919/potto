//! 式の型。演算子と組み込み関数の規則もここに置く。

use super::class::{contains_class, op_method};
use super::iter::{GenPlace, unpacked_elems};
use super::{Access, Impl, IndexLit, Infer, Outcome, Rule, has_var};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::builtins::{Builtin, LibModule};
use crate::sema::checked::{ArithOp, BitOp, BuiltinCall, CmpImpl, OpImpl};
use crate::sema::format::{parse_format_spec, spec_fits};
use crate::sema::resolve::Ref;
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

/// 位置引数のほかに受け付ける書き方。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Allow {
    Plain,
    /// 最初の2つの位置引数（range の始まりと終わり）に `=` を付けられる。
    Inclusive,
    /// `*x` を書ける（print）。x は繰り返せること。
    Star,
}

/// 呼び出しの引数。位置引数（`=` 付きを含む）と名前つき引数。`*x` は入れない。
pub(super) struct CallArgs {
    pub(super) pos: Vec<(Type, Span)>,
    pub(super) kw: Vec<(String, Type, Span)>,
    /// 引数の書き方の診断（知らない名前・同じ名前を2回・置けない `=`）を出した。
    pub(super) bad: bool,
}

impl Infer<'_> {
    /// 式の型を決め、今のコードに記録する。
    pub(super) fn expr(&mut self, e: &Expr) -> Type {
        let t = self.expr_kind(e);
        self.record(e.id, e.span, t)
    }

    fn expr_kind(&mut self, e: &Expr) -> Type {
        match &e.kind {
            ExprKind::Int(v) => {
                if *v > i64::MAX as u128 {
                    self.error(msg::int_literal_too_big(), e.span);
                }
                Type::Int
            }
            ExprKind::Float(_) => Type::Float,
            ExprKind::Str(_) => Type::Str,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::None => Type::None,
            ExprKind::Name(_) => self.name(e),
            ExprKind::Unary(UnaryOp::Not, x) => {
                self.expr(x);
                self.put_op(e.id, OpImpl::Not);
                Type::Bool
            }
            ExprKind::Unary(op, x) => {
                let t = self.expr(x);
                self.rule(e.id, e.span, Rule::Unary(*op), vec![(t, x.span)])
            }
            ExprKind::Binary(op, a, b) => {
                let l = self.expr(a);
                let r = self.expr(b);
                let args = vec![(l, a.span), (r, b.span)];
                self.rule(e.id, e.span, Rule::Binary(*op), args)
            }
            ExprKind::And(a, b) => self.and_or(e, a, b, "and"),
            ExprKind::Or(a, b) => self.and_or(e, a, b, "or"),
            ExprKind::Compare(first, rest) => self.compare(e, first, rest),
            ExprKind::IfExpr { branches, orelse } => self.if_expr(branches, orelse),
            ExprKind::Call { func, args } => self.call(e, func, args),
            ExprKind::Subscript(base, index) => self.subscript(e, base, index),
            ExprKind::Tuple(xs) => self.tuple(xs),
            ExprKind::Attribute(base, attr) => self.field_read(e, base, attr),
            ExprKind::FString(parts) => self.fstring(parts),
            ExprKind::Lambda { params, body } => self.lambda(e, params, body),
            ExprKind::Slice { .. } => self.unsupported("スライス", e.span),
            ExprKind::List(xs) => self.list_literal(xs, e.span),
            ExprKind::Set(xs) => self.set_literal(xs, e.span),
            ExprKind::Dict(kvs) => self.dict_literal(kvs, e.span),
            ExprKind::ListComp { elt, gens } => self.list_comp(elt, gens),
            ExprKind::SetComp { elt, gens } => self.set_comp(elt, gens),
            ExprKind::DictComp { key, value, gens } => self.dict_comp(key, value, gens),
            ExprKind::GenExp { elt, gens } => self.genexp(e, elt, gens),
            ExprKind::Starred(_) => self.unsupported("* による展開", e.span),
            ExprKind::Error => self.poison(),
        }
    }

    /// 名前の参照がない（名前解決がエラーを出した）ときは毒にする。def と組み込み関数の名前は
    /// 関数の値（value.rs）。クラスの名前は、呼び出しと型注釈にだけ使える。
    fn name(&mut self, e: &Expr) -> Type {
        match self.res.refs.get(&e.id).copied() {
            None => self.poison(),
            Some(Ref::Class(_)) => self.unsupported("クラスを値として使うこと", e.span),
            Some(Ref::Var(v)) => {
                self.note_func_expr(e);
                self.var_type(v)
            }
            Some(Ref::Func(def)) => self.def_value(e, def),
            Some(Ref::Builtin(b)) => self.builtin_value(e, b),
            Some(Ref::Module(_)) => self.unsupported("このメソッド", e.span),
        }
    }

    /// `a.b.c` の根元の名前がモジュール（`sys` など）か。
    pub(super) fn root_module(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Attribute(base, _) => self.root_module(base),
            ExprKind::Name(_) => matches!(self.res.refs.get(&e.id), Some(Ref::Module(_))),
            _ => false,
        }
    }

    /// `a.b.c` の根元の名前が解決されていない（名前解決がエラーを出した）か。
    pub(super) fn root_unresolved(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Attribute(base, _) => self.root_unresolved(base),
            ExprKind::Name(_) => !self.res.refs.contains_key(&e.id),
            ExprKind::Error => true,
            _ => false,
        }
    }

    /// 両辺を同じ型に単一化し、その型にする。
    fn and_or(&mut self, e: &Expr, a: &Expr, b: &Expr, sym: &str) -> Type {
        let l = self.expr(a);
        let r = self.expr(b);
        if self.is_poisoned(&l) || self.is_poisoned(&r) {
            return self.poison();
        }
        if let Err(err) = self.store.unify(&l, &r, b.span) {
            let (x, y) = (self.display(&err.left), self.display(&err.right));
            self.error(msg::op_types(sym, &x, Some(&y)), e.span);
            return self.poison();
        }
        // 型が決まっていなければ、&& と || にできるかの判断だけを保留する。
        self.rule(e.id, e.span, Rule::AndOr, vec![(l.clone(), e.span)]);
        l
    }

    /// 比較の連鎖。段ごとに規則を当てはめる。結果はいつも bool。
    fn compare(&mut self, e: &Expr, first: &Expr, rest: &[(CmpOp, Expr)]) -> Type {
        let mut prev = (self.expr(first), first.span);
        let mut stages = Vec::new();
        for (op, x) in rest {
            if matches!(op, CmpOp::In | CmpOp::NotIn) {
                // in の右辺には、繰り返しの値をそのまま置ける。
                self.consume(x);
            }
            let t = (self.expr(x), x.span);
            stages.push((*op, prev, t.clone()));
            prev = t;
        }
        self.begin_compare(e.id, stages.len());
        for (i, (op, l, r)) in stages.into_iter().enumerate() {
            let span = l.1.to(r.1);
            let before = self.diags.len();
            self.rule(e.id, span, Rule::Stage(op, i), vec![l, r]);
            if self.diags.len() > before {
                // Python もここで止まる。`1 < "a" < 2` の "a" に診断を2つ出さない。
                break;
            }
        }
        Type::Bool
    }

    /// if 式。条件はどの型でもよく、枝の値を同じ型に単一化する。
    fn if_expr(&mut self, branches: &[(Expr, Expr)], orelse: &Expr) -> Type {
        let mut values = Vec::new();
        for (c, v) in branches {
            self.expr(c);
            values.push((self.expr(v), v.span));
        }
        values.push((self.expr(orelse), orelse.span));
        let mut first: Option<(Type, Span)> = None;
        let mut bad = false;
        for (t, span) in values {
            if self.is_poisoned(&t) {
                bad = true;
                continue;
            }
            let Some((f, fspan)) = &first else {
                first = Some((t, span));
                continue;
            };
            if let Err(err) = self.store.unify(f, &t, span) {
                let origin = Some(*fspan);
                self.mismatch(&err.left, &err.right, span, origin);
                bad = true;
            }
        }
        match first {
            Some((t, _)) if !bad => t,
            _ => self.poison(),
        }
    }

    fn tuple(&mut self, xs: &[Expr]) -> Type {
        if let Some(s) = xs.iter().find(|x| matches!(x.kind, ExprKind::Starred(_))) {
            return self.unsupported("* による展開", s.span);
        }
        Type::Tuple(xs.iter().map(|x| self.expr(x)).collect())
    }

    fn subscript(&mut self, e: &Expr, base: &Expr, index: &Expr) -> Type {
        let bt = self.expr(base);
        if let ExprKind::Slice { lo, hi, step } = &index.kind {
            // 書いた端だけを、対象の次に左から右へ並べる。
            let mut args = vec![(bt, base.span)];
            for part in [lo, hi, step].into_iter().flatten() {
                args.push((self.expr(part), part.span));
            }
            return self.rule(e.id, e.span, Rule::Slice(index.id), args);
        }
        let it = self.expr(index);
        let args = vec![(bt, base.span), (it, index.span)];
        let rule = Rule::Index(int_literal(index), Access::Read);
        self.rule(e.id, e.span, rule, args)
    }

    // ---- 呼び出し ----

    fn call(&mut self, e: &Expr, func: &Expr, args: &[Arg]) -> Type {
        match &func.kind {
            ExprKind::Name(name) => match self.res.refs.get(&func.id).copied() {
                // 名前解決がエラーを出した。引数もたどらない。
                None => self.poison(),
                Some(Ref::Class(stmt)) => self.construct(e, stmt, args),
                Some(Ref::Builtin(b)) => self.builtin_call(e, b, name, args),
                Some(Ref::Func(def)) => self.infer_user_call(e, func, def, args),
                Some(Ref::Module(_)) => self.unsupported("このメソッド", func.span),
                Some(Ref::Var(_)) => self.call_value(e, func, args),
            },
            ExprKind::Attribute(base, attr) => self.method_call(e, base, attr, args),
            _ => self.call_value(e, func, args),
        }
    }

    /// `sys.setrecursionlimit(n)` と `sys.exit(c)`。ほかは値のメソッド（method.rs）。
    fn method_call(&mut self, e: &Expr, base: &Expr, attr: &Ident, args: &[Arg]) -> Type {
        let is_sys = matches!(base.kind, ExprKind::Name(_))
            && self.res.refs.get(&base.id) == Some(&Ref::Module(LibModule::Sys));
        let (name, arity, op) = match attr.name.as_str() {
            "setrecursionlimit" if is_sys => (
                "sys.setrecursionlimit",
                (1, Some(1)),
                OpImpl::SysSetRecursionLimit,
            ),
            "exit" if is_sys => ("sys.exit", (0, Some(1)), OpImpl::SysExit),
            _ if self.root_unresolved(base) => return self.poison(),
            _ if self.is_class_name(base) => {
                self.skip_args(args);
                let span = base.span.to(attr.span);
                return self.unsupported("クラスの属性", span);
            }
            // `str.lower(s)` など。組み込み関数の名前の属性は、型のメソッドを値として取り出すこと。
            _ if matches!(base.kind, ExprKind::Name(_))
                && matches!(self.res.refs.get(&base.id), Some(Ref::Builtin(_))) =>
            {
                self.skip_args(args);
                let span = base.span.to(attr.span);
                return self.unsupported("メソッドを値として使うこと", span);
            }
            _ => return self.value_method_call(e, base, attr, args),
        };
        let Some(CallArgs { pos, .. }) = self.call_args(name, args, &[], Allow::Plain) else {
            return self.poison();
        };
        if !self.arity_ok(name, arity, pos.len(), e.span) {
            return self.poison();
        }
        for (t, span) in &pos {
            self.expect_arg(name, t, *span, &Type::Int);
        }
        self.put_op(e.id, op);
        Type::None
    }

    /// 診断を出した呼び出しの引数。中の誤りを見つけるためにたどり（引数の中で作るオブジェクトのクラスの
    /// `__init__` の引数の型も決まる）、型の決まっていない部分は毒にする。
    fn skip_args(&mut self, args: &[Arg]) {
        for a in args {
            let (Arg::Positional(x) | Arg::Inclusive(x) | Arg::Keyword(_, x) | Arg::Star(x)) = a;
            self.allow_func(x);
            let t = self.expr(x);
            self.mark_poison(&t);
        }
    }

    /// 呼び出しの引数をたどる。`kws` は受け付ける名前つき引数。`allow` が Star でないのに
    /// `*` があれば診断を出して None。
    pub(super) fn call_args(
        &mut self,
        fname: &str,
        args: &[Arg],
        kws: &[&str],
        allow: Allow,
    ) -> Option<CallArgs> {
        if allow != Allow::Star
            && let Some(Arg::Star(x)) = args.iter().find(|a| matches!(a, Arg::Star(_)))
        {
            self.error(msg::unsupported("* による展開"), x.span);
            return None;
        }
        let range = allow == Allow::Inclusive;
        let mut out = CallArgs {
            pos: Vec::new(),
            kw: Vec::new(),
            bad: false,
        };
        for a in args {
            match a {
                Arg::Positional(x) => out.pos.push((self.expr(x), x.span)),
                Arg::Inclusive(x) => {
                    if !(range && out.pos.len() < 2) {
                        self.error(msg::inclusive_misplaced(), x.span);
                        out.bad = true;
                    }
                    out.pos.push((self.expr(x), x.span));
                }
                Arg::Keyword(k, x) => {
                    // 受け付けない引数の値も、中の誤りを見つけるためにたどる。
                    let t = self.expr(x);
                    if !kws.contains(&k.name.as_str()) {
                        self.error(msg::unknown_kw(fname, &k.name), k.span);
                        out.bad = true;
                    } else if out.kw.iter().any(|(n, _, _)| *n == k.name) {
                        self.error(msg::syntax(&msg::detail_repeated_kw(&k.name)), k.span);
                        out.bad = true;
                    } else {
                        out.kw.push((k.name.clone(), t, x.span));
                    }
                }
                Arg::Star(x) => {
                    self.consume(x);
                    // `print(*(f(x) for x in a))` のジェネレータ式も置ける（生成するコードは、表示の前にリストに
                    // 集める。codegen/iter.rs の `print_star`）。
                    self.gen_place(x, GenPlace::Argument);
                    let t = self.expr(x);
                    let elem = self.elem_of(&t, x.span);
                    // `*x` を書けるのは print だけ。要素を表示する。
                    self.note_print(&elem, x.span);
                }
            }
        }
        Some(out)
    }

    /// 位置引数の数が範囲に入っているか。入っていなければ arg_count を出す。
    pub(super) fn arity_ok(
        &mut self,
        fname: &str,
        (lo, hi): (usize, Option<usize>),
        n: usize,
        span: Span,
    ) -> bool {
        let expected = match hi {
            _ if n < lo => lo,
            Some(h) if n > h => h,
            _ => return true,
        };
        self.error(msg::arg_count(fname, expected, n), span);
        false
    }

    /// 引数が `want`（int なら bool も可）であること。決まっていなければ `want` にする。
    /// 違えば `{fname} は {型} に使えません` を出して false。
    pub(super) fn expect_arg(&mut self, fname: &str, t: &Type, span: Span, want: &Type) -> bool {
        if self.is_poisoned(t) {
            return true;
        }
        let head = self.store.resolve(t);
        let ok = match &head {
            Type::Var(_) => self.store.unify(t, want, span).is_ok(),
            Type::Bool if *want == Type::Int => true,
            h => h == want,
        };
        if !ok {
            let shown = self.display(&head);
            self.error(msg::op_types(fname, &shown, None), span);
        }
        ok
    }

    fn builtin_call(&mut self, e: &Expr, b: Builtin, name: &str, args: &[Arg]) -> Type {
        // for の反復対象の range は stmt.rs が扱う。ほかの場所の range と、引数に range(...) を直接
        // 書いた reversed は iter.rs。
        if b == Builtin::Range {
            return self.range_value(e, args);
        }
        if b == Builtin::Reversed
            && let [Arg::Positional(x)] = args
            && let Some(range) = self.range_call(x)
        {
            return self.reversed_range(e, x, range);
        }
        let kws: &[&str] = match b {
            Builtin::Print => &["sep", "end", "flush"],
            Builtin::Int => &["base"],
            Builtin::Sorted => &["key", "reverse"],
            Builtin::Min | Builtin::Max => &["key"],
            Builtin::Enumerate => &["start"],
            _ => &[],
        };
        // ジェネレータ式を置ける引数：繰り返しを受け取る関数の、繰り返すもの（iter.rs）。
        self.gen_args(b, args);
        // 関数の値を置ける引数：map・filter の最初の引数と、key=。
        for (i, a) in args.iter().enumerate() {
            match a {
                Arg::Positional(x) if i == 0 && matches!(b, Builtin::Map | Builtin::Filter) => {
                    self.allow_func(x);
                }
                Arg::Keyword(k, x) if k.name == "key" && kws.contains(&"key") => self.allow_func(x),
                _ => {}
            }
        }
        let allow = if b == Builtin::Print {
            Allow::Star
        } else {
            Allow::Plain
        };
        let Some(CallArgs { pos, kw, .. }) = self.call_args(name, args, kws, allow) else {
            return self.poison();
        };
        if !self.arity_ok(name, b.arity(), pos.len(), e.span) {
            // 引数の型を決められないので、決まっていない部分を毒にする（無名関数の引数などに
            // unresolved を重ねない）。
            for (t, _) in &pos {
                self.mark_poison(t);
            }
            for (_, t, _) in &kw {
                self.mark_poison(t);
            }
            return self.poison();
        }
        let (call, t) = match b {
            Builtin::Print => {
                for (t, span) in &pos {
                    self.note_print(t, *span);
                }
                for (k, t, span) in &kw {
                    // flush= は型だけを確かめる（入力を読む前と終わりに必ず出力を流す）。
                    let want = if k == "flush" { Type::Bool } else { Type::Str };
                    self.expect_kw(t, *span, &want);
                }
                (BuiltinCall::Print, Type::None)
            }
            Builtin::Input => (BuiltinCall::Input, Type::Str),
            Builtin::List
            | Builtin::Tuple
            | Builtin::Set
            | Builtin::Dict
            | Builtin::Sorted
            | Builtin::Sum
            | Builtin::Any
            | Builtin::All
            | Builtin::Enumerate
            | Builtin::Zip
            | Builtin::Reversed
            | Builtin::Map
            | Builtin::Filter => return self.iter_builtin(e, b, args, &pos, &kw),
            Builtin::Min | Builtin::Max if pos.len() == 1 => {
                return self.iter_builtin(e, b, args, &pos, &kw);
            }
            Builtin::Str => {
                if let Some((t, span)) = pos.first() {
                    self.note_print(t, *span);
                }
                (BuiltinCall::StrOf, Type::Str)
            }
            Builtin::Bool => (BuiltinCall::BoolOf, Type::Bool),
            Builtin::Ord => {
                self.expect_arg(name, &pos[0].0, pos[0].1, &Type::Str);
                (BuiltinCall::Ord, Type::Int)
            }
            Builtin::Chr => {
                self.expect_arg(name, &pos[0].0, pos[0].1, &Type::Int);
                (BuiltinCall::Chr, Type::Str)
            }
            Builtin::Bin => {
                self.expect_arg(name, &pos[0].0, pos[0].1, &Type::Int);
                (BuiltinCall::Bin, Type::Str)
            }
            Builtin::Exit => {
                if let Some((t, span)) = pos.first() {
                    self.expect_arg(name, t, *span, &Type::Int);
                }
                (BuiltinCall::Exit, Type::None)
            }
            Builtin::Int if !kw.is_empty() => {
                // int(s, base=b)。位置引数でも base を渡していれば、引数が多すぎる。
                if pos.len() == 2 {
                    self.error(msg::arg_count(name, 2, 3), e.span);
                    return self.poison();
                }
                let base = (kw[0].1.clone(), kw[0].2);
                self.int_with_base(e, &[pos[0].clone(), base]);
                (BuiltinCall::IntFromStrBase, Type::Int)
            }
            Builtin::Int if pos.len() == 2 => {
                self.int_with_base(e, &pos);
                (BuiltinCall::IntFromStrBase, Type::Int)
            }
            Builtin::Min | Builtin::Max => return self.min_max(e, b, pos, kw.first()),
            Builtin::Int
            | Builtin::Float
            | Builtin::Abs
            | Builtin::Len
            | Builtin::Pow
            | Builtin::Divmod => return self.rule(e.id, e.span, Rule::Call(b), pos),
            Builtin::Range => unreachable!("上で扱った"),
        };
        self.put_op(e.id, OpImpl::Builtin(call));
        t
    }

    /// print の `sep=`・`end=` は str、`flush=` は bool。
    fn expect_kw(&mut self, t: &Type, span: Span, want: &Type) {
        if self.is_poisoned(t) {
            return;
        }
        if let Err(err) = self.store.unify(want, t, span) {
            self.mismatch(&err.left, &err.right, span, None);
        }
    }

    /// `int(s, base)`。s は str、base は int。
    fn int_with_base(&mut self, e: &Expr, pos: &[(Type, Span)]) {
        let (s, base) = (&pos[0], &pos[1]);
        if self.is_poisoned(&s.0) || self.is_poisoned(&base.0) {
            return;
        }
        let mut ok = true;
        for ((t, span), want) in [(s, Type::Str), (base, Type::Int)] {
            ok &= match self.store.resolve(t) {
                Type::Var(_) => self.store.unify(t, &want, *span).is_ok(),
                Type::Bool => want == Type::Int,
                h => h == want,
            };
        }
        if !ok {
            let (a, b) = (self.display(&s.0), self.display(&base.0));
            self.error(msg::op_types("int", &a, Some(&b)), e.span);
        }
    }

    /// 値を2つ以上並べた min と max。引数はすべて同じ型（int と float の混在は mixed_minmax）。
    /// `key=` があれば、値を並べられなくてよい（並べるのは key の戻り値）。
    fn min_max(
        &mut self,
        e: &Expr,
        b: Builtin,
        pos: Vec<(Type, Span)>,
        key: Option<&(String, Type, Span)>,
    ) -> Type {
        let key = key.map(|(_, t, span)| (t.clone(), *span));
        let fail = |inf: &mut Self| {
            if let Some((k, _)) = &key {
                inf.mark_poison(k);
            }
            inf.poison()
        };
        if pos.iter().any(|(t, _)| self.is_poisoned(t)) {
            return fail(self);
        }
        let first = pos[0].clone();
        for (t, span) in &pos[1..] {
            let (x, y) = (self.store.resolve(&first.0), self.store.resolve(t));
            if matches!(
                (&x, &y),
                (Type::Int, Type::Float) | (Type::Float, Type::Int)
            ) {
                self.error(msg::mixed_minmax(), *span);
                return fail(self);
            }
            if let Err(err) = self.store.unify(&first.0, t, *span) {
                let (l, r) = (self.display(&err.left), self.display(&err.right));
                self.error(msg::op_types(b.name(), &l, Some(&r)), e.span);
                return fail(self);
            }
        }
        let Some(key) = key else {
            return self.rule(e.id, e.span, Rule::Call(b), vec![first]);
        };
        self.key_arg(b, &first.0, &key);
        let c = if b == Builtin::Min {
            BuiltinCall::Min
        } else {
            BuiltinCall::Max
        };
        self.put_op(e.id, OpImpl::Builtin(c));
        first.0
    }

    /// f 文字列。書式のない部分（と空の書式）は `str(x)` と同じで、どの型でもよい。書式のある部分は
    /// `Rule::Format` で、式の型に使えるかを確かめる。関数の値と繰り返しの値は、置き場所の検査が拒む。
    fn fstring(&mut self, parts: &[FStringPart]) -> Type {
        for p in parts {
            if let FStringPart::Expr { expr, spec } = p {
                let t = self.expr(expr);
                if let Some(spec) = spec.as_deref().filter(|s| !s.is_empty()) {
                    let rule = Rule::Format(spec.to_string());
                    self.rule_at(None, expr.span, rule, vec![(t, expr.span)]);
                } else {
                    self.note_print(&t, expr.span);
                }
            }
        }
        Type::Str
    }

    // ---- 規則 ----

    /// 規則を当てはめる。引数の型の先頭がまだ変数なら Wait（`ready` の例外と、メソッドの呼び出しは、
    /// その規則が決める）。
    pub(super) fn apply(&mut self, rule: &Rule, args: &[(Type, Span)], span: Span) -> Outcome {
        // 引数の型の先頭がまだ変数でも当てはめる（待つかはメソッドの規則が決める）。
        match rule {
            Rule::Method { name, kws, ids } => {
                return self.method_rule((name, kws, ids), args, span);
            }
            // フィールドは、受け手の先頭が決まれば当てはめる（値の型は決まっていなくてよい）。
            Rule::Attr(name) => return self.attr_rule(name, args, span),
            Rule::SetAttr(name) => return self.set_attr_rule(name, args, span),
            // 左がクラスの `+`・`-`・`*` は、右が決まっていなくても当てはめる（右はメソッドの other の型になる）。
            Rule::Binary(op) | Rule::AugAssign(op) => {
                if let Type::Class(c) = self.store.resolve(&args[0].0)
                    && let Some(name) = op_method(*op)
                {
                    return self.class_binary(c, (*op, name), args, span);
                }
            }
            _ => {}
        }
        let heads: Vec<Type> = args.iter().map(|(t, _)| self.store.resolve(t)).collect();
        if !ready(rule, &heads) {
            return Outcome::Wait;
        }
        match rule {
            Rule::Unary(op) => match unary_rule(*op, &heads[0]) {
                Some((t, o)) => Outcome::Done(t, Impl::Op(o)),
                None => self.fail_op(unary_symbol(*op), &heads[0], None, span),
            },
            Rule::Binary(op) => self.binary_outcome(*op, &heads[0], &heads[1], span),
            Rule::AugAssign(op) => self.aug_rule(*op, args, &heads, span),
            Rule::Elem => self.elem_rule(args, &heads),
            Rule::Stage(op, i) => match self.stage_rule(*op, &heads[0], &heads[1], span) {
                Some(Some(c)) => Outcome::Done(Type::Bool, Impl::Stage(*i, c)),
                Some(None) => Outcome::Wait,
                None => self.fail_cmp(*op, &heads[0], &heads[1], span),
            },
            Rule::AndOr => {
                let bool_only = heads[0] == Type::Bool;
                Outcome::Done(heads[0].clone(), Impl::Op(OpImpl::AndOr { bool_only }))
            }
            Rule::Index(lit, access) => self.index_rule(*lit, *access, args, &heads, span),
            Rule::Slice(id) => self.slice_rule(*id, &heads, span),
            Rule::Call(b) => self.builtin_rule(*b, &heads, span),
            Rule::Sortable => self.sortable_rule(&heads, span),
            Rule::BuiltinRef(b) => self.builtin_ref_rule(*b, &heads[0], span),
            Rule::Orderable(b) => self.orderable_rule(*b, args, &heads[0], span),
            Rule::Hashable => self.hashable_rule(&args[0].0, span),
            Rule::Format(spec) => self.format_rule(spec, &args[0].0, span),
            // 合わない型（要素数の違うタプルも）はそのまま返し、結果のタプルとの単一化で診断を出す。
            Rule::Unpack(n) => {
                let t = unpacked_elems(&heads[0], *n).map_or_else(|| heads[0].clone(), Type::Tuple);
                Outcome::Done(t, Impl::None)
            }
            Rule::Method { .. } | Rule::Attr(_) | Rule::SetAttr(_) => {
                unreachable!("上で当てはめた")
            }
        }
    }

    /// `Rule::Format`。t の型がすべて決まってから、書式を読んで型に使えるかを確かめる。
    fn format_rule(&self, spec: &str, t: &Type, span: Span) -> Outcome {
        let z = self.store.zonk(t);
        if has_var(&z) {
            return Outcome::Wait;
        }
        if parse_format_spec(spec).is_some_and(|s| spec_fits(&s, &z)) {
            return Outcome::Done(Type::Str, Impl::None);
        }
        let message = msg::bad_format_spec(spec, &self.display(&z));
        Outcome::Fail(Diagnostic::error(message, span))
    }

    /// 大小を比べられる型（int・float・bool・str、`__lt__` を書いたクラスと、それらのタプル・リスト・
    /// 可変長タプル）。決まっていない部分は通す（呼ぶ側が、決まるまで待つ）。
    pub(super) fn orderable(&self, t: &Type) -> bool {
        match t {
            Type::None | Type::Dict(..) | Type::Set(_) | Type::Func(..) | Type::Iter(_) => false,
            Type::Class(c) => self.has_special(*c, "__lt__"),
            Type::Tuple(items) => items.iter().all(|t| self.orderable(t)),
            Type::List(t) | Type::VarTuple(t) => self.orderable(t),
            Type::Var(_) | Type::Int | Type::Float | Type::Bool | Type::Str => true,
        }
    }

    /// 二項演算子（`Rule::Binary`）。l と r は先頭が決まった型。
    pub(super) fn binary_outcome(&mut self, op: BinOp, l: &Type, r: &Type, span: Span) -> Outcome {
        if let Some(out) = self.list_binary(op, l, r, span) {
            return out;
        }
        if let Some(out) = self.set_binary(op, l, r, span) {
            return out;
        }
        match binary_rule(op, l, r) {
            Some((t, o)) => Outcome::Done(t, Impl::Op(o)),
            None => self.fail_op(op.symbol(), l, Some(r), span),
        }
    }

    pub(super) fn fail_op(&self, op: &str, l: &Type, r: Option<&Type>, span: Span) -> Outcome {
        let l = self.display(l);
        let r = r.map(|r| self.display(r));
        Outcome::Fail(Diagnostic::error(msg::op_types(op, &l, r.as_deref()), span))
    }

    /// 比較の1段に使えない型。クラスに関わる誤りにはヒントを付ける（class.rs の `cmp_help`）。
    fn fail_cmp(&self, op: CmpOp, l: &Type, r: &Type, span: Span) -> Outcome {
        if matches!(op, CmpOp::Is | CmpOp::IsNot) && (*l == Type::None || *r == Type::None) {
            let d = Diagnostic::error(msg::unsupported("is None"), span);
            return Outcome::Fail(d.help(msg::none_value_help()));
        }
        let (x, y) = (self.display(l), self.display(r));
        let mut d = Diagnostic::error(msg::op_types(cmp_symbol(op), &x, Some(&y)), span);
        if let Some(h) = self.cmp_help(op, l, r) {
            d = d.help(h);
        }
        Outcome::Fail(d)
    }

    /// 比較の1段。使えなければ None、まだ決められなければ Some(None)。tuple・リスト・可変長タプル・辞書・
    /// 集合同士は要素の型を単一化する。`in` の左辺は右辺の要素の型（決まった長さのタプルなら、どの要素の型と
    /// も）と単一化する。同じクラスどうしは `==`・`!=`・`is`・`is not` と、`__lt__` を書いたクラスの `<`・`>`
    /// （判断6・7）。
    fn stage_rule(&mut self, op: CmpOp, l: &Type, r: &Type, span: Span) -> Option<Option<CmpImpl>> {
        let done = |c: CmpImpl| Some(Some(c));
        if matches!(op, CmpOp::Is | CmpOp::IsNot) {
            // `x is None` は Task 7。
            return match (l, r) {
                (Type::Class(a), Type::Class(b)) if a == b => done(CmpImpl::Is),
                _ => None,
            };
        }
        if matches!(op, CmpOp::In | CmpOp::NotIn) {
            let negate = op == CmpOp::NotIn;
            let elems: Vec<Type> = match r {
                Type::Str => return (*l == Type::Str).then_some(Some(CmpImpl::StrIn { negate })),
                Type::List(e) | Type::VarTuple(e) | Type::Set(e) | Type::Iter(e) => {
                    vec![(**e).clone()]
                }
                Type::Dict(k, _) => vec![(**k).clone()],
                Type::Tuple(items) => items.clone(),
                _ => return None,
            };
            for e in &elems {
                self.store.unify(l, e, span).ok()?;
            }
            return done(CmpImpl::In { negate });
        }
        if let (Some(a), Some(b)) = (num(l), num(r)) {
            return done(if a == Num::Float || b == Num::Float {
                CmpImpl::Float
            } else if a == Num::Bool && b == Num::Bool {
                CmpImpl::Bool
            } else {
                CmpImpl::Int
            });
        }
        let eq = matches!(op, CmpOp::Eq | CmpOp::Ne);
        match (l, r) {
            (Type::Str, Type::Str) => done(CmpImpl::Str),
            (Type::None, Type::None) if eq => done(CmpImpl::None),
            (Type::Class(a), Type::Class(b)) if a == b => {
                let lt = matches!(op, CmpOp::Lt | CmpOp::Gt) && self.has_special(*a, "__lt__");
                (eq || lt).then_some(Some(CmpImpl::Object))
            }
            (Type::Tuple(_), Type::Tuple(_)) => self.seq_stage(op, l, r, span, CmpImpl::Tuple),
            (Type::List(_), Type::List(_)) | (Type::VarTuple(_), Type::VarTuple(_)) => {
                self.seq_stage(op, l, r, span, CmpImpl::Seq)
            }
            (Type::Dict(..), Type::Dict(..)) | (Type::Set(_), Type::Set(_)) if eq => {
                self.store.unify(l, r, span).ok()?;
                done(CmpImpl::Unordered)
            }
            _ => None,
        }
    }

    /// タプル・リスト・可変長タプルどうしの比較の1段（`stage_rule`）。要素の型を単一化する。大小の比べは、
    /// 要素の型がすべて決まるまで待つ（後で決まる要素が、`__lt__` のないクラスかもしれない）。`<=` と `>=` は、
    /// クラスを含むものに使えない（Python は、== でない最初の要素の `__le__` がなければ TypeError）。
    fn seq_stage(
        &mut self,
        op: CmpOp,
        l: &Type,
        r: &Type,
        span: Span,
        imp: CmpImpl,
    ) -> Option<Option<CmpImpl>> {
        self.store.unify(l, r, span).ok()?;
        if matches!(op, CmpOp::Eq | CmpOp::Ne) {
            return Some(Some(imp));
        }
        let z = self.store.zonk(l);
        if has_var(&z) {
            return Some(None);
        }
        let le = matches!(op, CmpOp::Le | CmpOp::Ge);
        (self.orderable(&z) && !(le && contains_class(&z))).then_some(Some(imp))
    }

    /// 添字。代入の左辺（`Access::Store`）は str とタプルにできない。`del`（`Access::Del`）は
    /// リストと辞書だけ。辞書の添字はキーの型と単一化する（添字の型が決まっていなくてよい）。
    fn index_rule(
        &mut self,
        lit: IndexLit,
        access: Access,
        args: &[(Type, Span)],
        heads: &[Type],
        span: Span,
    ) -> Outcome {
        let (base, index) = (&heads[0], &heads[1]);
        let immutable = matches!(base, Type::Str | Type::Tuple(_) | Type::VarTuple(_));
        if access == Access::Store && immutable {
            let d = Diagnostic::error(msg::immutable_item(&self.display(base)), span);
            return Outcome::Fail(d);
        }
        if access == Access::Del && !matches!(base, Type::List(_) | Type::Dict(..)) {
            return Outcome::Fail(Diagnostic::error(msg::unsupported("この del"), span));
        }
        match base {
            Type::Dict(k, v) => match self.store.unify(k, &args[1].0, args[1].1) {
                Ok(()) => Outcome::Done((**v).clone(), Impl::Op(OpImpl::DictIndex)),
                Err(_) => self.fail_op("[]", base, Some(index), span),
            },
            Type::List(t) if int_like(index) => {
                Outcome::Done((**t).clone(), Impl::Op(OpImpl::ListIndex))
            }
            Type::VarTuple(t) if int_like(index) => {
                Outcome::Done((**t).clone(), Impl::Op(OpImpl::VarTupleIndex))
            }
            Type::List(_) | Type::VarTuple(_) => self.fail_op("[]", base, Some(index), span),
            Type::Str if int_like(index) => Outcome::Done(Type::Str, Impl::Op(OpImpl::StrIndex)),
            Type::Str => self.fail_op("[]", base, Some(index), span),
            Type::Tuple(items) => match lit {
                IndexLit::Int(k) => {
                    let n = items.len() as i64;
                    let i = if k < 0 { k + n } else { k };
                    if (0..n).contains(&i) {
                        let op = OpImpl::TupleIndex(i as usize);
                        Outcome::Done(items[i as usize].clone(), Impl::Op(op))
                    } else {
                        let d = Diagnostic::error(msg::tuple_index(k, items.len()), args[1].1);
                        Outcome::Fail(d)
                    }
                }
                IndexLit::TooBig => Outcome::Silent,
                IndexLit::NotLiteral => {
                    Outcome::Fail(Diagnostic::error(msg::unsupported("この添字"), span))
                }
            },
            _ => self.fail_op("[]", base, None, span),
        }
    }

    /// スライス `base[lo:hi:step]`。リスト・str・可変長タプルは同じ型の新しい値になる。端（と step）は
    /// int か bool。決まった長さのタプルは、型が端ごとに変わるので使えない。
    fn slice_rule(&mut self, id: NodeId, heads: &[Type], span: Span) -> Outcome {
        let base = &heads[0];
        if let Some(bad) = heads[1..].iter().find(|t| !int_like(t)) {
            return self.fail_op("[]", base, Some(bad), span);
        }
        match base {
            Type::List(_) | Type::Str | Type::VarTuple(_) => {
                Outcome::Done(base.clone(), Impl::Op(OpImpl::Slice(id)))
            }
            Type::Tuple(_) => Outcome::Fail(Diagnostic::error(msg::unsupported("この添字"), span)),
            _ => self.fail_op("[]", base, None, span),
        }
    }

    /// 引数の型で中身を選ぶ組み込み関数。
    pub(super) fn builtin_rule(&mut self, b: Builtin, heads: &[Type], span: Span) -> Outcome {
        use BuiltinCall as C;
        let done = |t: Type, c: C| Outcome::Done(t, Impl::Op(OpImpl::Builtin(c)));
        let a = &heads[0];
        match b {
            Builtin::Int => match a {
                Type::Str => done(Type::Int, C::IntFromStr),
                Type::Float => done(Type::Int, C::IntFromFloat),
                Type::Int | Type::Bool => done(Type::Int, C::IntFromInt),
                _ => self.fail_op(b.name(), a, None, span),
            },
            Builtin::Float => match a {
                Type::Str => done(Type::Float, C::FloatFromStr),
                t if num(t).is_some() => done(Type::Float, C::FloatFromNum),
                _ => self.fail_op(b.name(), a, None, span),
            },
            Builtin::Abs => match a {
                Type::Float => done(Type::Float, C::AbsFloat),
                t if int_like(t) => done(Type::Int, C::AbsInt),
                _ => self.fail_op(b.name(), a, None, span),
            },
            Builtin::Len => match a {
                Type::Str => done(Type::Int, C::LenStr),
                Type::Tuple(_) => done(Type::Int, C::LenTuple),
                Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::VarTuple(_) => {
                    done(Type::Int, C::Len)
                }
                _ => self.fail_op(b.name(), a, None, span),
            },
            Builtin::Pow if heads.len() == 3 => match heads.iter().find(|t| !int_like(t)) {
                None => done(Type::Int, C::PowMod),
                Some(bad) => self.fail_op(b.name(), bad, None, span),
            },
            Builtin::Pow => match binary_rule(BinOp::Pow, a, &heads[1]) {
                Some((t, OpImpl::IntPow)) => done(t, C::PowInt),
                Some((t, _)) => done(t, C::PowFloat),
                None => self.fail_op(b.name(), a, Some(&heads[1]), span),
            },
            Builtin::Divmod => match (num(a), num(&heads[1])) {
                (Some(x), Some(y)) if x == Num::Float || y == Num::Float => {
                    done(Type::Tuple(vec![Type::Float; 2]), C::DivmodFloat)
                }
                (Some(_), Some(_)) => done(Type::Tuple(vec![Type::Int; 2]), C::DivmodInt),
                _ => self.fail_op(b.name(), a, Some(&heads[1]), span),
            },
            Builtin::Min | Builtin::Max => {
                let z = self.store.zonk(a);
                if has_var(&z) {
                    // 後で決まる要素が、`__lt__` のないクラスかもしれない。
                    Outcome::Wait
                } else if self.orderable(&z) {
                    let c = if b == Builtin::Min { C::Min } else { C::Max };
                    done(a.clone(), c)
                } else {
                    self.fail_order(b.name(), a, &z, span)
                }
            }
            // 引数は繰り返すものと要素の型。bool は int として足す。
            Builtin::Sum => match &heads[1] {
                Type::Int | Type::Bool => Outcome::Done(Type::Int, Impl::None),
                Type::Float => Outcome::Done(Type::Float, Impl::None),
                _ => self.fail_op(b.name(), a, None, span),
            },
            Builtin::Reversed => match a {
                Type::List(t) | Type::VarTuple(t) => {
                    Outcome::Done(Type::iter((**t).clone()), Impl::None)
                }
                Type::Str => Outcome::Done(Type::iter(Type::Str), Impl::None),
                _ => self.fail_op(b.name(), a, None, span),
            },
            Builtin::Dict => self.dict_rule(a, &heads[1], span),
            _ => Outcome::Silent,
        }
    }
}

/// 規則を当てはめられるか。ふつうは引数の型の先頭がすべて決まってから。辞書の添字は対象が、
/// `in` は右辺のコンテナか繰り返しが決まれば当てはめる（添字と左辺は、キーと要素の型と単一化する
/// ので、決まっていなくてよい。既定の型を入れるより先に決まる）。
fn ready(rule: &Rule, heads: &[Type]) -> bool {
    match rule {
        Rule::Index(..) if matches!(heads[0], Type::Dict(..)) => true,
        Rule::Stage(CmpOp::In | CmpOp::NotIn, _)
            if matches!(
                heads[1],
                Type::List(_)
                    | Type::VarTuple(_)
                    | Type::Tuple(_)
                    | Type::Dict(..)
                    | Type::Set(_)
                    | Type::Iter(_)
            ) =>
        {
            true
        }
        _ => !heads.iter().any(|t| matches!(t, Type::Var(_))),
    }
}

/// 数としての型。bool は int として計算する。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Num {
    Int,
    Bool,
    Float,
}

fn num(t: &Type) -> Option<Num> {
    match t {
        Type::Int => Some(Num::Int),
        Type::Bool => Some(Num::Bool),
        Type::Float => Some(Num::Float),
        _ => None,
    }
}

pub(super) fn int_like(t: &Type) -> bool {
    matches!(t, Type::Int | Type::Bool)
}

/// 添字に書いた整数リテラル（負も可）。
pub(super) fn int_literal(e: &Expr) -> IndexLit {
    let (neg, x) = match &e.kind {
        ExprKind::Unary(UnaryOp::Neg, x) => (true, &**x),
        _ => (false, e),
    };
    match x.kind {
        ExprKind::Int(v) if v > i64::MAX as u128 => IndexLit::TooBig,
        ExprKind::Int(v) if neg => IndexLit::Int(-(v as i64)),
        ExprKind::Int(v) => IndexLit::Int(v as i64),
        _ => IndexLit::NotLiteral,
    }
}

fn unary_symbol(op: UnaryOp) -> &'static str {
    match op {
        UnaryOp::Neg => "-",
        UnaryOp::Pos => "+",
        UnaryOp::Invert => "~",
        UnaryOp::Not => "not",
    }
}

/// 診断に使う比較演算子（`CmpOp::symbol` は構文木の表示用で `not-in` になる）。
fn cmp_symbol(op: CmpOp) -> &'static str {
    match op {
        CmpOp::NotIn => "not in",
        CmpOp::IsNot => "is not",
        _ => op.symbol(),
    }
}

/// 単項演算子の規則。t は先頭が決まった型。
fn unary_rule(op: UnaryOp, t: &Type) -> Option<(Type, OpImpl)> {
    let float = num(t)? == Num::Float;
    Some(match op {
        UnaryOp::Neg if float => (Type::Float, OpImpl::FloatNeg),
        UnaryOp::Neg => (Type::Int, OpImpl::IntNeg),
        UnaryOp::Pos if float => (Type::Float, OpImpl::FloatPos),
        UnaryOp::Pos => (Type::Int, OpImpl::IntPos),
        UnaryOp::Invert if float => return None,
        UnaryOp::Invert => (Type::Int, OpImpl::IntInvert),
        UnaryOp::Not => (Type::Bool, OpImpl::Not),
    })
}

fn arith(op: BinOp) -> Option<ArithOp> {
    Some(match op {
        BinOp::Add => ArithOp::Add,
        BinOp::Sub => ArithOp::Sub,
        BinOp::Mul => ArithOp::Mul,
        BinOp::Div => ArithOp::Div,
        BinOp::FloorDiv => ArithOp::FloorDiv,
        BinOp::Mod => ArithOp::Mod,
        _ => return None,
    })
}

fn bit(op: BinOp) -> Option<BitOp> {
    Some(match op {
        BinOp::BitAnd => BitOp::And,
        BinOp::BitOr => BitOp::Or,
        BinOp::BitXor => BitOp::Xor,
        BinOp::LShift => BitOp::LShift,
        BinOp::RShift => BitOp::RShift,
        _ => return None,
    })
}

/// 二項演算子の規則。l と r は先頭が決まった型。
fn binary_rule(op: BinOp, l: &Type, r: &Type) -> Option<(Type, OpImpl)> {
    if let (Some(x), Some(y)) = (num(l), num(r)) {
        let float = x == Num::Float || y == Num::Float;
        if op == BinOp::Div {
            return Some((Type::Float, OpImpl::FloatArith(ArithOp::Div)));
        }
        if op == BinOp::Pow {
            return Some(if float {
                (Type::Float, OpImpl::FloatPow)
            } else {
                (Type::Int, OpImpl::IntPow)
            });
        }
        if let Some(a) = arith(op) {
            return Some(if float {
                (Type::Float, OpImpl::FloatArith(a))
            } else {
                (Type::Int, OpImpl::IntArith(a))
            });
        }
        let b = bit(op)?;
        if float {
            return None;
        }
        let logical = matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor);
        if logical && x == Num::Bool && y == Num::Bool {
            return Some((Type::Bool, OpImpl::BoolBit(b)));
        }
        return Some((Type::Int, OpImpl::IntBit(b)));
    }
    match (op, l, r) {
        (BinOp::Add, Type::Str, Type::Str) => Some((Type::Str, OpImpl::StrConcat)),
        (BinOp::Add, Type::Tuple(xs), Type::Tuple(ys)) => {
            let items = xs.iter().chain(ys).cloned().collect();
            Some((Type::Tuple(items), OpImpl::TupleConcat))
        }
        (BinOp::Mul, Type::Str, t) if int_like(t) => {
            Some((Type::Str, OpImpl::StrRepeat { str_on_left: true }))
        }
        (BinOp::Mul, t, Type::Str) if int_like(t) => {
            Some((Type::Str, OpImpl::StrRepeat { str_on_left: false }))
        }
        _ => None,
    }
}
