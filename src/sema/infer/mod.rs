//! 型推論。式は expr.rs、文は stmt.rs、関数（呼び出しごとのインスタンス）は func.rs、
//! コンテナのリテラル・添字・代入の左辺は container.rs、メソッドは method.rs。
//!
//! モジュールを上から順にたどり、式ごとに型を決めて、今たどっているコードの `Body` に書く。
//! 演算子や組み込み関数の引数の型がその時点でまだ変数なら、制約（`Deferred`）として保留し、
//! たどり終えた後に `solve` で解き直す。
//!
//! 順番：def の引数の型注釈と既定値 → モジュール直下（呼び出しのたびにインスタンスを作って本体を
//! 検査する）→ `solve`（引数の型が決まらない呼び出しのインスタンスを作り、既定の型を入れ、空の
//! リテラルの要素を int にする）→ unresolved → 呼ばれない関数の、診断だけのための検査（既定の型は
//! 入れない）。
//!
//! 診断を出した式の型は「毒」の型変数にする。毒の型を使う演算は診断を重ねず、毒の型が
//! 最後まで決まらなくても `unresolved` を出さない（1つの誤りに診断は1つ）。

mod container;
mod expr;
mod func;
mod method;
mod stmt;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use crate::diag::{Diagnostic, has_errors};
use crate::msg;
use crate::sema::builtins::Builtin;
use crate::sema::checked::{Body, Checked, CmpImpl, Instance, OpImpl};
use crate::sema::resolve::{Owner, Resolution, VarId, VarKind, resolve};
use crate::sema::types::{TyVar, Type, TypeStore};
use crate::source::{SourceFile, Span};
use crate::syntax::ast::{BinOp, CmpOp, Module, NodeId, UnaryOp};

/// 名前解決と型推論をする。エラーがあれば None。診断は主ラベルの位置の順に並べる。
///
/// 返す診断は名前解決と型推論のものだけで、構文解析の診断は含まない。構文の診断がある構文木
/// でも、型推論が困らなければ Some(Checked) を返すことがある（`a if c else b` の習慣の注意など）。
/// 呼ぶ側は、構文の診断にエラーがあれば Checked を使わないこと。構文のエラーで壊れた式
/// （`ExprKind::Error` など）が残っていれば None を返し、診断は足さない。
pub fn check(module: &Module, src: &SourceFile) -> (Option<Checked>, Vec<Diagnostic>) {
    let (res, mut diags) = resolve(module, src);
    let mut inf = Infer::new(res);
    inf.collect_defs(module);
    inf.stmts(&module.body);
    inf.solve(None);
    inf.report_unresolved();
    // 呼ばれない関数の検査は、unresolved を出した後に行う。この検査が実のコードの決まらない
    // 型変数を決めてしまっても、unresolved を見逃さないため。
    inf.check_uncalled();
    diags.append(&mut inf.diags);
    let mut checked = None;
    // 毒は、どこかで診断を出した式にだけ作る。構文の診断は diags に入らないので、毒が
    // あれば構文のエラーがある。そのときは unresolved を足さずに None を返す。
    if !has_errors(&diags) && inf.poison.is_empty() {
        match inf.into_checked() {
            Ok(c) => checked = Some(c),
            Err(span) => diags.push(Diagnostic::error(msg::unresolved(), span)),
        }
    }
    (checked, sort_unique(diags))
}

/// 主ラベルの位置の順に並べ（同じ位置なら出した順）、文言と主ラベルの位置が同じ診断は1つにする。
fn sort_unique(mut diags: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diags.sort_by_key(|d| d.primary_span().start);
    let mut seen = HashSet::new();
    diags.retain(|d| seen.insert((d.message.clone(), d.primary_span())));
    diags
}

/// 1つのコード（モジュール直下、関数のインスタンス、呼ばれない関数の検査）の検査結果と、途中の情報。
pub(super) struct Slot {
    pub(super) body: Body,
    /// 型を記録した式と位置（記録した順）。unresolved の診断に使う。
    order: Vec<(NodeId, Span)>,
    /// 比較の式の id → 段ごとの結果。すべて決まったら ops に入れる。
    stages: HashMap<NodeId, Vec<Option<CmpImpl>>>,
    /// true なら実のコード（モジュール直下と、そこから呼んだインスタンス）。false なら、呼ばれない
    /// 関数の、診断だけのための検査。このコードの式には unresolved を出さず、ここからの呼び出しで
    /// 作るインスタンスも Checked に入れない。
    pub(super) report_unresolved: bool,
}

impl Slot {
    pub(super) fn new(report_unresolved: bool) -> Slot {
        Slot {
            body: Body::default(),
            order: Vec::new(),
            stages: HashMap::new(),
            report_unresolved,
        }
    }
}

/// 引数の型が決まってから当てはめる規則。
#[derive(Clone, Debug)]
pub(super) enum Rule {
    Unary(UnaryOp),
    Binary(BinOp),
    /// 比較の連鎖の、i 番目の段。
    Stage(CmpOp, usize),
    /// 引数は、両辺を単一化した型1つ。`&&` と `||` を使えるかだけを決める。
    AndOr,
    /// 引数は対象と添字。
    Index(IndexLit, Access),
    /// 引数は繰り返すもの1つ。結果は要素の型（`elem_of`）。
    Elem,
    /// `x op= v`。引数は代入先と値。リストの `+=`・`*=` はその場で変える（ListExtend・
    /// ListRepeatInPlace）。ほかは `Binary` と同じ。
    AugAssign(BinOp),
    /// 引数の型で中身を選ぶ組み込み関数（1引数の int・float・abs・len・pow・divmod・min・max）。
    /// min と max の引数は、すべての引数を単一化した型1つ。
    Call(Builtin),
    /// 関数の呼び出し。引数は、既定値で埋めた後のすべての引数。型がすべて決まったら
    /// インスタンスを選ぶ（なければ作る）。`caller` は、呼び出しのあるコードの slots の番号。
    UserCall {
        def: NodeId,
        caller: usize,
    },
    /// メソッドの呼び出し `受け手.name(...)`。引数は、受け手、位置引数、名前つき引数（`kws` の順）。
    /// 受け手の型の外側が決まるまで待つ（ほかの引数は、決まっていなくても当てはめる）。
    Method {
        name: String,
        kws: Vec<String>,
    },
    /// `受け手.sort()` の要素を並べられるか。引数は受け手と、メソッドの呼び出しの結果。どちらの
    /// 先頭も決まり、要素の型がすべて決まってから確かめる（sort の値の None は、メソッドの呼び出しが
    /// 先に決める）。ops には書かない。
    Sortable,
}

/// 添字をどう使うか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    Read,
    /// 代入の左辺（`a[i] = v`、`a[i] += v`）。
    Store,
    /// `del a[i]`。
    Del,
}

/// 添字の式が整数リテラル（負も可）かどうか。
#[derive(Clone, Copy, Debug)]
pub(super) enum IndexLit {
    Int(i64),
    /// 64 ビットに収まらない（診断はリテラルが出した）。
    TooBig,
    NotLiteral,
}

/// 保留した制約。解けたら、結果の型を `result` と単一化し、`body` の ops に書く。
struct Deferred {
    body: usize,
    /// ops に書く式か文の id。`Rule::Elem` は書かないので None。
    id: Option<NodeId>,
    span: Span,
    rule: Rule,
    args: Vec<(Type, Span)>,
    result: Type,
}

/// 規則を当てはめた結果。
pub(super) enum Outcome {
    Done(Type, Impl),
    /// 引数の型がまだ決まっていない。
    Wait,
    Fail(Diagnostic),
    /// 診断はほかで出した。結果は毒にする。
    Silent,
}

pub(super) enum Impl {
    Op(OpImpl),
    /// 比較の i 番目の段。
    Stage(usize, CmpImpl),
    /// ops に書くものはない（`Rule::Elem`）。
    None,
}

pub(super) struct Infer<'a> {
    pub(super) res: Resolution,
    pub(super) store: TypeStore,
    pub(super) diags: Vec<Diagnostic>,
    /// `VarKind::Global` の変数の型。どのコードからも同じ型。
    globals: HashMap<VarId, Type>,
    /// 0 はモジュール直下。Task 9 はインスタンスごとに足す。
    pub(super) slots: Vec<Slot>,
    /// 今たどっているコードの slots の番号。
    pub(super) cur: usize,
    pending: Vec<Deferred>,
    /// 毒の型変数。代表が決まっていなければ、その代表も毒とみなす。1つでもあれば
    /// Checked を作らない。
    poison: Vec<TyVar>,
    /// モジュール直下の def（def 文の id → 引数の型注釈と既定値）。
    defs: HashMap<NodeId, func::DefInfo<'a>>,
    /// 作ったインスタンス（作った順）。番号は `OpImpl::Call` の番号。
    insts: Vec<func::Inst>,
    /// 今検査している関数の戻り値の型。モジュール直下では None。
    ret: Option<Type>,
    /// 今検査している関数の本体の入れ子の深さ。
    depth: usize,
    /// 今検査している関数の本体で return を見たか。
    saw_return: bool,
    /// 空のリテラル（`[]`）と、繰り返した空のタプル（`for x in ():`）の要素の型変数と、その
    /// 位置。最後まで決まらなければ `elem_default_round` が int にする。
    pub(super) empty_elems: Vec<(Type, Span)>,
}

impl<'a> Infer<'a> {
    pub(super) fn new(res: Resolution) -> Infer<'a> {
        Infer {
            res,
            store: TypeStore::new(),
            diags: Vec::new(),
            globals: HashMap::new(),
            slots: vec![Slot::new(true)],
            cur: 0,
            pending: Vec::new(),
            poison: Vec::new(),
            defs: HashMap::new(),
            insts: Vec::new(),
            ret: None,
            depth: 0,
            saw_return: false,
            empty_elems: Vec::new(),
        }
    }

    pub(super) fn error(&mut self, message: String, span: Span) {
        self.diags.push(Diagnostic::error(message, span));
    }

    /// まだ対応していない書き方。診断を出し、毒の型を返す。
    pub(super) fn unsupported(&mut self, what: &str, span: Span) -> Type {
        self.error(msg::unsupported(what), span);
        self.poison()
    }

    pub(super) fn display(&self, t: &Type) -> String {
        self.store.display(t)
    }

    /// 型が合わない。主ラベルは `at`（actual を使った場所）、副ラベルは `origin`（expected が決まった場所）。
    pub(super) fn mismatch(
        &mut self,
        expected: &Type,
        actual: &Type,
        at: Span,
        origin: Option<Span>,
    ) {
        let d = self.mismatch_diag(expected, actual, at, origin);
        self.diags.push(d);
    }

    /// `mismatch` の診断を作る（出さない）。
    pub(super) fn mismatch_diag(
        &self,
        expected: &Type,
        actual: &Type,
        at: Span,
        origin: Option<Span>,
    ) -> Diagnostic {
        let (e, a) = (self.display(expected), self.display(actual));
        let mut d = Diagnostic::error(msg::type_mismatch(&e, &a), at)
            .primary_label(msg::type_mismatch_primary(&a));
        if let Some(o) = origin {
            d = d.label(o, msg::type_mismatch_secondary(&e));
        }
        d
    }

    // ---- 毒 ----

    pub(super) fn poison(&mut self) -> Type {
        let t = self.store.fresh();
        self.mark_poison(&t);
        t
    }

    /// t の中のまだ決まっていない型変数を毒にする。
    pub(super) fn mark_poison(&mut self, t: &Type) {
        let mut vs = Vec::new();
        self.unbound(t, &mut vs);
        self.poison.extend(vs);
    }

    /// t の中に、まだ決まっていない毒の型変数があるか。
    pub(super) fn is_poisoned(&self, t: &Type) -> bool {
        if self.poison.is_empty() {
            return false;
        }
        let mut vs = Vec::new();
        self.unbound(t, &mut vs);
        !vs.is_empty() && self.poison_roots().iter().any(|p| vs.contains(p))
    }

    fn poison_roots(&self) -> Vec<TyVar> {
        self.poison
            .iter()
            .filter_map(|p| match self.store.resolve(&Type::Var(*p)) {
                Type::Var(r) => Some(r),
                _ => None,
            })
            .collect()
    }

    /// まだ決まっていない型変数（の代表）を集める。
    fn unbound(&self, t: &Type, out: &mut Vec<TyVar>) {
        match self.store.resolve(t) {
            Type::Var(v) if !out.contains(&v) => out.push(v),
            Type::Var(_) => {}
            Type::Tuple(items) => {
                for i in &items {
                    self.unbound(i, out);
                }
            }
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => {
                self.unbound(&t, out)
            }
            Type::Dict(k, v) => {
                self.unbound(&k, out);
                self.unbound(&v, out);
            }
            Type::Func(ps, r) => {
                for p in &ps {
                    self.unbound(p, out);
                }
                self.unbound(&r, out);
            }
            Type::Int | Type::Float | Type::Bool | Type::Str | Type::None => {}
        }
    }

    // ---- 記録 ----

    /// 今のコードに式の型を記録し、その型を返す。
    pub(super) fn record(&mut self, id: NodeId, span: Span, t: Type) -> Type {
        let slot = &mut self.slots[self.cur];
        slot.body.expr_types.insert(id, t.clone());
        slot.order.push((id, span));
        t
    }

    pub(super) fn put_op(&mut self, id: NodeId, op: OpImpl) {
        self.put_impl(self.cur, Some(id), Impl::Op(op));
    }

    fn put_impl(&mut self, body: usize, id: Option<NodeId>, imp: Impl) {
        let slot = &mut self.slots[body];
        match (imp, id) {
            (Impl::Op(op), Some(id)) => {
                slot.body.ops.insert(id, op);
            }
            (Impl::Stage(i, c), Some(id)) => {
                if let Some(stages) = slot.stages.get_mut(&id) {
                    stages[i] = Some(c);
                }
            }
            (Impl::None, _) => {}
            (_, None) => unreachable!("ops に書く規則には id がある"),
        }
    }

    /// 段が n 個の比較を始める。
    pub(super) fn begin_compare(&mut self, id: NodeId, n: usize) {
        self.slots[self.cur].stages.insert(id, vec![None; n]);
    }

    /// 変数の型。初めて使うときに型変数を作る。モジュールの変数はどのコードからも同じ型、
    /// 関数の変数は今のコード（インスタンス）ごとの型。
    pub(super) fn var_type(&mut self, v: VarId) -> Type {
        let info = &self.res.vars[v.0 as usize];
        let slot = match (info.kind, info.owner) {
            (VarKind::Global, _) => None,
            (_, Owner::Module) => Some(0),
            (_, Owner::Def(_)) => Some(self.cur),
        };
        let known = match slot {
            None => self.globals.get(&v),
            Some(s) => self.slots[s].body.var_types.get(&v),
        };
        if let Some(t) = known {
            return t.clone();
        }
        let t = self.store.fresh();
        match slot {
            None => self.globals.insert(v, t.clone()),
            Some(s) => self.slots[s].body.var_types.insert(v, t.clone()),
        };
        t
    }

    // ---- 制約 ----

    /// 規則を当てはめる。引数の型がまだ決まっていなければ保留し、結果の型変数を返す。
    /// 引数が毒なら、診断を出さずに毒を返す。
    pub(super) fn rule(
        &mut self,
        id: NodeId,
        span: Span,
        rule: Rule,
        args: Vec<(Type, Span)>,
    ) -> Type {
        self.rule_at(Some(id), span, rule, args)
    }

    /// 繰り返したときの要素の型。先頭がまだ変数なら `Rule::Elem` として保留する。要素の型は
    /// `list[T]`・`set[T]`・`tuple[T, ...]`・`Iterator[T]` は T、`dict[K, V]` は K、`str` は
    /// `str`、決まった長さのタプルは要素の型をすべて単一化した型。それ以外（と、単一化できない
    /// タプル）は `not_iterable` を出し、毒を返す。`span` は繰り返すものの位置。
    pub(super) fn elem_of(&mut self, iterable: &Type, span: Span) -> Type {
        self.rule_at(None, span, Rule::Elem, vec![(iterable.clone(), span)])
    }

    fn rule_at(
        &mut self,
        id: Option<NodeId>,
        span: Span,
        rule: Rule,
        args: Vec<(Type, Span)>,
    ) -> Type {
        if args.iter().any(|(t, _)| self.is_poisoned(t)) {
            return self.poison();
        }
        match self.apply(&rule, &args, span) {
            Outcome::Done(t, imp) => {
                self.put_impl(self.cur, id, imp);
                t
            }
            Outcome::Wait => {
                let result = self.store.fresh();
                self.pending.push(Deferred {
                    body: self.cur,
                    id,
                    span,
                    rule,
                    args,
                    result: result.clone(),
                });
                result
            }
            Outcome::Fail(d) => {
                self.diags.push(d);
                self.poison()
            }
            Outcome::Silent => self.poison(),
        }
    }

    /// 保留した制約を解く。`only` があれば、そのコードの制約だけを解く。
    /// 進まなくなったら、次のうち最初に進むものを1つして、また解き直す（2・4・5 は `only` が
    /// None のときだけ）。
    /// 1. 解けるものをすべて解く（`solve_round`）。
    /// 2. 引数の型が決まらない関数の呼び出しのうち、ソースで最も前のもののインスタンスを作る。
    ///    ただし、引数の型が決まらないインスタンスがもうある関数の呼び出し（作りかけの
    ///    インスタンスの中の再帰）は飛ばす（`force_round(true)`）。
    /// 3. 片方が決まっている演算はもう片方を同じ型にし、どれも決まっていない演算は int（`in` と
    ///    `len` は str）にする（`default_round`）。
    /// 4. 2 で飛ばした呼び出しのインスタンスを作る（`force_round(false)`）。
    /// 5. 空のリテラルの要素の型を int にする（`elem_default_round`）。
    ///
    /// 2 を 3 より先にするのは、要素の型を、既定の型より先に関数の中の使い方（`append` など）で
    /// 決めるため。`x = []; add(x); print(x[0] + x[0])` の `add` が str を入れるなら、x は
    /// `list[str]`。
    ///
    /// 通らないもの（Python では通る）：空のままのリストの要素の演算の結果を、本体でそれを float に
    /// する関数に渡す。`x = []` が空のまま `for v in x: print(f(v + v))` とし、`f(n)` が `n + 1.5`
    /// を返すなど（`f(v * 2)` も同じ）。f のインスタンスが先にでき、n（`v + v` の値）を float に
    /// してから、`v + v` の v が既定の int になり、int の演算の結果と float が合わない。
    pub(super) fn solve(&mut self, only: Option<usize>) {
        let all = only.is_none();
        loop {
            while self.solve_round(only) {}
            if (all && self.force_round(true))
                || self.default_round(only)
                || (all && (self.force_round(false) || self.elem_default_round()))
            {
                continue;
            }
            return;
        }
    }

    fn solve_round(&mut self, only: Option<usize>) -> bool {
        let mut progress = false;
        for d in std::mem::take(&mut self.pending) {
            if only.is_some_and(|b| b != d.body) {
                self.pending.push(d);
                continue;
            }
            if d.args.iter().any(|(t, _)| self.is_poisoned(t)) {
                self.mark_poison(&d.result);
                progress = true;
                continue;
            }
            let from = self.diags.len();
            match self.apply(&d.rule, &d.args, d.span) {
                Outcome::Wait => self.pending.push(d),
                out => {
                    self.settle(d, out, from);
                    progress = true;
                }
            }
        }
        progress
    }

    /// 当てはめた制約の結果を書く。`from` は当てはめる前の診断の数。
    fn settle(&mut self, d: Deferred, out: Outcome, from: usize) {
        match out {
            Outcome::Done(t, imp) => {
                if let Err(e) = self.store.unify(&d.result, &t, d.span) {
                    // 結果を使う側が、先に別の型に決めていた。
                    let origin = self.store.origin(&d.result);
                    self.mismatch(&e.left, &e.right, d.span, origin);
                }
                self.put_impl(d.body, d.id, imp);
            }
            Outcome::Fail(diag) => {
                self.diags.push(diag);
                self.mark_poison(&d.result);
            }
            Outcome::Silent => self.mark_poison(&d.result),
            Outcome::Wait => unreachable!("待つ制約は settle しない"),
        }
        // 制約がインスタンスの本体のものなら、ここで出た診断に、そのインスタンスを作った
        // 呼び出しを（呼び出しをさかのぼって）添える。
        if self.diags.len() > from {
            let labels = self.call_labels(d.body);
            self.add_call_labels(from, &labels);
        }
    }

    /// 引数の型が決まらずに保留している関数の呼び出しのうち、ソースで最も前のものを、今の引数の
    /// 型（決まっていない型変数は呼び出し側と共有したまま）でインスタンスにする。したら true。
    /// `x = []; add(x)` の x の要素の型を、`add` の中の `append` から決めるため。
    ///
    /// `strict` なら、引数の型が決まらないインスタンスがもうある関数の呼び出しは飛ばす。
    /// 作りかけのインスタンスの中の再帰（相互再帰も）を、既定の型を入れる前に広げないため。
    fn force_round(&mut self, strict: bool) -> bool {
        let first = (0..self.pending.len())
            .filter(|&i| match self.pending[i].rule {
                Rule::UserCall { def, .. } => !strict || !self.has_open_instance(def),
                _ => false,
            })
            .min_by_key(|&i| (self.pending[i].span.start, self.pending[i].span.end));
        let Some(i) = first else { return false };
        let d = self.pending.remove(i);
        let Rule::UserCall { def, caller } = d.rule else {
            unreachable!("関数の呼び出しの制約を選んだ")
        };
        if d.args.iter().any(|(t, _)| self.is_poisoned(t)) {
            self.mark_poison(&d.result);
            return true;
        }
        let from = self.diags.len();
        let out = self.user_call_rule(def, caller, &d.args, d.span, true);
        self.settle(d, out, from);
        true
    }

    /// `empty_elems` のうち、まだ決まっていない最初の型変数を int にする。したら true。
    /// 要素が1つも入らないので、どの型にしても出力は変わらない。毒の型変数には入れない。
    fn elem_default_round(&mut self) -> bool {
        let found = self
            .empty_elems
            .iter()
            .find(|(t, _)| matches!(self.store.resolve(t), Type::Var(_)) && !self.is_poisoned(t))
            .cloned();
        let Some((t, span)) = found else { return false };
        // 決まっていない型変数と int の単一化は失敗しない。
        self.store.unify(&t, &Type::Int, span).is_ok()
    }

    /// 決まっていない引数に既定の型を入れる。入れたら true。
    fn default_round(&mut self, only: Option<usize>) -> bool {
        let in_scope = |d: &Deferred| only.is_none_or(|b| b == d.body);
        let mut changed = false;
        for i in 0..self.pending.len() {
            if !in_scope(&self.pending[i]) {
                continue;
            }
            let known = self.pending[i]
                .args
                .iter()
                .map(|(t, _)| self.store.zonk(t))
                .find(|t| !matches!(t, Type::Var(_)));
            if let Some(known) = known {
                changed |= self.fill_defaults(i, Some(&known));
            }
        }
        if changed {
            return true;
        }
        for i in 0..self.pending.len() {
            let d = &self.pending[i];
            let nothing_known = d
                .args
                .iter()
                .all(|(t, _)| matches!(self.store.resolve(t), Type::Var(_)));
            if in_scope(d) && nothing_known && self.fill_defaults(i, None) {
                return true;
            }
        }
        false
    }

    /// i 番目の制約の、決まっていない引数に既定の型を入れる。1つでも入れられたら true。
    fn fill_defaults(&mut self, i: usize, known: Option<&Type>) -> bool {
        let d = &self.pending[i];
        let span = d.span;
        let mut fills = Vec::new();
        for (k, (t, _)) in d.args.iter().enumerate() {
            if matches!(self.store.resolve(t), Type::Var(_))
                && let Some(def) = default_arg(&d.rule, k, known)
            {
                fills.push((t.clone(), def));
            }
        }
        let mut changed = false;
        for (t, def) in fills {
            // 決まっていない変数との単一化なので、失敗するのは出現検査（`a + (a,)`）だけ。
            // そのときは進んだことにしない（解き直しが止まらなくなる）。a は最後に unresolved になる。
            changed |= self.store.unify(&t, &def, span).is_ok();
        }
        changed
    }

    // ---- 終わり ----

    /// 型が決まらない式に unresolved を出す。毒を含む式と、同じ型変数で出した式には出さない。
    pub(super) fn report_unresolved(&mut self) {
        let poison = self.poison_roots();
        let mut reported: HashSet<TyVar> = HashSet::new();
        let mut found = Vec::new();
        for (n, slot) in self.slots.iter().enumerate() {
            if !slot.report_unresolved {
                continue;
            }
            let mut order = slot.order.clone();
            order.sort_by_key(|(_, sp)| (sp.start, sp.end));
            for (id, span) in order {
                let mut vs = Vec::new();
                self.unbound(&slot.body.expr_types[&id], &mut vs);
                if vs.is_empty()
                    || vs.iter().any(|v| poison.contains(v))
                    || vs.iter().all(|v| reported.contains(v))
                {
                    continue;
                }
                reported.extend(vs);
                found.push((span, n));
            }
        }
        for (span, n) in found {
            let from = self.diags.len();
            self.error(msg::unresolved(), span);
            let labels = self.call_labels(n);
            self.add_call_labels(from, &labels);
        }
    }

    /// すべての型を zonk して Checked にする。型変数が残っていれば、その場所を返す。
    fn into_checked(self) -> Result<Checked, Span> {
        let Infer {
            res,
            store,
            globals,
            slots,
            insts,
            ..
        } = self;
        let mut ids: Vec<VarId> = globals.keys().copied().collect();
        ids.sort();
        let mut gs = Vec::new();
        for v in ids {
            let decl = res.vars[v.0 as usize].decl;
            gs.push((v, zonk_full(&store, &globals[&v], decl)?));
        }
        let (kept, index) = merge_instances(&store, &insts);
        let mut slots: Vec<Option<Slot>> = slots.into_iter().map(Some).collect();
        let main = slots[0].take().expect("モジュール直下のコードがない");
        let mut main = finish_body(main, &store, &res)?;
        renumber_calls(&mut main, &index);
        let mut instances = Vec::new();
        for inst in kept.into_iter().map(|i| &insts[i]) {
            let slot = slots[inst.slot].take().expect("インスタンスのコードがない");
            let mut body = finish_body(slot, &store, &res)?;
            renumber_calls(&mut body, &index);
            let params = inst
                .params
                .iter()
                .map(|t| zonk_full(&store, t, inst.name_span))
                .collect::<Result<_, _>>()?;
            instances.push(Instance {
                def: inst.def,
                params,
                ret: zonk_full(&store, &inst.ret, inst.name_span)?,
                body,
            });
        }
        Ok(Checked {
            res,
            globals: gs,
            main,
            instances,
        })
    }
}

/// 決まっていない引数 k に入れる型。`known` は決まっている引数の型（なければ None）。
fn default_arg(rule: &Rule, k: usize, known: Option<&Type>) -> Option<Type> {
    Some(match rule {
        Rule::AndOr | Rule::UserCall { .. } | Rule::Method { .. } | Rule::Sortable => return None,
        // 代入と del の対象は、何にしても誤りになりうるので決めない（読み出しは str にする）。
        Rule::Index(_, Access::Store | Access::Del) if k == 0 => return None,
        Rule::Index(_, Access::Read) if k == 0 => Type::Str,
        Rule::Index(..) => Type::Int,
        Rule::Stage(CmpOp::In | CmpOp::NotIn, _) | Rule::Call(Builtin::Len) | Rule::Elem => {
            Type::Str
        }
        Rule::Binary(BinOp::Mul) | Rule::AugAssign(BinOp::Mul)
            if matches!(known, Some(Type::Str | Type::List(_))) =>
        {
            Type::Int
        }
        _ => known.cloned().unwrap_or(Type::Int),
    })
}

pub(super) fn has_var(t: &Type) -> bool {
    match t {
        Type::Var(_) => true,
        Type::Tuple(items) => items.iter().any(has_var),
        Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => has_var(t),
        Type::Dict(k, v) => has_var(k) || has_var(v),
        Type::Func(ps, r) => ps.iter().any(has_var) || has_var(r),
        Type::Int | Type::Float | Type::Bool | Type::Str | Type::None => false,
    }
}

fn zonk_full(store: &TypeStore, t: &Type, span: Span) -> Result<Type, Span> {
    let z = store.zonk(t);
    if has_var(&z) { Err(span) } else { Ok(z) }
}

/// Checked に入れるインスタンスを選ぶ。呼ばれない関数の検査から作ったものは入れない。引数の型が
/// 決まらないうちに作ったインスタンス（`force_round`）は、型が決まった後で別のインスタンスと同じ
/// 引数の型になりうるので、zonk した引数と戻り値の型が同じものは、最初の1つにまとめる。
/// 返すのは、入れるインスタンスの insts の番号（入れる順）と、insts の番号 → Checked の番号。
fn merge_instances(store: &TypeStore, insts: &[func::Inst]) -> (Vec<usize>, HashMap<usize, usize>) {
    let sig = |i: &func::Inst| -> (NodeId, Vec<Type>, Type) {
        let params = i.params.iter().map(|t| store.zonk(t)).collect();
        (i.def, params, store.zonk(&i.ret))
    };
    let mut kept: Vec<usize> = Vec::new();
    let mut index = HashMap::new();
    for (i, inst) in insts.iter().enumerate().filter(|(_, i)| i.real) {
        let s = sig(inst);
        let n = match kept.iter().position(|&k| sig(&insts[k]) == s) {
            Some(n) => n,
            None => {
                kept.push(i);
                kept.len() - 1
            }
        };
        index.insert(i, n);
    }
    (kept, index)
}

/// `OpImpl::Call` の番号を、Checked に入れるインスタンスの番号に直す。
fn renumber_calls(body: &mut Body, index: &HashMap<usize, usize>) {
    for op in body.ops.values_mut() {
        if let OpImpl::Call { instance } = op
            && let Some(&j) = index.get(instance)
        {
            *instance = j;
        }
    }
}

/// コードの型をすべて zonk し、比較の段を ops にまとめる。
fn finish_body(slot: Slot, store: &TypeStore, res: &Resolution) -> Result<Body, Span> {
    let mut body = Body {
        ops: slot.body.ops,
        ..Body::default()
    };
    let mut spans = HashMap::new();
    for &(id, span) in &slot.order {
        spans.insert(id, span);
        let t = zonk_full(store, &slot.body.expr_types[&id], span)?;
        body.expr_types.insert(id, t);
    }
    let mut vars: Vec<(&VarId, &Type)> = slot.body.var_types.iter().collect();
    vars.sort_by_key(|(v, _)| **v);
    for (v, t) in vars {
        let t = zonk_full(store, t, res.vars[v.0 as usize].decl)?;
        body.var_types.insert(*v, t);
    }
    let mut stages: Vec<(NodeId, Vec<Option<CmpImpl>>)> = slot.stages.into_iter().collect();
    stages.sort_by_key(|(id, _)| *id);
    for (id, st) in stages {
        let st: Option<Vec<CmpImpl>> = st.into_iter().collect();
        match st {
            Some(st) => {
                body.ops.insert(id, OpImpl::Compare(st));
            }
            None => return Err(spans.get(&id).copied().unwrap_or_default()),
        }
    }
    Ok(body)
}
