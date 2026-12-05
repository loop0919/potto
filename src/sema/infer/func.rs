//! 関数の型。呼び出しごとにインスタンスを作る。
//!
//! - 呼び出しは、位置引数、名前つき引数、既定値の順に引数を埋め、型注釈があれば単一化する。
//! - 引数の型を zonk したものを鍵にして、同じ関数・同じ鍵のインスタンスを探す（インスタンスの
//!   引数の型も zonk して比べる。型変数は同じ変数のときだけ等しい）。なければ作り、その場で本体を
//!   新しい `Slot` で検査する。検査中のインスタンスを（再帰で）呼んだら、その戻り値の型変数を使う。
//! - 見つからず、引数の型にまだ決まっていない部分があれば、呼び出しを制約（`Rule::UserCall`）として
//!   保留し、決まってからインスタンスを選ぶ。それでも決まらなければ、`solve` の `force_round` が、
//!   ソースで前の呼び出しから順に、決まっていない型変数を呼び出し側と共有したままインスタンスにする
//!   （`x = []; add(x)` の x の要素の型が、add の中の append で決まる）。そのインスタンスの中の
//!   再帰の呼び出しは、同じ型変数の鍵なので、検査中のインスタンスを使う。再帰の呼び出しなら、作る
//!   前に、引数の型がすべて決まったインスタンスのうち、鍵の型変数を埋めれば同じになるものがあれば、
//!   それを使う（再帰の `f([], n - 1)` の `[]` で、インスタンスを作り続けない）。型が決まった後で
//!   同じ鍵になったインスタンスは、`into_checked` が1つにまとめる。
//! - 呼ぶたびに型が大きくなる再帰（`f((x,))`）は、関数ごとのインスタンスの引数の型の種類の数と
//!   インスタンスの数、鍵の大きさ、検査中のインスタンスの入れ子の深さに上限を置いて止め、
//!   unresolved を出す。
//! - インスタンスの本体の診断には、そのインスタンスを作った呼び出しを副ラベルで添える。入れ子の
//!   インスタンスなら、呼び出しをさかのぼってすべて添える（`instantiate`、`call_labels`）。
//! - インスタンスが1つもできなかった関数は、引数を新しい型変数（型注釈があればその型）にして
//!   1回だけ検査し、診断だけを出す。このとき既定の型は入れず、unresolved も出さない。

use std::collections::HashMap;

use super::expr::{Allow, CallArgs};
use super::stmt::type_expr_span;
use super::{Impl, Infer, Outcome, Rule, Slot, has_var};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::builtins::{Builtin, LibModule};
use crate::sema::checked::OpImpl;
use crate::sema::resolve::Ref;
use crate::sema::types::{TyVar, Type};
use crate::source::Span;
use crate::syntax::ast::*;

/// 1つの関数のインスタンスの、引数の型の種類の数の上限。呼ぶたびに引数の型が変わる再帰を止める。
/// 引数の型が決まった後で同じ型になったインスタンスは1つと数える（`into_checked` が1つに
/// まとめる。`x0 = []; add(x0)`、`x1 = []; add(x1)`…）。
const MAX_INSTANCES: usize = 32;
/// 1つの関数のインスタンスの数（同じ引数の型になったものも数える）の上限。型の決まらない引数
/// （再帰の `f([], n - 1)` の `[]`）で作ったインスタンスが、作るたびに既にある引数の型に決まると、
/// 種類の数は増えない（要素の型が、決まらないグローバルの要素の型と結びつくときなど）。
const MAX_RAW_INSTANCES: usize = 8 * MAX_INSTANCES;
/// インスタンスの鍵（引数の型すべて）の大きさ（型の節の数）の上限。
const MAX_KEY_SIZE: usize = 256;
/// 検査中のインスタンスの入れ子の深さの上限。本体の検査は再帰するので、スタックを守る
/// （いくつもの関数が順に型を大きくしながら呼び合うと、関数ごとの上限だけでは深くなる）。
const MAX_DEPTH: usize = 64;

/// モジュール直下の def の、引数の型注釈と既定値。
pub(super) struct DefInfo<'a> {
    f: &'a FuncDef,
    /// 引数ごとの型注釈と、その位置。書いていないか、対応していない注釈なら None。
    anns: Vec<Option<(Type, Span)>>,
    /// 引数ごとの既定値。
    defaults: Vec<Option<DefaultValue>>,
    ret_ann: Option<(Type, Span)>,
}

#[derive(Clone)]
enum DefaultValue {
    /// 定数の型と位置。
    Const(Type, Span),
    /// 定数でないか、型注釈と合わない（診断は出した）。
    Bad,
}

/// 関数のインスタンス。
pub(super) struct Inst {
    pub(super) def: NodeId,
    /// 既定値で埋めた後の、すべての引数の型（作ったときに zonk したもの）。`force_round` で
    /// 作ったものは、決まっていない型変数を含みうる（呼び出し側と共有する）。比べるときは zonk する。
    pub(super) params: Vec<Type>,
    pub(super) ret: Type,
    /// 本体を検査したコードの slots の番号。
    pub(super) slot: usize,
    /// false なら、呼ばれない関数の検査から作った（Checked に入れない）。
    pub(super) real: bool,
    /// 戻り値の型が決まらないときに示す場所（def の名前）。
    pub(super) name_span: Span,
    /// このインスタンスを作った呼び出しの位置。本体の診断に副ラベルとして添える。
    pub(super) call: Span,
    /// その呼び出しのあるコードの slots の番号。
    pub(super) caller: usize,
}

impl<'a> Infer<'a> {
    /// モジュール直下の def の型注釈と既定値を調べる。デコレータの診断もここで出す。
    pub(super) fn collect_defs(&mut self, module: &'a Module) {
        for s in &module.body {
            let StmtKind::Def(f) = &s.kind else { continue };
            if !self.res.funcs.contains(&s.id) {
                continue;
            }
            if let Some(d) = f.decorators.first() {
                self.error(msg::unsupported("デコレータ"), d.span);
            }
            let mut anns = Vec::new();
            let mut defaults = Vec::new();
            for p in &f.params {
                let ann = p.ann.as_ref().and_then(|a| self.ann_with_span(a));
                let default = p
                    .default
                    .as_ref()
                    .map(|d| self.default_value(d, ann.as_ref()));
                anns.push(ann);
                defaults.push(default);
            }
            let ret_ann = f.ret.as_ref().and_then(|a| self.ann_with_span(a));
            let info = DefInfo {
                f,
                anns,
                defaults,
                ret_ann,
            };
            self.defs.insert(s.id, info);
        }
    }

    fn ann_with_span(&mut self, ann: &TypeExpr) -> Option<(Type, Span)> {
        self.ann_type(ann).map(|t| (t, type_expr_span(ann)))
    }

    /// 既定値は定数だけ。型注釈があれば、その型と同じであること。
    fn default_value(&mut self, d: &Expr, ann: Option<&(Type, Span)>) -> DefaultValue {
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

    /// モジュール直下の def 文。既定値の式の型をモジュール直下のコードに記録する。
    /// 入れ子の def（名前解決が報告した）は何もしない。
    pub(super) fn def_stmt(&mut self, id: NodeId, f: &FuncDef) {
        if !self.defs.contains_key(&id) {
            return;
        }
        for p in &f.params {
            if let Some(d) = &p.default
                && const_type(d).is_some()
            {
                self.expr(d);
            }
        }
    }

    // ---- 呼び出し ----

    /// 関数の呼び出し。引数を埋めて型注釈と単一化し、インスタンスを選ぶ（`Rule::UserCall`）。
    pub(super) fn infer_user_call(&mut self, e: &Expr, def: NodeId, args: &[Arg]) -> Type {
        let Some(info) = self.defs.get(&def) else {
            // 名前解決は、モジュール直下の def だけを Ref::Func にする。ここには来ない。
            return self.poison();
        };
        let (f, anns, defaults) = (info.f, info.anns.clone(), info.defaults.clone());
        let name = f.name.name.as_str();
        let names: Vec<&str> = f.params.iter().map(|p| p.name.name.as_str()).collect();
        let Some(CallArgs { pos, kw, bad }) = self.call_args(name, args, &names, Allow::Plain)
        else {
            return self.poison();
        };
        if bad {
            return self.poison();
        }
        let n = names.len();
        let given = pos.len() + kw.len();
        if pos.len() > n {
            self.error(msg::arg_count(name, n, given), e.span);
            return self.poison();
        }
        let mut filled: Vec<Option<(Type, Span)>> = vec![None; n];
        for (i, a) in pos.into_iter().enumerate() {
            filled[i] = Some(a);
        }
        for (k, t, span) in kw {
            let Some(i) = names.iter().position(|p| *p == k) else {
                continue;
            };
            if filled[i].is_some() {
                let at = keyword_span(args, &k).unwrap_or(span);
                self.error(msg::syntax(&msg::detail_arg_twice(&k)), at);
                return self.poison();
            }
            filled[i] = Some((t, span));
        }
        let mut missing = 0;
        for (slot, default) in filled.iter_mut().zip(&defaults) {
            if slot.is_some() {
                continue;
            }
            *slot = match default {
                Some(DefaultValue::Const(t, span)) => Some((t.clone(), *span)),
                Some(DefaultValue::Bad) => Some((self.poison(), e.span)),
                None => {
                    missing += 1;
                    None
                }
            };
        }
        if missing > 0 {
            self.error(msg::arg_count(name, given + missing, given), e.span);
            return self.poison();
        }
        let mut ok = true;
        let mut full = Vec::with_capacity(n);
        for ((t, span), ann) in filled.into_iter().flatten().zip(&anns) {
            if let Some((want, at)) = ann
                && !self.is_poisoned(&t)
                && let Err(err) = self.store.unify(want, &t, span)
            {
                self.mismatch(&err.left, &err.right, span, Some(*at));
                ok = false;
            }
            full.push((t, span));
        }
        if !ok {
            return self.poison();
        }
        let caller = self.cur;
        self.rule(e.id, e.span, Rule::UserCall { def, caller }, full)
    }

    /// `Rule::UserCall` を当てはめる。同じ引数の型のインスタンスがあれば選ぶ。なければ、引数の
    /// 型がすべて決まっているか、`force` なら作る。`force` の再帰の呼び出しは、作る前に、引数の型が
    /// すべて決まったインスタンスのうち、鍵の型変数を埋めれば同じになるものがあれば、鍵をその型に
    /// 決めて使う（`fitting_instance`）。実のコードは実のインスタンスだけを使う。呼ばれない関数の検査は、
    /// どちらでも使う。`caller` は呼び出しのあるコード、`span` は呼び出しの位置。
    pub(super) fn user_call_rule(
        &mut self,
        def: NodeId,
        caller: usize,
        args: &[(Type, Span)],
        span: Span,
        force: bool,
    ) -> Outcome {
        let key: Vec<Type> = args.iter().map(|(t, _)| self.store.zonk(t)).collect();
        let real = self.slots[caller].report_unresolved;
        let mut found = self.insts.iter().position(|i| {
            i.def == def
                && (i.real || !real)
                && i.params
                    .iter()
                    .map(|t| self.store.zonk(t))
                    .eq(key.iter().cloned())
        });
        if found.is_none() && !force && key.iter().any(has_var) {
            return Outcome::Wait;
        }
        if found.is_none() && force {
            found = self.fitting_instance(def, caller, real, &key, span);
        }
        let instance = match found {
            Some(i) => i,
            None => {
                let size: usize = key.iter().map(type_size).sum();
                let count = self.insts.iter().filter(|i| i.def == def).count();
                if self.signatures(def) >= MAX_INSTANCES
                    || count >= MAX_RAW_INSTANCES
                    || size > MAX_KEY_SIZE
                    || self.depth >= MAX_DEPTH
                {
                    return Outcome::Fail(Diagnostic::error(msg::unresolved(), span));
                }
                self.instantiate(def, key, real, span, caller)
            }
        };
        let ret = self.insts[instance].ret.clone();
        Outcome::Done(ret, Impl::Op(OpImpl::Call { instance }))
    }

    /// 再帰の呼び出し（`caller` のコードから呼び出しをさかのぼって、def のインスタンスがある。
    /// 相互再帰も）なら、引数の型がすべて決まった def のインスタンスのうち、鍵の型変数を埋めれば
    /// 鍵と同じになる最初のもの（同じ型変数は、どこでも同じ型で埋める）。あれば、鍵をその引数の型と
    /// 単一化して番号を返す。
    ///
    /// 再帰の呼び出しの `f([], n - 1)` の `[]` は、作るたびに新しい型変数なので、新しいインスタンスを
    /// 作ると、本体で要素の型が決まっても、また次の `[]` で作ることになる。再帰でない呼び出しには
    /// 使わない。使うと、呼び出し側のリストの要素の型を、別の場所の呼び出しの型で決めてしまう
    /// （`f(a)` が `len(a)` だけを使い、`f([1])` もあるとき、`x = []; f(x); g(x)` の x が
    /// `list[int]` になり、後の g の `append("s")` が誤りになる）。
    fn fitting_instance(
        &mut self,
        def: NodeId,
        caller: usize,
        real: bool,
        key: &[Type],
        span: Span,
    ) -> Option<usize> {
        if !self.in_call_chain(caller, def) {
            return None;
        }
        let i = self.insts.iter().position(|i| {
            // 実のコードは実のインスタンスだけを使う（found と同じ）。
            if i.def != def || (real && !i.real) {
                return false;
            }
            let params: Vec<Type> = i.params.iter().map(|t| self.store.zonk(t)).collect();
            let mut filled = HashMap::new();
            !params.iter().any(has_var)
                && key
                    .iter()
                    .zip(&params)
                    .all(|(k, p)| fits(k, p, &mut filled))
        })?;
        for (k, p) in key.iter().zip(&self.insts[i].params) {
            // fits が確かめたので失敗しない。
            let _ = self.store.unify(k, p, span);
        }
        Some(i)
    }

    /// slots の slot 番目のコードか、それを作った呼び出しをさかのぼったコードに、def のインスタンスが
    /// あるか（`call_labels` と同じようにたどる）。
    fn in_call_chain(&self, mut slot: usize, def: NodeId) -> bool {
        while let Some(i) = self.insts.iter().position(|i| i.slot == slot) {
            if self.insts[i].def == def {
                return true;
            }
            slot = self.insts[i].caller;
        }
        false
    }

    /// def のインスタンスの、引数の型（zonk したもの）の種類の数。
    fn signatures(&self, def: NodeId) -> usize {
        let mut seen: Vec<Vec<Type>> = Vec::new();
        for i in self.insts.iter().filter(|i| i.def == def) {
            let params: Vec<Type> = i.params.iter().map(|t| self.store.zonk(t)).collect();
            if !seen.contains(&params) {
                seen.push(params);
            }
        }
        seen.len()
    }

    /// def に、引数の型がまだ決まらないインスタンスがあるか（`force_round` が使う）。
    pub(super) fn has_open_instance(&self, def: NodeId) -> bool {
        self.insts
            .iter()
            .any(|i| i.def == def && i.params.iter().any(|t| has_var(&self.store.zonk(t))))
    }

    /// インスタンスを作り、本体を検査する。インスタンスの番号を返す。`call` は作った呼び出しの
    /// 位置で、`caller` はその呼び出しのあるコード。
    ///
    /// 本体の検査で出た診断には、この呼び出しの副ラベルを添える。入れ子のインスタンスの診断も
    /// ここを通るので、呼び出しが内から順に並ぶ。呼び出しのあるコードがインスタンスなら、その
    /// 呼び出しは、外の instantiate か、制約を解いた solve_round が添える。
    fn instantiate(
        &mut self,
        def: NodeId,
        params: Vec<Type>,
        real: bool,
        call: Span,
        caller: usize,
    ) -> usize {
        let slot = self.slots.len();
        self.slots.push(Slot::new(real));
        let ret = self.store.fresh();
        let i = self.insts.len();
        self.insts.push(Inst {
            def,
            params: params.clone(),
            ret: ret.clone(),
            slot,
            real,
            name_span: self.defs[&def].f.name.span,
            call,
            caller,
        });
        let from = self.diags.len();
        self.check_body(def, slot, &params, &ret);
        let label = (call, self.call_label(i));
        self.add_call_labels(from, &[label]);
        i
    }

    /// i 番目のインスタンスを作った呼び出しの副ラベルの文言。
    fn call_label(&self, i: usize) -> String {
        let args: Vec<String> = self.insts[i]
            .params
            .iter()
            .map(|t| self.display(t))
            .collect();
        msg::call_site(&args)
    }

    /// slots の slot 番目のコードがインスタンスなら、それを作った呼び出しと、その呼び出しの
    /// あるコードを作った呼び出し…を、内から順に。呼び出しのあるコードは、そのインスタンスより
    /// 前に作ったコードなので、たどると終わる。
    pub(super) fn call_labels(&self, mut slot: usize) -> Vec<(Span, String)> {
        let mut out = Vec::new();
        while let Some(i) = self.insts.iter().position(|i| i.slot == slot) {
            out.push((self.insts[i].call, self.call_label(i)));
            slot = self.insts[i].caller;
        }
        out
    }

    /// from 番目からの診断に、呼び出しの副ラベルを足す。同じ位置のラベルがあれば足さない
    /// （再帰で型が大きくなるインスタンスは、同じ呼び出しから作られる）。
    pub(super) fn add_call_labels(&mut self, from: usize, labels: &[(Span, String)]) {
        for d in &mut self.diags[from..] {
            for (span, text) in labels {
                d.push_label(*span, text.clone());
            }
        }
    }

    /// 関数の本体を、slots の slot 番目のコードとして検査する。
    fn check_body(&mut self, def: NodeId, slot: usize, params: &[Type], ret: &Type) {
        let info = &self.defs[&def];
        let (f, ret_ann) = (info.f, info.ret_ann.clone());
        let saved = (self.cur, self.ret.replace(ret.clone()));
        let saved_return = std::mem::replace(&mut self.saw_return, false);
        self.cur = slot;
        self.depth += 1;
        if let Some((t, at)) = ret_ann {
            // ret は新しい型変数なので失敗しない。
            let _ = self.store.unify(ret, &t, at);
        }
        for (p, t) in f.params.iter().zip(params) {
            if let Some(Ref::Var(v)) = self.res.refs.get(&p.name.id).copied() {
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
        (self.cur, self.ret) = saved;
        self.saw_return = saved_return;
        self.depth -= 1;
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
        // 呼ばれない関数の検査（引数が新しい型変数）で戻り値の型が決まっていなければ、None に
        // しない。`return x` の x の型を None に決めてしまい、誤りでないものを誤りにする。
        // 引数の型が決まらないまま作った実のインスタンス（`force_round`）は、生成するコードなので
        // None にする（しないと、後で決まった戻り値の型の関数が、値を返さずに終わる）。
        let open = !self.slots[self.cur].report_unresolved
            && params.iter().any(|t| has_var(&self.store.zonk(t)));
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

    // ---- 呼ばれない関数 ----

    /// インスタンスが1つもない関数を、診断だけのために1回検査する。引数は新しい型変数
    /// （型注釈があればその型）。最後に、既定の型を入れずに制約を解き直す。
    pub(super) fn check_uncalled(&mut self) {
        for def in self.res.funcs.clone() {
            let Some(info) = self.defs.get(&def) else {
                continue;
            };
            if self.insts.iter().any(|i| i.def == def) {
                continue;
            }
            let anns = info.anns.clone();
            let params: Vec<Type> = anns
                .into_iter()
                .map(|a| match a {
                    Some((t, _)) => t,
                    None => self.store.fresh(),
                })
                .collect();
            let slot = self.slots.len();
            self.slots.push(Slot::new(false));
            let ret = self.store.fresh();
            self.check_body(def, slot, &params, &ret);
        }
        while self.solve_round(None) {}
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

/// 型の節の数。
fn type_size(t: &Type) -> usize {
    match t {
        Type::Tuple(items) => 1 + items.iter().map(type_size).sum::<usize>(),
        Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => 1 + type_size(t),
        Type::Dict(k, v) => 1 + type_size(k) + type_size(v),
        Type::Func(ps, r) => 1 + ps.iter().map(type_size).sum::<usize>() + type_size(r),
        Type::Var(_) | Type::Int | Type::Float | Type::Bool | Type::Str | Type::None => 1,
    }
}

/// 型 k の型変数を埋めれば、型変数のない型 p と同じになるか。埋めた型を `filled` に足す
/// （すでに埋めた型変数は、同じ型のときだけ合う）。k は zonk したもの。
fn fits(k: &Type, p: &Type, filled: &mut HashMap<TyVar, Type>) -> bool {
    match (k, p) {
        (Type::Var(v), _) => match filled.get(v) {
            Some(t) => t == p,
            None => {
                filled.insert(*v, p.clone());
                true
            }
        },
        (Type::Tuple(a), Type::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| fits(x, y, filled))
        }
        (Type::List(a), Type::List(b))
        | (Type::Set(a), Type::Set(b))
        | (Type::VarTuple(a), Type::VarTuple(b))
        | (Type::Iter(a), Type::Iter(b)) => fits(a, b, filled),
        (Type::Dict(a, b), Type::Dict(c, d)) => fits(a, c, filled) && fits(b, d, filled),
        (Type::Func(a, r), Type::Func(b, s)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| fits(x, y, filled))
                && fits(r, s, filled)
        }
        _ => k == p,
    }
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
fn keyword_span(args: &[Arg], name: &str) -> Option<Span> {
    args.iter().find_map(|a| match a {
        Arg::Keyword(k, _) if k.name == name => Some(k.span),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::super::Infer;
    use super::super::tests::{errs, run, show, text_of, types, walk_stmts};
    use super::MAX_RAW_INSTANCES;
    use crate::diag::Diagnostic;
    use crate::sema::checked::{Checked, OpImpl};
    use crate::sema::resolve::resolve;
    use crate::sema::types::Type;
    use crate::source::SourceFile;
    use crate::syntax::ast::*;
    use crate::syntax::parser::parse;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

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
            .expect("インスタンスの def がない")
    }

    /// インスタンスを作った順に `名前(引数の型, ...) -> 戻り値の型` を改行でつなぐ。
    fn funcs(src: &str) -> String {
        let (_, m, c) = checked(src);
        c.instances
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
    /// Some(i) なら i 番目のインスタンスから探す。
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
            Some(i) => &c.instances[i].body,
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

    fn call(instance: usize) -> Option<OpImpl> {
        Some(OpImpl::Call { instance })
    }

    // ---- 計画のテスト ----

    #[test]
    fn instances_per_call() {
        assert_eq!(
            funcs("def f(x):\n  return x + 1\nprint(f(1), f(1.5))\n"),
            "f(int) -> int\nf(float) -> float"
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
    fn instance_diagnostics_show_the_call() {
        // 本体の診断に、インスタンスを作った呼び出しを添える（同じ型の2回目の呼び出しではない）。
        assert_eq!(
            side_labels("def f(x):\n  return x + 1\nf(1)\nf(\"a\")\nf(\"b\")\n"),
            vec![label("f(\"a\")", "ここで呼んでいます（引数：str）")]
        );
        // 引数のない関数。既定値で埋めた引数も、インスタンスの引数として示す。
        assert_eq!(
            side_labels("def f():\n  return 1 + \"a\"\nf()\n"),
            vec![label("f()", "ここで呼んでいます")]
        );
        assert_eq!(
            side_labels("def f(a, b=\"s\"):\n  return a + b\nf(1)\n"),
            vec![label("f(1)", "ここで呼んでいます（引数：int, str）")]
        );
        // 後で解いた制約の診断にも添える（f(n - 1) の型は、return 0 の後で決まる）。
        assert_eq!(
            side_labels(
                "def f(n):\n  if n > 0:\n    return f(n - 1) + \"a\"\n  return 0\nprint(f(3))\n"
            ),
            vec![label("f(3)", "ここで呼んでいます（引数：int）")]
        );
        // 後で解いた呼び出しで作ったインスタンスと、その呼び出しのあるインスタンス。
        assert_eq!(
            side_labels(
                "def g(x):\n  return -x\ndef f(n):\n  if n > 0:\n    return g(f(n - 1))\n  return \"s\"\nf(2)\n"
            ),
            vec![
                label("g(f(n - 1))", "ここで呼んでいます（引数：str）"),
                label("f(2)", "ここで呼んでいます（引数：int）")
            ]
        );
        // 関数の最後まで到達するときの診断にも。
        assert_eq!(
            side_labels("def q(x):\n  if x > 0:\n    return 1\nq(1)\n"),
            vec![label("q(1)", "ここで呼んでいます（引数：int）")]
        );
        // 呼ぶたびに型が大きくなる再帰は、同じ呼び出しのラベルを重ねない。
        assert_eq!(
            side_labels(
                "def f(x, n):\n  if n == 0:\n    return 0\n  return f((x,), n - 1)\nprint(f(1, 3))\n"
            ),
            vec![label("f(1, 3)", "ここで呼んでいます（引数：int, int）")]
        );
        // 呼ばれない関数の検査の診断には、呼び出しがない。
        assert_eq!(side_labels("def u():\n  return 1 + \"a\"\n"), vec![]);
    }

    #[test]
    fn diagnostics_only_check_does_not_guess() {
        // 呼ばれない関数の引数の型は決めない。既定の型（int・str）を入れて誤りを作らない。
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
        // 呼ばれない関数から呼んだ関数も検査するが、インスタンスには入れない。
        assert_eq!(
            errs("def g(x):\n  return x\ndef f():\n  return g(1) + \"a\"\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        assert_eq!(
            funcs("def g(x):\n  return x\ndef f():\n  return g(1)\nprint(1)\n"),
            ""
        );
        // そのインスタンスの引数の型は決まっているので、最後まで到達すれば None を返す。
        assert_eq!(
            errs("def g(x):\n  print(x)\ndef f():\n  return g(1) + 1\n"),
            vec!["+ は None と int の組み合わせに使えません"]
        );
        assert_eq!(
            funcs("def g(x):\n  return x\nprint(g(1))\ndef f():\n  return g(1)\n"),
            "g(int) -> int"
        );
        // 呼ばれない関数でも、型注釈のある引数はその型で検査する。
        assert_eq!(
            errs("def f(x: int):\n  return x + \"a\"\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        // 引数の誤りで呼び出しが毒になった関数も、診断だけのために検査する。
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
        let want = vec!["関数を値として使うことにはまだ対応していません"];
        assert_eq!(errs("def f():\n  return 1\ng = f\n"), want);
        assert_eq!(errs("def f():\n  return 1\nprint(f)\n"), want);
        assert_eq!(errs("def f(x):\n  return x\nprint(f(f))\n"), want);
        // 関数の本体の中でも（インスタンスごとに検査しても1回）。
        assert_eq!(
            errs("def f():\n  return 1\ndef g(x):\n  print(f)\ng(1)\ng(2.5)\n"),
            want
        );
    }

    #[test]
    fn keyword_arguments_and_defaults() {
        // 位置引数、名前つき引数、既定値の順に埋める。
        assert_eq!(
            funcs("def k(a, b=2.5, c=\"s\"):\n  return c\nprint(k(1, c=5), k(1))\n"),
            "k(int, float, int) -> int\nk(int, float, str) -> str"
        );
        assert_eq!(
            funcs("def k(a, b=2.5, c=\"s\"):\n  return c\nprint(k(c=5, a=1))\n"),
            "k(int, float, int) -> int"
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
            funcs("def n(x=-1, y=-2.5, z=None, b=True):\n  return x * y\nprint(n())\n"),
            "n(int, float, None, bool) -> float"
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
    fn two_instances_and_call_indices() {
        let src = "def f(x):\n  return x\na = f(1)\nb = f(2.5)\nc = f(3)\n";
        assert_eq!(funcs(src), "f(int) -> int\nf(float) -> float");
        assert_eq!(op_at(src, None, "f(1)"), call(0));
        assert_eq!(op_at(src, None, "f(2.5)"), call(1));
        assert_eq!(op_at(src, None, "f(3)"), call(0));
        // インスタンスの本体の変数は、インスタンスごとの型。
        let (_, _, c) = checked(src);
        let xs: Vec<Vec<&Type>> = c
            .instances
            .iter()
            .map(|i| i.body.var_types.values().collect())
            .collect();
        assert_eq!(xs, vec![vec![&Type::Int], vec![&Type::Float]]);
        // 再帰の呼び出しは、検査中のインスタンスを指す。
        let src =
            "def fact(n):\n  if n == 0:\n    return 1\n  return n * fact(n - 1)\nprint(fact(10))\n";
        assert_eq!(op_at(src, Some(0), "fact(n - 1)"), call(0));
        assert_eq!(op_at(src, None, "fact(10)"), call(0));
        // 本体の中で別の関数を呼ぶ。後で定義した関数も呼べる。
        let src = "def g():\n  return h(1)\ndef h(x):\n  return x\nprint(g())\n";
        assert_eq!(funcs(src), "g() -> int\nh(int) -> int");
        assert_eq!(op_at(src, Some(0), "h(1)"), call(1));
    }

    #[test]
    fn locals_and_globals() {
        assert_eq!(
            funcs("def f(x):\n  y = x\n  return y\nprint(f(1), f(\"a\"))\n"),
            "f(int) -> int\nf(str) -> str"
        );
        let want = vec!["cnt は int の変数なので、str は入れられません"];
        assert_eq!(
            errs("cnt = 0\ndef inc():\n  global cnt\n  cnt = \"a\"\ninc()\n"),
            want
        );
        // 呼ばれない関数でも、モジュールの変数の型は同じ。
        assert_eq!(
            errs("cnt = 0\ndef inc():\n  global cnt\n  cnt = \"a\"\n"),
            want
        );
    }

    #[test]
    fn deep_recursion_terminates() {
        // 呼ぶたびに型が大きくなる再帰は、インスタンスが限りなく増えるので止める。
        assert_eq!(
            errs(
                "def f(x, n):\n  if n == 0:\n    return 0\n  return f((x,), n - 1)\nprint(f(1, 3))\n"
            ),
            vec!["型が決まりません"]
        );
        let ds = errs(
            "def f(x, n):\n  if n == 0:\n    return 0\n  return g((x, x), n - 1)\ndef g(x, n):\n  return f((x, 1), n)\nprint(f(1, 3))\n",
        );
        assert!(
            !ds.is_empty() && ds.iter().all(|d| d == "型が決まりません"),
            "{ds:?}"
        );
        let ds = errs(
            "def f(x, n):\n  if n == 0:\n    return 0\n  return f((x, x), n - 1) + f(((x,),), n - 1)\nprint(f(1, 3))\n",
        );
        assert!(
            !ds.is_empty() && ds.iter().all(|d| d == "型が決まりません"),
            "{ds:?}"
        );
        // 3つの関数が順に型を大きくする（関数ごとの上限より先に、入れ子の深さの上限で止まる）。
        assert_eq!(
            errs(
                "def f(x, n):\n  if n == 0:\n    return 0\n  return g((x,), n - 1)\ndef g(x, n):\n  return h((x,), n)\ndef h(x, n):\n  return f((x,), n)\nprint(f(1, 3))\n"
            ),
            vec!["型が決まりません"]
        );
        // 本体の検査は再帰するので、入れ子の深さに上限がある。上限までは通る。
        let chain = |n: usize| {
            let mut src = String::new();
            for i in 0..n {
                src.push_str(&format!("def f{i}(x):\n  return f{}(x) + 1\n", i + 1));
            }
            src + &format!("def f{n}(x):\n  return x\nprint(f0(1))\n")
        };
        assert_eq!(errs(&chain(40)), Vec::<String>::new());
        assert_eq!(errs(&chain(300)), vec!["型が決まりません"]);
        // 引数の型がまだ決まっていない呼び出しは、決まるまで待つ（インスタンスを増やさない）。
        assert_eq!(
            funcs("def f(n):\n  if n > 0:\n    return f(f(n - 1))\n  return 0\nprint(f(3))\n"),
            "f(int) -> int"
        );
        assert_eq!(
            funcs("def f(n):\n  x = f(n - 1) + 1\n  return f(x)\nprint(f(1))\n"),
            "f(int) -> int"
        );
        assert_eq!(errs("def f(x):\n  return f(x + 1)\n"), Vec::<String>::new());
        assert_eq!(
            errs("def f(x):\n  return g((x,))\ndef g(y):\n  return f(y)\n"),
            Vec::<String>::new()
        );
        // 型の決まった相互再帰は、同じインスタンスに戻る。
        assert_eq!(
            funcs(
                "def f(n):\n  if n == 0:\n    return 0\n  return g(n - 1)\ndef g(n):\n  return h(n) + f(n)\ndef h(n):\n  return f(n)\nprint(f(5))\n"
            ),
            "f(int) -> int\ng(int) -> int\nh(int) -> int"
        );
    }

    /// check と同じ順に、モジュール直下をたどって制約を解き、作ったインスタンスの数（まとめる前）を
    /// 返す。
    fn raw_instances(src: &str) -> usize {
        let file = SourceFile::new("t.pto", src);
        let (m, _) = parse(&file);
        let (res, _) = resolve(&m, &file);
        let mut inf = Infer::new(res);
        inf.collect_defs(&m);
        inf.stmts(&m.body);
        inf.solve(None);
        inf.insts.len()
    }

    #[test]
    fn forced_calls_terminate() {
        // 型の決まらない引数（`[]`）で再帰する関数。作るインスタンスが、本体でどれも同じ引数の型に
        // 決まっても（a の要素の型が、決まらない g の要素の型と結びつく）、数の上限で止まる。
        // 止まらなければ、時間切れで失敗する（テストを止まらなくしない）。
        let src = "g = []\ndef f(a, n):\n    if len(g) > 0:\n        a.append(g[0])\n    if n > 0:\n        f([], n - 1)\n    return\nx = []\nf(x, 2)\nprint(x)\n";
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _ = tx.send((errs(src), raw_instances(src)));
        });
        let (ds, n) = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("型推論が止まらない");
        assert_eq!(ds, vec!["型が決まりません"]);
        assert_eq!(n, MAX_RAW_INSTANCES);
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
        assert_eq!(types("def no():\n  exit()\nx = no()\n"), "x: None");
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
            "f(int) -> int\nno() -> None"
        );
        assert_eq!(
            funcs("def g():\n  return 1\ndef no():\n  g()\n  exit()\nno()\n"),
            "no() -> None\ng() -> int"
        );
        // return があれば None にしない（戻り値の型は、後で解く制約で決まることがある）。
        assert_eq!(
            funcs(
                "def f(n):\n  if n > 0:\n    return g(n) * 2\n  exit()\ndef g(n):\n  return f(n - 1) // 2\nprint(f(3))\n"
            ),
            "f(int) -> int\ng(int) -> int"
        );
        // 呼ばれない関数の検査でも。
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
                "def chmin(a, b):\n  if b < a:\n    return b\n  return a\nprint(chmin(3, 1), chmin(2.5, 1.5), chmin(\"b\", \"a\"))\n"
            ),
            "chmin(int, int) -> int\nchmin(float, float) -> float\nchmin(str, str) -> str"
        );
    }

    #[test]
    fn other_defs_are_skipped_quietly() {
        // 入れ子の def は名前解決が報告した。
        assert_eq!(
            errs("def f():\n  def g():\n    pass\n  return 1\nprint(f())\n"),
            vec!["入れ子の def にはまだ対応していません"]
        );
        assert_eq!(
            errs("c = 1\nif c:\n  def g(a=[]):\n    pass\n"),
            vec!["入れ子の def にはまだ対応していません"]
        );
        // 同じ名前の2つ目の def は、呼ばれない関数として検査する。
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
