//! 関数の型。関数ごとに型を1つに決める（設計書の「型」の節）。
//!
//! - `collect_defs` が、モジュール直下の def ごとに、引数の型と戻り値の型を作る（新しい型変数で、
//!   型注釈があればその型と単一化する）。既定値の定数の型は、渡されたかどうかにかかわらず、引数の
//!   型と単一化する（`def f(a, k=0)` の k は int）。
//! - 使う関数は、モジュール直下のコードから、def を指す名前をたどって届く def（入れ子の def も）。
//!   def の本体ごとに呼び出す名前と値として使う名前（`Ref::Func`）を集め、幅優先でたどる。モジュール
//!   直下の def ごとにコード（slot）を1つ作る。使わない関数の slot は `report_unresolved` が false で、
//!   診断は出すが、既定の型を入れず、unresolved も出さず、Checked にも入れない。
//! - def の本体は1回だけ、def 文の位置（`def_stmt`）で、その def の slot で検査する。最後まで
//!   到達できる使う関数の戻り値が None でもよいかは、呼び出しで型が決まってから確かめる
//!   （`fall_off_end`、mod.rs の `fall_off_round`）。
//! - 呼び出しは、位置引数、名前つき引数、既定値の順に引数を埋め、def の引数の型と1つずつ
//!   単一化する。合わなければ型の食い違いを出す（副ラベルは引数の型が決まった場所）。式の型は def の
//!   戻り値の型。

use super::expr::{Allow, CallArgs};
use super::stmt::type_expr_span;
use super::{Infer, Slot, has_var};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::builtins::{Builtin, LibModule};
use crate::sema::checked::OpImpl;
use crate::sema::resolve::{Owner, Ref};
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

/// モジュール直下の def とメソッドの型と既定値。
pub(super) struct DefInfo<'a> {
    pub(super) f: &'a FuncDef,
    /// 引数ごとの型（既定値で埋める引数も）。メソッドの最初の引数は `Type::Class`。
    pub(super) params: Vec<Type>,
    /// 引数ごとの既定値。
    pub(super) defaults: Vec<Option<DefaultValue>>,
    pub(super) ret: Type,
    /// 本体を検査したコードの slots の番号。
    pub(super) slot: usize,
    /// 使う関数なら、`Checked::functions` の番号。
    pub(super) func: Option<usize>,
    /// メソッドなら、クラスの番号。
    pub(super) class: Option<usize>,
}

/// 呼び出しと値として使う def（モジュール直下か入れ子）の型と既定値。
pub(super) struct DefSig<'a> {
    pub(super) f: &'a FuncDef,
    pub(super) params: Vec<Type>,
    pub(super) defaults: Vec<Option<DefaultValue>>,
    pub(super) ret: Type,
    kind: DefKind,
}

/// 引数を当てはめる呼び出し先（def、メソッド、クラスを作る呼び出し）。メソッドと `__init__` は、self の
/// 後の引数だけ。
pub(super) struct Callee<'s> {
    /// 診断に出す名前（`f`、`P.add`、`P`）。
    pub(super) name: &'s str,
    /// 引数の名前。
    pub(super) names: &'s [&'s str],
    pub(super) params: &'s [Type],
    pub(super) defaults: &'s [Option<DefaultValue>],
}

#[derive(Clone, Copy)]
enum DefKind {
    /// モジュール直下の def。使う関数なら `Checked::functions` の番号。
    Module(Option<usize>),
    /// 入れ子の def。
    Nested,
}

#[derive(Clone)]
pub(super) enum DefaultValue {
    /// 定数の型と位置。
    Const(Type, Span),
    /// 定数でないか、型注釈と合わない（診断は出した）。
    Bad,
}

impl<'a> Infer<'a> {
    /// モジュール直下の def とクラスのメソッドの引数の型と戻り値の型を作り、クラスの表（class.rs）を
    /// 作り、使う関数とクラスを決めて（判断8）、def とメソッドごとにコードの slot を作る。def の
    /// デコレータの診断もここで出す。def とメソッドの slot と `Checked::functions` の番号は、文の順。
    pub(super) fn collect_defs(&mut self, module: &'a Module) {
        self.class_names(module);
        let mut order = Vec::new();
        for s in &module.body {
            match &s.kind {
                StmtKind::Def(f) if self.res.funcs.contains(&s.id) => {
                    each_def_in(&f.body.stmts, &mut |s, f| {
                        self.nested_defs.insert(s.id, f);
                    });
                    let (params, defaults, ret) = self.signature(f);
                    let info = DefInfo {
                        f,
                        params,
                        defaults,
                        ret,
                        slot: 0,
                        func: None,
                        class: None,
                    };
                    self.defs.insert(s.id, info);
                    order.push(s.id);
                }
                StmtKind::Class(c) => order.extend(self.collect_class(s, c)),
                _ => {}
            }
        }
        let used = self.used_code(module);
        self.used_nested = used
            .iter()
            .copied()
            .filter(|d| self.nested_defs.contains_key(d))
            .collect();
        let mut funcs = 0;
        for id in order {
            let used = used.contains(&id);
            let slot = self.slots.len();
            self.slots.push(Slot::new(used));
            self.owner_slot.insert(id, slot);
            let info = self.defs.get_mut(&id).expect("上で入れた def");
            info.slot = slot;
            if used {
                info.func = Some(funcs);
                funcs += 1;
            }
        }
    }

    /// def の引数ごとの型と既定値と、戻り値の型を作る（新しい型変数で、型注釈があればその型と
    /// 単一化する）。デコレータの診断もここで出す。
    pub(super) fn signature(
        &mut self,
        f: &FuncDef,
    ) -> (Vec<Type>, Vec<Option<DefaultValue>>, Type) {
        if let Some(d) = f.decorators.first() {
            self.error(msg::unsupported("デコレータ"), d.span);
        }
        self.param_types(f)
    }

    /// `signature` の、デコレータの診断を出さないもの（メソッドのデコレータは名前解決が確かめた）。
    pub(super) fn param_types(
        &mut self,
        f: &FuncDef,
    ) -> (Vec<Type>, Vec<Option<DefaultValue>>, Type) {
        let mut params = Vec::new();
        let mut defaults = Vec::new();
        for p in &f.params {
            let ann = p.ann.as_ref().and_then(|a| self.ann_with_span(a));
            let default = p
                .default
                .as_ref()
                .map(|d| self.default_value(d, ann.as_ref()));
            // t は新しい型変数なので、型注釈との単一化は失敗しない。型注釈があれば、既定値の
            // 型がそれと同じことを default_value が確かめた（合わなければ Bad）。
            let t = self.store.fresh();
            if let Some((a, at)) = &ann {
                let _ = self.store.unify(&t, a, *at);
            }
            if let Some(DefaultValue::Const(c, at)) = &default {
                let _ = self.store.unify(&t, c, *at);
            }
            params.push(t);
            defaults.push(default);
        }
        let ret = self.store.fresh();
        if let Some((a, at)) = f.ret.as_ref().and_then(|a| self.ann_with_span(a)) {
            let _ = self.store.unify(&ret, &a, at);
        }
        (params, defaults, ret)
    }

    fn ann_with_span(&mut self, ann: &TypeExpr) -> Option<(Type, Span)> {
        self.ann_type(ann).map(|t| (t, type_expr_span(ann)))
    }

    /// 既定値は定数だけ。型注釈があれば、その型と同じであること（dataclass のフィールドの既定値も）。
    pub(super) fn default_value(&mut self, d: &Expr, ann: Option<&(Type, Span)>) -> DefaultValue {
        let Some(t) = const_type(d) else {
            self.error(msg::default_not_const(), d.span);
            return DefaultValue::Bad;
        };
        match ann {
            Some((want, at)) if *want != t => {
                self.mismatch(want, &t, d.span, Some(*at));
                DefaultValue::Bad
            }
            _ => DefaultValue::Const(t, d.span),
        }
    }

    /// def 文。既定値の式の型を今のコードに記録し、本体を検査する。入れ子の def は nested.rs。
    /// モジュールのブロックの中の def（名前解決が報告した）は何もしない。
    pub(super) fn def_stmt(&mut self, id: NodeId, f: &FuncDef) {
        if self.nested_defs.contains_key(&id) {
            return self.nested_def(id);
        }
        let Some(info) = self.defs.get(&id) else {
            return;
        };
        let (slot, params, ret) = (info.slot, info.params.clone(), info.ret.clone());
        self.default_exprs(f);
        self.check_def_body(id, f, slot, &params, &ret);
    }

    /// def の既定値の式（定数）の型を、今のコードに記録する。
    pub(super) fn default_exprs(&mut self, f: &FuncDef) {
        for p in &f.params {
            if let Some(d) = &p.default {
                self.default_expr(d);
            }
        }
    }

    /// 既定値の式 d が定数なら、その型を今のコードに記録する（定数でなければ `default_value` が診断を出した）。
    pub(super) fn default_expr(&mut self, d: &Expr) {
        if const_type(d).is_some() {
            self.expr(d);
        }
    }

    /// 呼び出しか値として使う def の型と既定値。入れ子の def で、def 文をまだ検査していなければ
    /// None（後で定義する入れ子の def）。
    pub(super) fn def_sig(&self, def: NodeId) -> Option<DefSig<'a>> {
        if let Some(info) = self.defs.get(&def) {
            return Some(DefSig {
                f: info.f,
                params: info.params.clone(),
                defaults: info.defaults.clone(),
                ret: info.ret.clone(),
                kind: DefKind::Module(info.func),
            });
        }
        let info = self.nested.get(&def)?;
        Some(DefSig {
            f: info.f,
            params: info.params.clone(),
            defaults: info.defaults.clone(),
            ret: info.ret.clone(),
            kind: DefKind::Nested,
        })
    }

    /// 値として使う def の名前の型（引数の型と戻り値の型の `Func`）と、名前の式の id に書く
    /// OpImpl（使わない関数の本体の中の名前には書かない）。既定値があれば true も返す。後で定義する
    /// 入れ子の def なら None。
    pub(super) fn def_value_sig(&self, def: NodeId) -> Option<(Type, Option<OpImpl>, bool)> {
        let sig = self.def_sig(def)?;
        let op = match sig.kind {
            DefKind::Module(func) => func.map(|func| OpImpl::FuncRef { func }),
            DefKind::Nested => Some(OpImpl::NestedRef { def }),
        };
        let has_default = sig.defaults.iter().any(Option::is_some);
        Some((Type::Func(sig.params, Box::new(sig.ret)), op, has_default))
    }

    // ---- 呼び出し ----

    /// 関数の呼び出し。引数を埋めて def の引数の型と単一化する。式の型は def の戻り値の型。
    /// callee は関数の位置の名前。
    pub(super) fn infer_user_call(
        &mut self,
        e: &Expr,
        callee: &Expr,
        def: NodeId,
        args: &[Arg],
    ) -> Type {
        let Some(DefSig {
            f,
            params,
            defaults,
            ret,
            kind,
        }) = self.def_sig(def)
        else {
            // 入れ子の def の本体から、後で定義する入れ子の def を呼んだ（設計判断10）。
            self.early_refs.insert(def);
            return self.unsupported("後で定義する入れ子の def の呼び出し", callee.span);
        };
        let name = f.name.name.as_str();
        let names: Vec<&str> = f.params.iter().map(|p| p.name.name.as_str()).collect();
        // 引数には、関数の値を置ける（value.rs）。
        for a in args {
            if let Arg::Positional(x) | Arg::Keyword(_, x) = a {
                self.allow_func(x);
            }
        }
        let Some(CallArgs { pos, kw, bad }) = self.call_args(name, args, &names, Allow::Plain)
        else {
            return self.bad_call(&params);
        };
        if bad {
            return self.bad_call(&params);
        }
        let callee = Callee {
            name,
            names: &names,
            params: &params,
            defaults: &defaults,
        };
        let kw_span = |k: &str| keyword_span(args, k);
        if !self.place_args(&callee, pos, kw, e.span, &kw_span) {
            return self.bad_call(&params);
        }
        match kind {
            DefKind::Module(Some(func)) => self.put_op(e.id, OpImpl::Call { func }),
            // 使わない関数を呼ぶのは、使わない関数の本体だけ（そのコードは Checked に入れない）。
            DefKind::Module(None) => {}
            DefKind::Nested => self.put_op(e.id, OpImpl::NestedCall { def }),
        }
        ret
    }

    /// 呼び出しの引数（位置引数と、名前を確かめた名前つき引数）を、位置引数、名前つき引数、既定値の順に
    /// 呼び出し先の引数に当て、引数の型と1つずつ単一化する。合わなければ型の食い違いを出す（副ラベルは
    /// 引数の型が決まった場所）。誤りがあれば診断を出して false。`span` は呼び出しの位置、`kw_span` は
    /// 名前つき引数の名前の位置（わからなければ値の位置を使う）。
    pub(super) fn place_args(
        &mut self,
        callee: &Callee,
        pos: Vec<(Type, Span)>,
        kw: Vec<(String, Type, Span)>,
        span: Span,
        kw_span: &dyn Fn(&str) -> Option<Span>,
    ) -> bool {
        let Callee {
            name,
            names,
            params,
            defaults,
        } = *callee;
        let n = names.len();
        let given = pos.len() + kw.len();
        if pos.len() > n {
            self.error(msg::arg_count(name, n, given), span);
            return false;
        }
        let mut filled: Vec<Option<(Type, Span)>> = vec![None; n];
        for (i, a) in pos.into_iter().enumerate() {
            filled[i] = Some(a);
        }
        for (k, t, at) in kw {
            let Some(i) = names.iter().position(|p| *p == k) else {
                continue;
            };
            if filled[i].is_some() {
                let at = kw_span(&k).unwrap_or(at);
                self.error(msg::syntax(&msg::detail_arg_twice(&k)), at);
                return false;
            }
            filled[i] = Some((t, at));
        }
        let mut missing = 0;
        for (slot, default) in filled.iter_mut().zip(defaults) {
            if slot.is_some() {
                continue;
            }
            *slot = match default {
                Some(DefaultValue::Const(t, at)) => Some((t.clone(), *at)),
                Some(DefaultValue::Bad) => Some((self.poison(), span)),
                None => {
                    missing += 1;
                    None
                }
            };
        }
        if missing > 0 {
            self.error(msg::arg_count(name, given + missing, given), span);
            return false;
        }
        let filled: Vec<(Type, Span)> = filled.into_iter().flatten().collect();
        let mut ok = true;
        for ((t, at), want) in filled.iter().zip(params) {
            if self.is_poisoned(t) {
                // 誤りのある引数からは、引数の型を決めない。
                self.mark_poison(want);
                ok = false;
            } else {
                // 毒の引数（本体の誤りで型が決まらない）に渡した値は、決まっていない部分も毒にする。
                let quiet = self.is_poisoned(want);
                if let Err(err) = self.store.unify(want, t, *at) {
                    // 副ラベルは、引数の型が決まった場所（型注釈、既定値、先に呼んだときの引数など）。
                    let origin = self.store.origin(want);
                    self.mismatch(&err.left, &err.right, *at, origin);
                    ok = false;
                } else if quiet {
                    self.mark_poison(t);
                }
            }
        }
        if !ok {
            // 渡した値（無名関数の引数など）と def の引数の型の決まっていない部分を毒にする。
            for (t, _) in &filled {
                self.mark_poison(t);
            }
        }
        ok
    }

    /// 誤りのある呼び出し（診断は出した）。引数の型を決められないので、def の引数の型のうち
    /// 決まっていない部分を毒にし（ほかの呼び出しが決めなければ、本体に unresolved を重ねない）、
    /// 毒の型を返す。
    pub(super) fn bad_call(&mut self, params: &[Type]) -> Type {
        for p in params {
            self.mark_poison(p);
        }
        self.poison()
    }

    /// def（id）の本体を、slot のコードとして検査する。params と ret はその def の引数と戻り値の型。
    /// 入れ子の def の本体は、外側の関数の本体の途中で検査するので、今のコードの状態を戻す。
    pub(super) fn check_def_body(
        &mut self,
        id: NodeId,
        f: &FuncDef,
        slot: usize,
        params: &[Type],
        ret: &Type,
    ) {
        let saved_cur = std::mem::replace(&mut self.cur, slot);
        let saved_ret = self.ret.replace(ret.clone());
        let saved_return = std::mem::replace(&mut self.saw_return, false);
        let saved_owner = std::mem::replace(&mut self.cur_owner, Owner::Def(id));
        for (p, t) in f.params.iter().zip(params) {
            if let Some(Ref::Var(v)) = self.res.refs.get(&p.name.id).copied() {
                // 引数の変数の型は、ここで初めて作る型変数なので、単一化は失敗しない。
                let vt = self.var_type(v);
                let _ = self.store.unify(&vt, t, p.name.span);
            }
        }
        self.stmts(&f.body.stmts);
        if self.falls_through(&f.body.stmts) {
            self.fall_off_end(&f.body.stmts, params, ret);
        } else if !self.saw_return {
            self.never_returns(&f.body.stmts, ret);
        }
        self.cur = saved_cur;
        self.ret = saved_ret;
        self.saw_return = saved_return;
        self.cur_owner = saved_owner;
    }

    /// 最後まで到達できず return もない関数（`exit()` で終わる、`while True` から出ない）は、
    /// 値を返さない。戻り値の型が決まっていなければ None にする（Python でも None になる）。
    /// return がないので、戻り値の型変数に値の型を入れたものはない（使ったのは型注釈と、
    /// 本体の中の再帰の呼び出しの結果だけ）。
    fn never_returns(&mut self, body: &[Stmt], ret: &Type) {
        let at = body.last().map_or_else(Span::default, |s| s.span);
        if matches!(self.store.resolve(ret), Type::Var(_)) && !self.is_poisoned(ret) {
            let _ = self.store.unify(ret, &Type::None, at);
        }
    }

    /// 本体の最後まで到達できるなら、戻り値は None でもある。
    fn fall_off_end(&mut self, body: &[Stmt], params: &[Type], ret: &Type) {
        let Some(last) = body.last() else { return };
        if self.is_poisoned(ret) {
            return;
        }
        // 使う関数は生成するコードなので、戻り値が None でもなければならない。ただし、ここで
        // None にすると、後の呼び出しで決まる引数の型より先に、`return x` の x を None に決めて
        // しまう。呼び出しと return で戻り値の型が決まってから、`fall_off_round` が確かめる。
        if self.slots[self.cur].report_unresolved {
            self.fall_offs.push((ret.clone(), last.span, self.cur));
            return;
        }
        // 使わない関数で、引数の型も戻り値の型も決まっていなければ、None にしない。`return x` の
        // x の型を None に決めてしまい、誤りでないものを誤りにする。
        let open = params.iter().any(|t| has_var(&self.store.zonk(t)));
        if open && matches!(self.store.resolve(ret), Type::Var(_)) {
            return;
        }
        if let Err(err) = self.store.unify(ret, &Type::None, last.span) {
            let shown = self.display(&err.left);
            let d = Diagnostic::error(msg::no_return_path(&shown), last.span)
                .primary_label(msg::no_return_path_label());
            self.diags.push(d);
        }
    }

    /// `return e` は戻り値の型と e を、`return` だけなら None を単一化する。
    pub(super) fn return_stmt(&mut self, s: &Stmt, value: Option<&Expr>) {
        let (t, at) = match value {
            Some(e) => (self.expr(e), e.span),
            None => (Type::None, s.span),
        };
        // モジュール直下の return は、名前解決が return_outside を出した。
        let Some(ret) = self.ret.clone() else { return };
        self.saw_return = true;
        if self.is_poisoned(&ret) {
            return;
        }
        if self.is_poisoned(&t) {
            // 戻り値の型がまだ決まっていなければ毒にする（呼んだ側に unresolved を出さない）。
            return self.mark_poison(&ret);
        }
        if let Err(err) = self.store.unify(&ret, &t, at) {
            let origin = self.store.origin(&ret);
            self.mismatch(&err.left, &err.right, at, origin);
        }
    }

    /// 文の並びの最後まで到達できるか。どれか1つの文でも次へ進めなければ、到達できない
    /// （return の後に続く文は、到達しないコード）。
    fn falls_through(&self, ss: &[Stmt]) -> bool {
        ss.iter().all(|s| self.completes(s))
    }

    /// 文が終わって次の文へ進めるか。進めないのは、return、`exit()`・`sys.exit()`、すべての枝が
    /// 最後まで到達できない else つきの if、その while を抜ける break のない `while True`
    /// （`while 1` のように、0 でない整数のリテラルも）。`assert False` と利用者の関数の呼び出しは
    /// 進めるとみなす（build では assert を検査しないので、assert の後へ進むことがある）。
    fn completes(&self, s: &Stmt) -> bool {
        match &s.kind {
            StmtKind::Return(_) => false,
            StmtKind::Expr(e) => !self.is_exit_call(e),
            StmtKind::If {
                branches,
                orelse: Some(b),
            } => {
                branches
                    .iter()
                    .any(|(_, body)| self.falls_through(&body.stmts))
                    || self.falls_through(&b.stmts)
            }
            StmtKind::While { cond, body } => !cond.is_always_true() || breaks(&body.stmts),
            _ => true,
        }
    }

    fn is_exit_call(&self, e: &Expr) -> bool {
        let ExprKind::Call { func, .. } = &e.kind else {
            return false;
        };
        match &func.kind {
            ExprKind::Name(_) => self.res.refs.get(&func.id) == Some(&Ref::Builtin(Builtin::Exit)),
            ExprKind::Attribute(base, attr) => {
                attr.name == "exit"
                    && matches!(base.kind, ExprKind::Name(_))
                    && self.res.refs.get(&base.id) == Some(&Ref::Module(LibModule::Sys))
            }
            _ => false,
        }
    }
}

/// 既定値に書ける定数の型。数・文字列・True/False・None・負の数と、それらのタプル。
fn const_type(e: &Expr) -> Option<Type> {
    Some(match &e.kind {
        ExprKind::Int(_) => Type::Int,
        ExprKind::Float(_) => Type::Float,
        ExprKind::Str(_) => Type::Str,
        ExprKind::Bool(_) => Type::Bool,
        ExprKind::None => Type::None,
        ExprKind::Unary(UnaryOp::Neg, x)
            if matches!(x.kind, ExprKind::Int(_) | ExprKind::Float(_)) =>
        {
            return const_type(x);
        }
        ExprKind::Tuple(xs) => Type::Tuple(xs.iter().map(const_type).collect::<Option<_>>()?),
        _ => return None,
    })
}

/// この while（か for）を抜ける break があるか。中の for・while の break は数えない。
fn breaks(ss: &[Stmt]) -> bool {
    ss.iter().any(|s| match &s.kind {
        StmtKind::Break => true,
        StmtKind::If { branches, orelse } => {
            branches.iter().any(|(_, b)| breaks(&b.stmts))
                || orelse.as_ref().is_some_and(|b| breaks(&b.stmts))
        }
        _ => false,
    })
}

/// 名前つき引数 `name=` の名前の位置。
pub(super) fn keyword_span(args: &[Arg], name: &str) -> Option<Span> {
    args.iter().find_map(|a| match a {
        Arg::Keyword(k, _) if k.name == name => Some(k.span),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{errs, run, show, text_of, types, walk_stmts};
    use crate::diag::Diagnostic;
    use crate::sema::checked::{Checked, OpImpl};
    use crate::sema::types::Type;
    use crate::source::SourceFile;
    use crate::syntax::ast::*;

    fn checked(src: &str) -> (SourceFile, Module, Checked) {
        let (file, m, c, ds) = run(src);
        let msgs: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
        assert!(ds.is_empty(), "診断が出た: {msgs:?}");
        (file, m, c.expect("診断がないのに Checked がない"))
    }

    fn def_name(m: &Module, id: NodeId) -> String {
        m.body
            .iter()
            .find_map(|s| match &s.kind {
                StmtKind::Def(f) if s.id == id => Some(f.name.name.clone()),
                _ => None,
            })
            .expect("関数の def がない")
    }

    /// `Checked::functions` の順に `名前(引数の型, ...) -> 戻り値の型` を改行でつなぐ。
    fn funcs(src: &str) -> String {
        let (_, m, c) = checked(src);
        c.functions
            .iter()
            .map(|i| {
                let ps: Vec<String> = i.params.iter().map(show).collect();
                format!(
                    "{}({}) -> {}",
                    def_name(&m, i.def),
                    ps.join(", "),
                    show(&i.ret)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// ソースの文字列が `text` の式の OpImpl。`body` が None ならモジュール直下、
    /// Some(i) なら i 番目の関数から探す。
    fn op_at(src: &str, body: Option<usize>, text: &str) -> Option<OpImpl> {
        let (file, m, c) = checked(src);
        let mut nodes = Vec::new();
        walk_stmts(&m.body, &mut nodes);
        for s in &m.body {
            if let StmtKind::Def(f) = &s.kind {
                walk_stmts(&f.body.stmts, &mut nodes);
            }
        }
        let b = match body {
            None => &c.main,
            Some(i) => &c.functions[i].body,
        };
        nodes
            .iter()
            .filter(|(_, sp)| text_of(&file, *sp) == text)
            .find_map(|(id, _)| b.ops.get(id))
            .cloned()
    }

    /// 1つだけ出た診断と、その主ラベルの文字列。
    fn one_diag(src: &str) -> (SourceFile, Diagnostic) {
        let (file, _, _, ds) = run(src);
        assert_eq!(ds.len(), 1, "{ds:?}");
        (file, ds.into_iter().next().unwrap())
    }

    fn call(func: usize) -> Option<OpImpl> {
        Some(OpImpl::Call { func })
    }

    // ---- 計画のテスト ----

    #[test]
    fn one_function_per_def() {
        // 違う型で呼ぶと、後の呼び出しが型の食い違いになる。
        assert_eq!(
            errs("def f(x):\n  return x + 1\nprint(f(1), f(1.5))\n"),
            vec!["型が合いません：int と float"]
        );
        assert_eq!(
            funcs("def f(x):\n  return x + 1\nprint(f(1), f(2))\n"),
            "f(int) -> int"
        );
        assert_eq!(
            funcs(
                "def fact(n):\n  if n == 0:\n    return 1\n  return n * fact(n - 1)\nprint(fact(10))\n"
            ),
            "fact(int) -> int"
        );
        assert_eq!(
            funcs("def h(a, b=2):\n  return a * b\nprint(h(3), h(3, b=4))\n"),
            "h(int, int) -> int"
        );
        assert_eq!(funcs("def p(x):\n  print(x)\np(1)\n"), "p(int) -> None");
        assert_eq!(
            funcs(
                "def even(n):\n  if n == 0:\n    return True\n  return odd(n - 1)\ndef odd(n):\n  if n == 0:\n    return False\n  return even(n - 1)\nprint(even(10))\n"
            ),
            "even(int) -> bool\nodd(int) -> bool"
        );
        assert_eq!(
            funcs("cnt = 0\ndef inc():\n  global cnt\n  cnt += 1\ninc()\nprint(cnt)\n"),
            "inc() -> None"
        );
        assert_eq!(
            funcs("def w():\n  while True:\n    return 1\nprint(w())\n"),
            "w() -> int"
        );
        assert_eq!(
            funcs("def g():\n  return v\nv = 3\nprint(g())\n"),
            "g() -> int"
        );
    }

    #[test]
    fn call_errors() {
        assert_eq!(
            errs("def q(x):\n  if x > 0:\n    return 1\nq(1)\n"),
            vec!["型が合いません：int と None"]
        );
        assert_eq!(
            errs("def r(x: int) -> int:\n  return x\nr(\"a\")\n"),
            vec!["型が合いません：int と str"]
        );
        assert_eq!(
            errs("def s(a):\n  pass\ns(1, 2)\n"),
            vec!["s の引数の数が合いません（1 個のところに 2 個）"]
        );
        assert_eq!(
            errs("def s(a):\n  pass\ns(b=1)\n"),
            vec!["s に b という引数はありません"]
        );
        assert_eq!(
            errs("def u():\n  return 1 + \"a\"\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        assert_eq!(
            errs("def v(a=[]):\n  pass\n"),
            vec!["既定値には定数しか書けません"]
        );
    }

    // ---- 計画の外のテスト ----

    /// 1つだけ出た診断の副ラベルを、位置の順に `(ソースの文字列, 文言)` で。
    fn side_labels(src: &str) -> Vec<(String, String)> {
        let (file, d) = one_diag(src);
        let mut ls: Vec<_> = d.labels.iter().filter(|l| !l.primary).collect();
        ls.sort_by_key(|l| l.span.start);
        ls.iter()
            .map(|l| (text_of(&file, l.span).to_string(), l.message.clone()))
            .collect()
    }

    fn label(text: &str, message: &str) -> (String, String) {
        (text.to_string(), message.to_string())
    }

    #[test]
    fn call_mismatch_points_at_the_deciding_call() {
        // 引数の型が合わない呼び出しの主ラベルは、その呼び出しの引数。副ラベルは、引数の型を
        // 決めた場所（先に呼んだときの引数、既定値、型注釈）。
        let src = "def first(a):\n    return a[0]\nx = first([1])\ny = first([\"a\"])\n";
        let (file, d) = one_diag(src);
        let primary = d.labels.iter().find(|l| l.primary).unwrap();
        assert_eq!(text_of(&file, primary.span), "[\"a\"]");
        assert_eq!(primary.message, "ここで list[str] として使っています");
        assert_eq!(
            side_labels(src),
            vec![label("[1]", "ここで list[int] になっています")]
        );
        assert_eq!(
            side_labels("def f(x):\n  return x + 1\nf(1)\nf(\"a\")\n"),
            vec![label("1", "ここで int になっています")]
        );
        assert_eq!(
            side_labels("def f(a, k=0):\n  return a + k\nf(1, \"x\")\n"),
            vec![label("0", "ここで int になっています")]
        );
        assert_eq!(
            side_labels("def r(x: int) -> int:\n  return x\nr(\"a\")\n"),
            vec![label("int", "ここで int になっています")]
        );
        // 本体は1回だけ検査するので、本体の診断に呼び出しを添えない。
        assert_eq!(side_labels("def f():\n  return 1 + \"a\"\nf()\n"), vec![]);
        assert_eq!(
            side_labels("def f(a, b=\"s\"):\n  return a + b\nf(1)\n"),
            vec![]
        );
        assert_eq!(side_labels("def u():\n  return 1 + \"a\"\n"), vec![]);
    }

    #[test]
    fn diagnostics_only_check_does_not_guess() {
        // 使わない関数の引数の型は決めない。既定の型（int・str）を入れて誤りを作らない。
        assert_eq!(errs("def f(t):\n  return t[0] + 1\n"), Vec::<String>::new());
        assert_eq!(
            errs("def f(t):\n  return t[0] * t[1]\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("def f(s):\n  return s * 2 + s\n"),
            Vec::<String>::new()
        );
        assert_eq!(types("def f(t):\n  return t[0] + 1\nn = 1\n"), "n: int");
        // 戻り値の型が決まっていなければ、最後まで到達できても None にしない。
        assert_eq!(
            errs("def f(x):\n  if x > 0:\n    return x\n"),
            Vec::<String>::new()
        );
        // 引数によらない誤りは出す。
        assert_eq!(
            errs("def q(x):\n  if x > 0:\n    return 1\n"),
            vec!["型が合いません：int と None"]
        );
        assert_eq!(
            errs("def q(x):\n  if x > 0:\n    return (x, 1)\n"),
            vec!["型が合いません：tuple[?, int] と None"]
        );
        // 使わない関数からだけ呼ぶ関数も、使わない関数（Checked に入れない）。
        assert_eq!(
            errs("def g(x):\n  return x\ndef f():\n  return g(1) + \"a\"\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        assert_eq!(
            funcs("def g(x):\n  return x\ndef f():\n  return g(1)\nprint(1)\n"),
            ""
        );
        // 使わない関数の空のタプルの要素の型も、後で解いたときに決めない。
        assert_eq!(
            errs("def h(a):\n  for v in a:\n    print(v + \"s\")\ndef g():\n  h(())\n"),
            Vec::<String>::new()
        );
        // 使わない関数の本体は、呼び出しで引数の型が決まる前に検査するので、最後まで到達しても
        // 戻り値を None にしない。使う関数なら None にする。
        assert_eq!(
            errs("def g(x):\n  print(x)\ndef f():\n  return g(1) + 1\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("def g(x):\n  print(x)\ndef f():\n  return g(1) + 1\nf()\n"),
            vec!["+ は None と int の組み合わせに使えません"]
        );
        assert_eq!(
            funcs("def g(x):\n  return x\nprint(g(1))\ndef f():\n  return g(1)\n"),
            "g(int) -> int"
        );
        // 使わない関数でも、型注釈のある引数はその型で検査する。
        assert_eq!(
            errs("def f(x: int):\n  return x + \"a\"\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        // 引数の誤りで呼び出しが毒になっても、本体の診断は出す。
        assert_eq!(
            errs("def f(x):\n  return 1 + \"a\"\nf(1 + \"b\")\n"),
            vec![
                "+ は int と str の組み合わせに使えません",
                "+ は int と str の組み合わせに使えません"
            ]
        );
    }

    #[test]
    fn decorators() {
        assert_eq!(
            errs("@cache\ndef f(x):\n  return x\nprint(f(1))\n"),
            vec!["デコレータにはまだ対応していません"]
        );
        // デコレータが2つでも、def ごとに1回。
        let (file, d) = one_diag("@a\n@b\ndef f():\n  pass\n");
        assert_eq!(d.message, "デコレータにはまだ対応していません");
        assert_eq!(text_of(&file, d.primary_span()), "a");
    }

    #[test]
    fn function_as_value() {
        // def の名前は値として使える。値として使う def も使う関数（Checked::functions に入る）。
        assert_eq!(
            funcs("def f(x):\n  return x + 1\ng = f\nprint(g(1))\n"),
            "f(int) -> int"
        );
        assert_eq!(
            funcs("def f(x):\n  return x + 1\ndef h():\n  return list(map(f, [1]))\nprint(h())\n"),
            "f(int) -> int\nh() -> list[int]"
        );
        // 値を置けない場所（print の引数など）では、関数の値の誤り。関数の本体の中でも。
        let escape = vec!["関数の値をここには入れられません"];
        assert_eq!(errs("def f():\n  return 1\nprint(f)\n"), escape);
        assert_eq!(
            errs("def f():\n  return 1\ndef g(x):\n  print(f)\ng(1)\ng(2)\n"),
            escape
        );
        // 誤りの値として使った関数の引数の型が決まらなくても、診断を重ねない。
        assert_eq!(errs("def f(x):\n    return x\n\n\nprint(f)\n"), escape);
        // 呼ばずに値として使うだけなら、引数の型が決まらない。
        assert_eq!(
            errs("def f(x):\n    return x\n\n\ng = f\n"),
            vec!["型が決まりません"]
        );
    }

    #[test]
    fn unpacking_waits_for_the_value() {
        // 分解する値の型が決まっていなければ、決まるまで待つ。リストなら、数は実行時に確かめる。
        // どれも Python で通る。
        for src in [
            "def f(a):\n    x, y = a\n    return x + y\n\n\nprint(f([1, 2]))\n",
            "def f(a):\n    for x, y in a:\n        print(x + y)\n\n\nf([[1, 2], [3, 4]])\n",
            "def main():\n    x, y = read_pair()\n    print(x + y)\n\n\ndef read_pair():\n    return [1, 2]\n\n\nmain()\n",
            "def main():\n    g = make()\n    for u, v in g:\n        print(u, v)\n\n\ndef make():\n    e = []\n    e.append([1, 2])\n    return e\n\n\nmain()\n",
        ] {
            assert_eq!(errs(src), Vec::<String>::new(), "{src}");
        }
        assert_eq!(
            funcs("def f(a):\n    x, y = a\n    return x + y\nprint(f([1, 2]))\n"),
            "f(list[int]) -> int"
        );
        assert_eq!(
            funcs("def f(a):\n    x, y = a\n    return x + y\nprint(f((1, 2.5)))\n"),
            "f(tuple[int, float]) -> float"
        );
        // 何も決まらなければ、既定の型を入れるときにタプルにする。
        assert_eq!(
            funcs(
                "def g(p):\n    x, y = p\n    return x + y\ndef h():\n    return h()\nprint(g(h()))\n"
            ),
            "g(tuple[int, int]) -> int\nh() -> tuple[int, int]"
        );
        // 決まった型を分解できなければ、診断は1つ。分解した変数に unresolved を重ねない。
        let src = "def f(a):\n    x, y = a\n    print(x)\nf(5)\n";
        let (_, d) = one_diag(src);
        assert_eq!(d.message, "型が合いません：tuple[?, ?] と int");
        assert_eq!(d.primary_span().start as usize, src.find("a\n").unwrap());
        assert_eq!(
            side_labels(src),
            vec![label("x, y", "ここで tuple[?, ?] になっています")]
        );
        assert_eq!(
            errs("def f(a):\n    for x, y in a:\n        print(x)\nf([1, 2])\n"),
            vec!["型が合いません：tuple[?, ?] と int"]
        );
    }

    #[test]
    fn fall_off_end_of_used_defs_waits_for_calls() {
        // 使う関数が最後まで到達できるときは、呼び出しで戻り値の型が決まってから確かめる。
        // 診断は1つで、本体の最後の文に付ける。
        let src = "def half(n):\n    if n > 0:\n        return n // 2\n\n\nprint(half(4))\n";
        let (file, d) = one_diag(src);
        assert_eq!(d.message, "型が合いません：int と None");
        assert_eq!(file.line_col(d.primary_span().start as usize), (2, 5));
        assert_eq!(d.labels.len(), 1);
        assert_eq!(d.labels[0].message, "ここで関数が終わると None を返します");
        let src = "def pick(x, y):\n    if x > y:\n        return x\n\n\nprint(pick(5, 3))\n";
        let (file, d) = one_diag(src);
        assert_eq!(d.message, "型が合いません：int と None");
        assert_eq!(file.line_col(d.primary_span().start as usize), (2, 5));
        let src = "def first(a):\n    if len(a) > 0:\n        return a[0]\n\n\nx = [1]\nprint(first(x))\n";
        let (file, d) = one_diag(src);
        assert_eq!(d.message, "型が合いません：int と None");
        assert_eq!(file.line_col(d.primary_span().start as usize), (2, 5));
        // 戻り値の型が決まらないままなら None にする。
        assert_eq!(
            funcs("def f(x):\n    if x > 0:\n        return\n    print(x)\nf(1)\n"),
            "f(int) -> None"
        );
        // 要素の型も None になるので、引数と変数に入れられない。
        assert_eq!(
            errs(
                "def first(a):\n    if len(a) > 0:\n        return a[0]\nx = []\nprint(first(x))\n"
            ),
            vec![crate::msg::none_value(); 2]
        );
    }

    #[test]
    fn keyword_arguments_and_defaults() {
        // 位置引数、名前つき引数、既定値の順に埋める。既定値の型は、値を渡したときも引数の型。
        assert_eq!(
            funcs("def k(a, b=2.5, c=\"s\"):\n  return c\nprint(k(1, c=\"t\"), k(1))\n"),
            "k(int, float, str) -> str"
        );
        assert_eq!(
            funcs("def k(a, b=2.5, c=\"s\"):\n  return c\nprint(k(c=\"t\", a=1))\n"),
            "k(int, float, str) -> str"
        );
        assert_eq!(
            errs("def k(a, b=2.5, c=\"s\"):\n  return c\nprint(k(1, c=5))\n"),
            vec!["型が合いません：str と int"]
        );
        assert_eq!(
            errs("def k(a, b=2, c=3):\n  pass\nk()\n"),
            vec!["k の引数の数が合いません（1 個のところに 0 個）"]
        );
        assert_eq!(
            errs("def k(a, b=2, c=3):\n  pass\nk(1, 2, 3, 4)\n"),
            vec!["k の引数の数が合いません（3 個のところに 4 個）"]
        );
        // 足りない引数の数と、渡した引数の数（名前つきも数える）。
        assert_eq!(
            errs("def k(a, b, c=3):\n  pass\nk(c=1)\n"),
            vec!["k の引数の数が合いません（3 個のところに 1 個）"]
        );
        assert_eq!(
            errs("def k(a, b=2):\n  pass\nk(1, a=2)\n"),
            vec!["書き方が正しくありません：`a` に値を2回渡しています"]
        );
        assert_eq!(
            errs("def k(a):\n  pass\nk(a=1, a=2)\n"),
            vec!["書き方が正しくありません：`a=` を2回以上書いています"]
        );
        assert_eq!(
            errs("def k(a):\n  pass\nk(=1)\n"),
            vec!["= を付けられるのは range の始まりと終わりだけです"]
        );
        assert_eq!(
            errs("def k(a):\n  pass\nt = (1,)\nk(*t)\n"),
            vec!["* による展開にはまだ対応していません"]
        );
    }

    #[test]
    fn constant_defaults() {
        assert_eq!(
            funcs("def t(p=(1, \"a\")):\n  return p[1]\nprint(t())\n"),
            "t(tuple[int, str]) -> str"
        );
        assert_eq!(
            funcs("def n(x=-1, y=-2.5, b=True):\n  return x * y\nprint(n())\n"),
            "n(int, float, bool) -> float"
        );
        // 既定値の None は、引数に None を入れることになるので使えない（none.rs）。
        assert_eq!(
            errs("def n(z=None):\n  return 1\nprint(n())\n"),
            vec![crate::msg::none_value()]
        );
        assert_eq!(
            funcs("def t(p=((1, -2), \"a\")):\n  return p[0][1]\nprint(t())\n"),
            "t(tuple[tuple[int, int], str]) -> int"
        );
        // 既定値の式の型は、モジュール直下のコードに入る。
        let (_, m, c) = checked("def n(x=-1, y=(2.5, \"a\")):\n  return x\nprint(n())\n");
        let StmtKind::Def(f) = &m.body[0].kind else {
            panic!("def がない")
        };
        let ty = |i: usize| show(&c.main.expr_types[&f.params[i].default.as_ref().unwrap().id]);
        assert_eq!(ty(0), "int");
        assert_eq!(ty(1), "tuple[float, str]");
        // 定数でない既定値は1回だけ（中のリストを重ねて報告しない）。
        let bad = vec!["既定値には定数しか書けません"];
        assert_eq!(errs("k = 1\ndef f(a=k):\n  return a\nprint(f())\n"), bad);
        assert_eq!(errs("def f(a=1 + 1):\n  return a\nprint(f(1))\n"), bad);
        assert_eq!(errs("def f(a=(1, [2])):\n  pass\n"), bad);
        assert_eq!(errs("def f(a=-True):\n  pass\n"), bad);
        // 既定値は型注釈と合わせる。
        assert_eq!(
            errs("def f(a: int = \"s\"):\n  return a\nprint(f())\n"),
            vec!["型が合いません：int と str"]
        );
    }

    #[test]
    fn one_function_and_call_indices() {
        let src = "def f(x):\n  return x\na = f(1)\nb = f(2)\n";
        assert_eq!(funcs(src), "f(int) -> int");
        assert_eq!(op_at(src, None, "f(1)"), call(0));
        assert_eq!(op_at(src, None, "f(2)"), call(0));
        // 本体の変数の型は、関数の本体のコードに入る。
        let (_, _, c) = checked(src);
        let xs: Vec<Vec<&Type>> = c
            .functions
            .iter()
            .map(|i| i.body.var_types.values().collect())
            .collect();
        assert_eq!(xs, vec![vec![&Type::Int]]);
        // 再帰の呼び出しは、同じ関数を指す。
        let src =
            "def fact(n):\n  if n == 0:\n    return 1\n  return n * fact(n - 1)\nprint(fact(10))\n";
        assert_eq!(op_at(src, Some(0), "fact(n - 1)"), call(0));
        assert_eq!(op_at(src, None, "fact(10)"), call(0));
        // 本体の中で別の関数を呼ぶ。後で定義した関数も呼べる。
        let src = "def g():\n  return h(1)\ndef h(x):\n  return x\nprint(g())\n";
        assert_eq!(funcs(src), "g() -> int\nh(int) -> int");
        assert_eq!(op_at(src, Some(0), "h(1)"), call(1));
        // 番号は、使う関数だけを def 文の順に数える。
        let src =
            "def a():\n  return 1\ndef b():\n  return c()\ndef c():\n  return 2\nprint(b())\n";
        assert_eq!(funcs(src), "b() -> int\nc() -> int");
        assert_eq!(op_at(src, Some(0), "c()"), call(1));
        assert_eq!(op_at(src, None, "b()"), call(0));
    }

    #[test]
    fn locals_and_globals() {
        assert_eq!(
            funcs("def f(x):\n  y = x\n  return y\nprint(f(1), f(2))\n"),
            "f(int) -> int"
        );
        assert_eq!(
            errs("def f(x):\n  y = x\n  return y\nprint(f(1), f(\"a\"))\n"),
            vec!["型が合いません：int と str"]
        );
        let want = vec!["cnt は int の変数なので、str は入れられません"];
        assert_eq!(
            errs("cnt = 0\ndef inc():\n  global cnt\n  cnt = \"a\"\ninc()\n"),
            want
        );
        // 使わない関数でも、モジュールの変数の型は同じ。
        assert_eq!(
            errs("cnt = 0\ndef inc():\n  global cnt\n  cnt = \"a\"\n"),
            want
        );
    }

    #[test]
    fn growing_recursion_is_a_mismatch() {
        // 呼ぶたびに引数の型が大きくなる再帰は、引数の型がそれ自身を含むことになり、型が合わない
        // （単一化の出現検査）。決まっていない型は ? と示す。
        let mismatches = |src: &str| {
            let ds = errs(src);
            assert!(
                !ds.is_empty() && ds.iter().all(|d| d.starts_with("型が合いません：")),
                "{ds:?}"
            );
        };
        assert_eq!(
            errs(
                "def f(x, n):\n  if n == 0:\n    return 0\n  return f((x,), n - 1)\nprint(f(1, 3))\n"
            ),
            vec!["型が合いません：? と tuple[?]"]
        );
        mismatches(
            "def f(x, n):\n  if n == 0:\n    return 0\n  return g((x, x), n - 1)\ndef g(x, n):\n  return f((x, 1), n)\nprint(f(1, 3))\n",
        );
        mismatches(
            "def f(x, n):\n  if n == 0:\n    return 0\n  return f((x, x), n - 1) + f(((x,),), n - 1)\nprint(f(1, 3))\n",
        );
        mismatches(
            "def f(x, n):\n  if n == 0:\n    return 0\n  return g((x,), n - 1)\ndef g(x, n):\n  return h((x,), n)\ndef h(x, n):\n  return f((x,), n)\nprint(f(1, 3))\n",
        );
        // 使わない関数でも同じ。
        assert_eq!(
            errs("def f(x):\n  return g((x,))\ndef g(y):\n  return f(y)\n"),
            vec!["型が合いません：? と tuple[?]"]
        );
        // 本体を入れ子に検査しないので、長い呼び出しの連鎖も通る。
        let chain = |n: usize| {
            let mut src = String::new();
            for i in 0..n {
                src.push_str(&format!("def f{i}(x):\n  return f{}(x) + 1\n", i + 1));
            }
            src + &format!("def f{n}(x):\n  return x\nprint(f0(1))\n")
        };
        assert_eq!(errs(&chain(40)), Vec::<String>::new());
        assert_eq!(errs(&chain(300)), Vec::<String>::new());
        // 引数に自分の呼び出しの結果を渡す再帰。
        assert_eq!(
            funcs("def f(n):\n  if n > 0:\n    return f(f(n - 1))\n  return 0\nprint(f(3))\n"),
            "f(int) -> int"
        );
        assert_eq!(
            funcs("def f(n):\n  x = f(n - 1) + 1\n  return f(x)\nprint(f(1))\n"),
            "f(int) -> int"
        );
        assert_eq!(errs("def f(x):\n  return f(x + 1)\n"), Vec::<String>::new());
        // 相互再帰。
        assert_eq!(
            funcs(
                "def f(n):\n  if n == 0:\n    return 0\n  return g(n - 1)\ndef g(n):\n  return h(n) + f(n)\ndef h(n):\n  return f(n)\nprint(f(5))\n"
            ),
            "f(int) -> int\ng(int) -> int\nh(int) -> int"
        );
    }

    #[test]
    fn returns_with_and_without_value() {
        let (file, d) = one_diag("def f(x):\n  if x > 0:\n    return 1\n  return\nf(1)\n");
        assert_eq!(d.message, "型が合いません：int と None");
        let primary = d.labels.iter().find(|l| l.primary).unwrap();
        assert_eq!(text_of(&file, primary.span), "return");
        assert_eq!(primary.message, "ここで None として使っています");
        let secondary = d.labels.iter().find(|l| !l.primary).unwrap();
        assert_eq!(text_of(&file, secondary.span), "1");
        assert_eq!(secondary.message, "ここで int になっています");
        assert_eq!(
            errs("def f(x):\n  if x > 0:\n    return\n  return 1\nf(1)\n"),
            vec!["型が合いません：None と int"]
        );
        assert_eq!(
            funcs("def f(x):\n  if x > 0:\n    return\n  print(x)\nf(1)\n"),
            "f(int) -> None"
        );
        // 最後まで到達できるときの診断は、本体の最後の文に付ける。
        let (file, d) = one_diag("def q(x):\n  if x > 0:\n    return 1\n  print(x)\nq(1)\n");
        assert_eq!(d.message, "型が合いません：int と None");
        let primary = d.labels.iter().find(|l| l.primary).unwrap();
        assert_eq!(text_of(&file, primary.span), "print(x)");
        assert_eq!(primary.message, "ここで関数が終わると None を返します");
        // 戻り値の型注釈。
        assert_eq!(
            errs("def f(x) -> int:\n  return \"a\"\nf(1)\n"),
            vec!["型が合いません：int と str"]
        );
        assert_eq!(
            errs("def f() -> int:\n  pass\nf()\n"),
            vec!["型が合いません：int と None"]
        );
        assert_eq!(
            funcs("def f(x) -> float:\n  return x\nprint(f(1.5))\n"),
            "f(float) -> float"
        );
        // 毒の値を返すと戻り値も毒になり、呼んだ側に unresolved を重ねない。
        assert_eq!(
            errs("def f():\n  return 1 + \"a\"\nprint(f())\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        // 戻り値が毒なら、最後まで到達できても診断を重ねない。
        assert_eq!(
            errs("def f(x):\n  if x > 0:\n    return 1 + \"a\"\nf(1)\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
    }

    #[test]
    fn unreachable_end() {
        assert_eq!(
            funcs("def die(x):\n  if x > 0:\n    return 1\n  exit()\nprint(die(1))\n"),
            "die(int) -> int"
        );
        assert_eq!(
            funcs(
                "import sys\ndef die(x):\n  if x > 0:\n    return 1\n  sys.exit(1)\nprint(die(1))\n"
            ),
            "die(int) -> int"
        );
        assert_eq!(
            funcs(
                "def sgn(x):\n  if x > 0:\n    return 1\n  elif x < 0:\n    return -1\n  else:\n    return 0\nprint(sgn(5))\n"
            ),
            "sgn(int) -> int"
        );
        // else のない if と、一部の枝が到達できる if は、最後まで到達できる。
        assert_eq!(
            errs("def sgn(x):\n  if x > 0:\n    return 1\n  elif x < 0:\n    return -1\nsgn(5)\n"),
            vec!["型が合いません：int と None"]
        );
        assert_eq!(
            errs("def sgn(x):\n  if x > 0:\n    return 1\n  else:\n    print(x)\nsgn(5)\n"),
            vec!["型が合いません：int と None"]
        );
        // while True は、その while を抜ける break がなければ到達できない。
        assert_eq!(
            errs("def f():\n  while True:\n    if 1 > 0:\n      return 1\n    break\nf()\n"),
            vec!["型が合いません：int と None"]
        );
        assert_eq!(
            funcs(
                "def f():\n  while True:\n    for i in range(3):\n      break\n    return 1\nprint(f())\n"
            ),
            "f() -> int"
        );
        assert_eq!(
            errs("def f(x):\n  while x > 0:\n    return 1\nf(1)\n"),
            vec!["型が合いません：int と None"]
        );
        // 0 でない整数のリテラルの while も、while True と同じ。
        assert_eq!(
            funcs("def f():\n  while 1:\n    return 5\nprint(f())\n"),
            "f() -> int"
        );
        assert_eq!(
            funcs("def f():\n  while -1:\n    return 5\nprint(f())\n"),
            "f() -> int"
        );
        let none = vec!["型が合いません：int と None"];
        assert_eq!(errs("def f():\n  while 0:\n    return 5\nf()\n"), none);
        assert_eq!(
            errs("def f():\n  while 1:\n    if 1 > 0:\n      return 1\n    break\nf()\n"),
            none
        );
        // 最後の文でなくても、次へ進めない文があれば最後まで到達しない（後は到達しないコード）。
        assert_eq!(
            funcs("def f(n):\n  return n\n  print(\"dead\")\nprint(f(1))\n"),
            "f(int) -> int"
        );
        assert_eq!(
            funcs(
                "def f(n):\n  if n > 0:\n    return 1\n    n = 2\n  else:\n    exit()\n  print(n)\nprint(f(1))\n"
            ),
            "f(int) -> int"
        );
        assert_eq!(
            funcs("def f(n):\n  while True:\n    return n\n  n += 1\nprint(f(1))\n"),
            "f(int) -> int"
        );
        // assert False と利用者の関数は、次へ進めるとみなす（build では assert を検査しない）。
        assert_eq!(
            errs("def f(x):\n  if x > 0:\n    return 1\n  assert False\nf(1)\n"),
            none
        );
        assert_eq!(
            errs("def die():\n  exit()\ndef f(x):\n  if x > 0:\n    return 1\n  die()\nf(1)\n"),
            none
        );
    }

    #[test]
    fn functions_that_never_return() {
        // 最後まで到達できず return もない関数は、値を返さない（呼び出しの型は None）。
        let src = "def no():\n  print(\"No\")\n  exit()\nno()\n";
        assert_eq!(funcs(src), "no() -> None");
        assert_eq!(
            funcs("import sys\ndef no():\n  print(\"No\")\n  sys.exit()\nno()\n"),
            "no() -> None"
        );
        assert_eq!(
            funcs("def no():\n  print(\"No\")\n  quit()\nno()\n"),
            "no() -> None"
        );
        assert_eq!(
            funcs(
                "def main():\n  while True:\n    n = int(input())\n    print(n)\n    if n == 0:\n      exit()\nmain()\n"
            ),
            "main() -> None"
        );
        assert_eq!(
            errs("def no():\n  exit()\nx = no()\n"),
            vec![crate::msg::none_value()]
        );
        assert_eq!(types("def no():\n  exit()\nprint(no())\n"), "");
        // 再帰（相互再帰）で呼んでも決まる。
        assert_eq!(
            funcs("def no(n):\n  if n > 0:\n    no(n - 1)\n  exit()\nno(3)\n"),
            "no(int) -> None"
        );
        assert_eq!(
            funcs(
                "import sys\ndef a(n):\n  b(n)\n  exit()\ndef b(n):\n  a(n)\n  sys.exit(1)\na(1)\n"
            ),
            "a(int) -> None\nb(int) -> None"
        );
        // 戻り値の型注釈があれば、それを使う。
        assert_eq!(funcs("def no() -> int:\n  exit()\nno()\n"), "no() -> int");
        // return を見たかは本体ごと（呼んだ側・呼ばれた側の return を数えない）。
        assert_eq!(
            funcs(
                "def no():\n  exit()\ndef f(x):\n  if x > 0:\n    return 1\n  no()\n  return 2\nprint(f(1))\n"
            ),
            "no() -> None\nf(int) -> int"
        );
        assert_eq!(
            funcs("def g():\n  return 1\ndef no():\n  g()\n  exit()\nno()\n"),
            "g() -> int\nno() -> None"
        );
        // return があれば None にしない（戻り値の型は、後で解く制約で決まることがある）。
        assert_eq!(
            funcs(
                "def f(n):\n  if n > 0:\n    return g(n) * 2\n  exit()\ndef g(n):\n  return f(n - 1) // 2\nprint(f(3))\n"
            ),
            "f(int) -> int\ng(int) -> int"
        );
        // 使わない関数でも。
        assert_eq!(
            errs("def no(x):\n  print(x)\n  exit()\ndef f(y):\n  return no(y)\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn typical_programs() {
        assert_eq!(
            funcs(
                "def gcd(a, b):\n  while b:\n    a, b = b, a % b\n  return a\nn = int(input())\nprint(gcd(n, 12))\n"
            ),
            "gcd(int, int) -> int"
        );
        assert_eq!(
            funcs(
                "def count(s):\n  cnt = 0\n  for c in s:\n    if c == \"a\":\n      cnt += 1\n  return cnt\nprint(count(input()))\n"
            ),
            "count(str) -> int"
        );
        assert_eq!(
            funcs(
                "def dfs(v, d):\n  if d == 0:\n    return 1\n  return dfs(v + 1, d - 1) + dfs(v * 2, d - 1)\nprint(dfs(1, 10))\n"
            ),
            "dfs(int, int) -> int"
        );
        assert_eq!(
            funcs("def dm(a, b):\n  return a // b, a % b\nq, r = dm(7, 3)\nprint(q, r)\n"),
            "dm(int, int) -> tuple[int, int]"
        );
        assert_eq!(
            funcs(
                "def chmin(a, b):\n  if b < a:\n    return b\n  return a\nprint(chmin(3, 1), chmin(5, 7))\n"
            ),
            "chmin(int, int) -> int"
        );
    }

    #[test]
    fn other_defs_are_skipped_quietly() {
        // モジュールのブロックの中の def は名前解決が報告した。
        assert_eq!(
            errs("c = 1\nif c:\n  def g(a=[]):\n    pass\n"),
            vec!["入れ子の def にはまだ対応していません"]
        );
        // 同じ名前の2つ目の def は、使わない関数として検査する。
        assert_eq!(
            errs("def f():\n  return 1\ndef f():\n  return 1 + \"a\"\nprint(f())\n"),
            vec![
                "f はすでに関数として定義されています",
                "+ は int と str の組み合わせに使えません"
            ]
        );
        // 同じ名前の引数は名前解決が報告する。呼んでも診断を重ねない。
        assert_eq!(
            errs("def f(a, a):\n  return a\nprint(f(1, 2))\n"),
            vec!["書き方が正しくありません：引数 a が2回書かれています"]
        );
        // 関数の外の return の値も検査する。
        assert_eq!(
            errs("return 1 + \"a\"\n"),
            vec![
                "関数の外では return は使えません",
                "+ は int と str の組み合わせに使えません"
            ]
        );
    }
}
