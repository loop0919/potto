//! 文の型。代入、型注釈、`input:`、`for`、`del`。

use super::expr::{Allow, CallArgs};
use super::iter::{GenPlace, unpacked_elems};
use super::none::NoneTaint;
use super::{Infer, Rule};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::builtins::Builtin;
use crate::sema::resolve::{Ref, VarId};
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

impl Infer<'_> {
    pub(super) fn stmts(&mut self, ss: &[Stmt]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Expr(e) => {
                self.expr(e);
            }
            StmtKind::Assign { targets, value } => {
                if targets
                    .iter()
                    .all(|t| matches!(t.kind, ExprKind::Tuple(_) | ExprKind::List(_)))
                {
                    // 分解の右辺には、繰り返しの値をそのまま置ける。
                    self.consume(value);
                }
                if targets.iter().all(|t| matches!(t.kind, ExprKind::Name(_))) {
                    // 名前だけを左辺にした代入の右辺には、関数の値を置ける（value.rs）。ジェネレータ式は
                    // 繰り返しの値の誤りにする（iter.rs）。
                    self.allow_func(value);
                    self.gen_place(value, GenPlace::Variable);
                }
                let t = self.expr(value);
                for target in targets {
                    self.assign(target, &t, Some(value), value.span);
                }
            }
            StmtKind::AnnAssign { target, ann, value } => {
                self.ann_assign(target, ann, value.as_ref())
            }
            StmtKind::AugAssign { target, op, value } => self.aug_assign(s, target, *op, value),
            StmtKind::If { branches, orelse } => {
                for (cond, body) in branches {
                    self.expr(cond);
                    self.stmts(&body.stmts);
                }
                if let Some(b) = orelse {
                    self.stmts(&b.stmts);
                }
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.stmts(&body.stmts);
            }
            StmtKind::For { target, iter, body } => {
                self.for_head(target, iter);
                self.stmts(&body.stmts);
            }
            StmtKind::Return(value) => self.return_stmt(s, value.as_ref()),
            StmtKind::Assert { test, msg } => {
                self.expr(test);
                if let Some(m) = msg {
                    // 失敗すれば、文言を表示する。
                    let t = self.expr(m);
                    self.note_print(&t, m.span);
                }
            }
            StmtKind::Del(targets) => {
                for t in targets {
                    self.del_target(t);
                }
            }
            StmtKind::Input(decls) => self.input(decls),
            // 既定値の型を記録し、本体を1回だけ検査する（func.rs）。
            StmtKind::Def(f) => self.def_stmt(s.id, f),
            // メソッドの本体を1回だけ検査する（class.rs）。
            StmtKind::Class(c) => self.class_stmt(s, c),
            StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Pass
            | StmtKind::Global(_)
            | StmtKind::Nonlocal(_)
            | StmtKind::Import { .. }
            | StmtKind::Error => {}
        }
    }

    // ---- 代入 ----

    /// 代入先に型 t の値を入れる。`value` は値の式（タプルの分解で要素ごとの位置に使う）、
    /// `at` は値の位置（型が合わないときの主ラベル）。
    pub(super) fn assign(&mut self, target: &Expr, t: &Type, value: Option<&Expr>, at: Span) {
        match &target.kind {
            ExprKind::Name(_) => {
                let Some(Ref::Var(v)) = self.res.refs.get(&target.id).copied() else {
                    // 名前解決がエラーを出した。値の型の決まっていない部分は、もう決まらない。
                    self.mark_poison(t);
                    let p = self.poison();
                    self.record(target.id, target.span, p);
                    return;
                };
                let vt = self.var_type(v);
                self.record(target.id, target.span, vt.clone());
                self.store_var(v, &vt, t, at);
            }
            ExprKind::Tuple(xs) | ExprKind::List(xs) => self.unpack(target, xs, t, value, at),
            ExprKind::Subscript(base, index) => self.store_item(target, base, index, t, at),
            ExprKind::Attribute(base, attr) => self.set_field(target, base, attr, t, at),
            // `*a` とほかの代入できない式は、構文解析が診断を出した。
            _ => self.poison_target(target),
        }
    }

    /// 変数に型 t の値を入れる。変数の型が決まっていて合わなければ type_change。代入は、関数の値の
    /// 変数への代入の数を数えるために覚える（value.rs）。
    pub(super) fn store_var(&mut self, v: VarId, vt: &Type, t: &Type, at: Span) {
        self.note_store(v, vt, t, at);
        let quiet = self.is_poisoned(vt) || self.is_poisoned(t);
        let Err(err) = self.store.unify(vt, t, at) else {
            return;
        };
        // 両側の決まっていない部分（無名関数の引数など）に、unresolved を重ねない。
        self.mark_poison(vt);
        self.mark_poison(t);
        // None が関わる誤りは、type_change でなく none_value だけを出す（none.rs）。
        if quiet || self.note_none_clash(&err, NoneTaint::Var(v, at)) {
            return;
        }
        let info = &self.res.vars[v.0 as usize];
        let (name, decl) = (info.name.clone(), info.decl);
        let (old, new) = (self.display(&err.left), self.display(&err.right));
        let d = Diagnostic::error(msg::type_change(&name, &old, &new), at)
            .label(decl, msg::type_mismatch_secondary(&old))
            .help(msg::type_change_help());
        self.diags.push(d);
    }

    /// タプルへの分解。値は同じ要素数のタプルか、リスト・可変長タプル・繰り返しの値（数は実行時に
    /// 確かめる）。
    fn unpack(&mut self, target: &Expr, xs: &[Expr], t: &Type, value: Option<&Expr>, at: Span) {
        let head = self.store.resolve(t);
        // `*a, b = t` は構文解析が診断を出した。
        let starred = xs.iter().any(|x| matches!(x.kind, ExprKind::Starred(_)));
        if starred || (matches!(head, Type::Var(_)) && self.is_poisoned(t)) {
            return self.poison_target(target);
        }
        let items = match head {
            Type::Tuple(items) if items.len() == xs.len() => items,
            // リスト・可変長タプル・繰り返しの値（数は実行時に確かめる）。
            h if let Some(items) = unpacked_elems(&h, xs.len()) => items,
            // 値の型が決まるまで待つ（`Rule::Unpack`）。決まらないまま既定の型を入れるなら、値を
            // 代入先の数のタプルにする。
            Type::Var(_) => {
                let r = self.rule_at(None, at, Rule::Unpack(xs.len()), vec![(t.clone(), at)]);
                let items: Vec<Type> = xs.iter().map(|_| self.store.fresh()).collect();
                // r は待っている規則の新しい型変数なので、単一化は失敗しない。
                let _ = self
                    .store
                    .unify(&r, &Type::Tuple(items.clone()), target.span);
                items
            }
            _ => {
                let want = Type::Tuple(xs.iter().map(|x| self.target_type(x)).collect());
                if !self.is_poisoned(t) {
                    self.mismatch(&want, t, at, None);
                }
                return self.poison_target(target);
            }
        };
        self.record(target.id, target.span, t.clone());
        let parts = match value.map(|v| &v.kind) {
            Some(ExprKind::Tuple(vs)) if vs.len() == xs.len() => Some(vs),
            _ => None,
        };
        for (i, (x, item)) in xs.iter().zip(&items).enumerate() {
            match parts {
                Some(vs) => self.assign(x, item, Some(&vs[i]), vs[i].span),
                None => self.assign(x, item, None, at),
            }
        }
    }

    /// 分解の代入先の、今の型（診断の表示用）。
    fn target_type(&mut self, x: &Expr) -> Type {
        match &x.kind {
            ExprKind::Name(_) => match self.res.refs.get(&x.id).copied() {
                Some(Ref::Var(v)) => self.var_type(v),
                _ => self.store.fresh(),
            },
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                Type::Tuple(xs.iter().map(|x| self.target_type(x)).collect())
            }
            _ => self.store.fresh(),
        }
    }

    /// 診断を出した代入の代入先。変数を毒にし、診断は出さない。
    pub(super) fn poison_target(&mut self, target: &Expr) {
        match &target.kind {
            ExprKind::Name(_) => {
                let p = self.poison();
                self.assign(target, &p, None, target.span);
            }
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                for x in xs {
                    self.poison_target(x);
                }
                let p = self.poison();
                self.record(target.id, target.span, p);
            }
            ExprKind::Starred(x) => {
                self.poison_target(x);
                let p = self.poison();
                self.record(target.id, target.span, p);
            }
            _ => {}
        }
    }

    /// `x += v` は `x = x + v` と同じ規則（`Rule::AugAssign`。リストはその場で変える）で型を
    /// 決め、結果を x の型と単一化する。OpImpl は文の id に書く。型が変わるときの診断は、
    /// 文全体に付ける（v の型ではないので）。
    fn aug_assign(&mut self, s: &Stmt, target: &Expr, op: BinOp, value: &Expr) {
        // リストへの `+=` は繰り返しの値をそのまま受け取る。ほかの型の代入先なら、繰り返しの値は
        // 演算の型の誤りになる。
        self.consume(value);
        if let ExprKind::Subscript(base, index) = &target.kind {
            return self.aug_item(s, target, (base, index), op, value);
        }
        if let ExprKind::Attribute(..) = &target.kind {
            return self.aug_field(s, target, op, value);
        }
        let Some(Ref::Var(v)) = self.res.refs.get(&target.id).copied() else {
            // 名前解決がエラーを出した名前。
            let p = self.poison();
            return self.assign(target, &p, None, value.span);
        };
        let vt = self.var_type(v);
        self.record(target.id, target.span, vt.clone());
        let rt = self.expr(value);
        let args = vec![(vt.clone(), target.span), (rt, value.span)];
        let result = self.rule(s.id, s.span, super::Rule::AugAssign(op), args);
        self.store_var(v, &vt, &result, s.span);
    }

    /// `x: T` と `x: T = v`。注釈で変数の型を決め、値をその型と単一化する。
    fn ann_assign(&mut self, target: &Expr, ann: &TypeExpr, value: Option<&Expr>) {
        let ann_ty = self.ann_type(ann);
        let value = value.map(|v| (self.expr(v), v.span));
        let Some(Ref::Var(v)) = self.res.refs.get(&target.id).copied() else {
            if let ExprKind::Subscript(..) = target.kind {
                // 型注釈を付けた添字への代入（`a[i]: int = v`）。
                self.unsupported("この添字", target.span);
                return;
            }
            if let ExprKind::Attribute(base, attr) = &target.kind {
                // `self.x: T = v`。フィールドの型を注釈の型にし、値はその型と合うこと。
                let ann_span = type_expr_span(ann);
                let t = match (&ann_ty, &value) {
                    (Some(a), Some((t, span))) => {
                        if !self.is_poisoned(t)
                            && let Err(err) = self.store.unify(a, t, *span)
                        {
                            self.mismatch(&err.left, &err.right, *span, Some(ann_span));
                        }
                        a.clone()
                    }
                    (Some(a), None) => a.clone(),
                    (None, Some((t, _))) => {
                        self.mark_poison(t);
                        self.poison()
                    }
                    (None, None) => self.poison(),
                };
                return self.set_field(target, base, attr, &t, ann_span);
            }
            let p = self.poison();
            return self.assign(target, &p, None, target.span);
        };
        let vt = self.var_type(v);
        self.record(target.id, target.span, vt.clone());
        let Some(a) = ann_ty else {
            if let Some((t, span)) = &value {
                self.store_var(v, &vt, t, *span);
            }
            return self.mark_poison(&vt);
        };
        let ann_span = type_expr_span(ann);
        self.store_var(v, &vt, &a, ann_span);
        if let Some((t, span)) = value
            && !self.is_poisoned(&t)
            && let Err(err) = self.store.unify(&a, &t, span)
        {
            self.mismatch(&err.left, &err.right, span, Some(ann_span));
        }
    }

    /// 型注釈。`int`・`float`・`bool`・`str`・`None`・`tuple[...]`・`list`・`dict`・`set`（要素の型は
    /// 書いても書かなくてもよい）。辞書のキーと集合の要素の型は、ハッシュできるかをその場で確かめる
    /// （`hashable_ann`）。
    pub(super) fn ann_type(&mut self, ann: &TypeExpr) -> Option<Type> {
        let span = type_expr_span(ann);
        Some(match self.ann_type_inner(ann)? {
            Type::Dict(k, v) => Type::dict(self.hashable_ann(*k, span), *v),
            Type::Set(k) => Type::set(self.hashable_ann(*k, span)),
            t => t,
        })
    }

    fn ann_type_inner(&mut self, ann: &TypeExpr) -> Option<Type> {
        match ann {
            TypeExpr::Name(n) => match n.name.as_str() {
                "int" => Some(Type::Int),
                "float" => Some(Type::Float),
                "bool" => Some(Type::Bool),
                "str" => Some(Type::Str),
                "None" => Some(Type::None),
                "list" => Some(Type::list(self.store.fresh())),
                "dict" => Some(Type::dict(self.store.fresh(), self.store.fresh())),
                "set" => Some(Type::set(self.store.fresh())),
                name => {
                    let t = self.class_ann(name);
                    if t.is_none() {
                        self.unsupported("この型注釈", n.span);
                    }
                    t
                }
            },
            TypeExpr::Generic(n, args) if n.name == "tuple" => {
                if let [elem, TypeExpr::Name(dots)] = args.as_slice()
                    && dots.name == "..."
                {
                    return Some(Type::var_tuple(self.ann_type(elem)?));
                }
                let mut items = Vec::new();
                for a in args {
                    items.push(self.ann_type(a)?);
                }
                Some(Type::Tuple(items))
            }
            TypeExpr::Generic(n, args) if n.name == "list" && args.len() == 1 => {
                Some(Type::list(self.ann_type(&args[0])?))
            }
            TypeExpr::Generic(n, args) if n.name == "set" && args.len() == 1 => {
                Some(Type::set(self.ann_type(&args[0])?))
            }
            TypeExpr::Generic(n, args) if n.name == "dict" && args.len() == 2 => {
                let k = self.ann_type(&args[0])?;
                Some(Type::dict(k, self.ann_type(&args[1])?))
            }
            TypeExpr::Generic(..) => {
                self.unsupported("この型注釈", type_expr_span(ann));
                None
            }
            // 構文解析が診断を出した。
            TypeExpr::Error(_) => None,
        }
    }

    /// `input:` のブロック。宣言の名前に、読む値の型を入れる。
    fn input(&mut self, decls: &[InputDecl]) {
        for d in decls {
            let t = self.input_type(&d.ty);
            for n in &d.names {
                let Some(Ref::Var(v)) = self.res.refs.get(&n.id).copied() else {
                    continue;
                };
                let vt = self.var_type(v);
                let value = match &t {
                    Some(t) => t.clone(),
                    None => self.poison(),
                };
                self.store_var(v, &vt, &value, n.span);
            }
        }
    }

    /// `input:` の型が読む値の型。`[T; n]` は list[T]、`(T1, T2, ...)` はタプル。構文のエラーを
    /// 含めば None（診断は構文解析が出した）。数 n の型が合わなくても、リストの型は決まる。
    fn input_type(&mut self, t: &InputType) -> Option<Type> {
        match t {
            InputType::Int | InputType::Int1 => Some(Type::Int),
            InputType::Float => Some(Type::Float),
            InputType::Str => Some(Type::Str),
            InputType::Array(elem, len) => {
                self.input_count(len);
                Some(Type::list(self.input_type(elem)?))
            }
            InputType::Tuple(items) => {
                let items: Vec<Option<Type>> = items.iter().map(|t| self.input_type(t)).collect();
                Some(Type::Tuple(items.into_iter().collect::<Option<_>>()?))
            }
            InputType::Error => None,
        }
    }

    /// `[T; n]` の数 n。int の式（range の引数と同じく bool も使える）。決まっていなければ int にする。
    fn input_count(&mut self, len: &Expr) {
        let t = self.expr(len);
        if self.is_poisoned(&t) || self.store.resolve(&t) == Type::Bool {
            return;
        }
        if let Err(err) = self.store.unify(&Type::Int, &t, len.span) {
            self.mismatch(&err.left, &err.right, len.span, None);
        }
    }

    // ---- for ----

    /// for の対象と反復対象（内包表記の for 節も）。反復対象は range(...) か、繰り返せる値（`elem_of`）。
    /// 対象は代入の左辺と同じ（名前・添字・タプルの分解）。
    pub(super) fn for_head(&mut self, target: &Expr, iter: &Expr) {
        let elem = self.for_elem(iter);
        self.assign(target, &elem, None, iter.span);
    }

    /// for の反復対象 iter の要素の型。
    pub(super) fn for_elem(&mut self, iter: &Expr) -> Type {
        match self.range_call(iter) {
            Some(args) => {
                self.range_args(iter, args);
                Type::Int
            }
            None => {
                self.consume(iter);
                let t = self.expr(iter);
                self.elem_of(&t, iter.span)
            }
        }
    }

    /// 反復対象が組み込みの range の呼び出しなら、その引数。
    pub(super) fn range_call<'e>(&self, iter: &'e Expr) -> Option<&'e [Arg]> {
        if let ExprKind::Call { func, args } = &iter.kind
            && let ExprKind::Name(_) = func.kind
            && self.res.refs.get(&func.id) == Some(&Ref::Builtin(Builtin::Range))
        {
            return Some(args);
        }
        None
    }

    /// range の引数。1〜3個の int で、始まりと終わりには `=` を付けられる。
    /// range の呼び出しとその名前の式には型を記録しない（`for` の反復対象と `reversed` の引数の
    /// range は、値として使わないため。`for` の外の range の呼び出しの型は、iter.rs の `range_value`
    /// を呼んだ `expr` が記録する）。
    pub(super) fn range_args(&mut self, call: &Expr, args: &[Arg]) {
        let name = Builtin::Range.name();
        let Some(CallArgs { pos, .. }) = self.call_args(name, args, &[], Allow::Inclusive) else {
            return;
        };
        if !self.arity_ok(name, Builtin::Range.arity(), pos.len(), call.span) {
            return;
        }
        for (t, span) in &pos {
            self.expect_arg(name, t, *span, &Type::Int);
        }
    }
}

pub(super) fn type_expr_span(t: &TypeExpr) -> Span {
    match t {
        TypeExpr::Name(n) => n.span,
        TypeExpr::Generic(n, args) => args.last().map_or(n.span, |a| n.span.to(type_expr_span(a))),
        TypeExpr::Error(span) => *span,
    }
}
