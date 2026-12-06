//! 型推論。式は expr.rs、文は stmt.rs、関数（def ごとに1つの型）は func.rs、入れ子の def は nested.rs、
//! コンテナのリテラル・添字・代入の左辺は container.rs、メソッドは method.rs、繰り返しの要素の型、
//! 繰り返しを作る・受け取る組み込み関数、内包表記とジェネレータ式と、繰り返しの値の置き場所は iter.rs、
//! 無名関数と関数の値と、その置き場所は value.rs。クラスの型とフィールドとメソッドは class.rs。
//!
//! モジュールを上から順にたどり、式ごとに型を決めて、今たどっているコードの `Body` に書く。
//! 演算子や組み込み関数の引数の型がその時点でまだ変数なら、制約（`Deferred`）として保留し、
//! たどり終えた後に `solve` で解き直す。
//!
//! 順番：def の引数と戻り値の型、使う関数 → モジュール直下（def の本体は def 文の位置で1回だけ
//! 検査する）→ `solve`（既定の型を入れ、空のリテラルの要素を int にする。どちらも使う関数と
//! モジュール直下のコードだけ）→ 繰り返しの値の置き場所（`check_iter_positions`）→ 関数の値の
//! 置き場所（`check_func_values`）→ 表示する値（`check_print_places`）→ unresolved → 値の構造体にするクラス
//! （sema/value_class.rs）。
//!
//! 診断を出した式の型は「毒」の型変数にする。毒の型を使う演算は診断を重ねず、毒の型が
//! 最後まで決まらなくても `unresolved` を出さない（1つの誤りに診断は1つ）。

mod class;
mod container;
mod expr;
mod func;
mod iter;
mod method;
mod nested;
mod none;
mod stmt;
#[cfg(test)]
mod tests;
mod value;

use std::collections::{HashMap, HashSet};

use crate::diag::{Diagnostic, has_errors};
use crate::msg;
use crate::sema::builtins::Builtin;
use crate::sema::checked::{Body, Checked, CmpImpl, Function, OpImpl};
use crate::sema::resolve::{Owner, Resolution, VarId, VarKind, resolve};
use crate::sema::types::{TyVar, Type, TypeStore};
use crate::sema::value_class::value_classes;
use crate::source::{SourceFile, Span};
use crate::syntax::ast::{BinOp, CmpOp, FuncDef, Module, NodeId, UnaryOp};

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
    inf.check_none();
    inf.check_iter_positions();
    inf.check_func_values();
    inf.check_print_places();
    inf.report_unresolved();
    diags.append(&mut inf.diags);
    let mut checked = None;
    // 毒は、どこかで診断を出した式にだけ作る。構文の診断は diags に入らないので、毒が
    // あれば構文のエラーがある。そのときは unresolved を足さずに None を返す。
    if !has_errors(&diags) && inf.poison.is_empty() {
        match inf.into_checked() {
            Ok(mut c) => {
                let value = value_classes(&c, module);
                for (info, v) in c.classes.iter_mut().zip(value) {
                    info.value = v;
                }
                checked = Some(c);
            }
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

/// 1つのコード（モジュール直下か、def の本体）の検査結果と、途中の情報。
pub(super) struct Slot {
    pub(super) body: Body,
    /// 型を記録した式と位置（記録した順）。unresolved の診断に使う。
    order: Vec<(NodeId, Span)>,
    /// 比較の式の id → 段ごとの結果。すべて決まったら ops に入れる。
    stages: HashMap<NodeId, Vec<Option<CmpImpl>>>,
    /// true なら生成するコード（モジュール直下と、使う関数の本体）。false なら使わない関数の本体で、
    /// 診断だけを出す。このコードの制約と空のリテラルには既定の型を入れず、式には unresolved を
    /// 出さず、Checked にも入れない。
    pub(super) report_unresolved: bool,
    /// このコードで本体を検査した、使う入れ子の def（def 文の id、引数と戻り値の型、名前の位置）。
    /// `Body::nested` に入れる。
    pub(super) nested: Vec<(NodeId, Vec<Type>, Type, Span)>,
}

impl Slot {
    pub(super) fn new(report_unresolved: bool) -> Slot {
        Slot {
            body: Body::default(),
            order: Vec::new(),
            stages: HashMap::new(),
            report_unresolved,
            nested: Vec::new(),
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
    /// スライス `base[lo:hi:step]`。引数は対象と、書いた端の型（左から右）。値は添字の式（`Slice`）の
    /// id で、`OpImpl::Slice` に入れる。
    Slice(NodeId),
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
    /// min と max の引数は、すべての引数を単一化した型1つ。結果の型だけを決める（ops には書かない）
    /// ものもある：sum（引数は繰り返すものとその要素の型）、reversed（引数は繰り返すもの）、dict
    /// （引数は繰り返すものと、結果の辞書の型）。
    Call(Builtin),
    /// sorted と、繰り返し1つの min・max の要素を並べられるか。引数は繰り返すものと、その要素の型。
    /// 要素の型がすべて決まってから確かめる。ops には書かない。`key=` があれば、引数は key の関数と
    /// その戻り値の型で、戻り値の型を並べられるかを確かめる。
    Orderable(Builtin),
    /// 値として使う組み込み関数の名前。引数は、その関数の引数の型1つ。1引数の呼び出しと同じ規則で
    /// 戻り値の型を決め、`OpImpl::BuiltinRef` を名前の式の id に書く。
    BuiltinRef(Builtin),
    /// メソッドの呼び出し `受け手.name(...)`。引数は、受け手、位置引数、名前つき引数（`kws` の順）。
    /// 受け手の型の外側が決まるまで待つ（ほかの引数は、決まっていなくても当てはめる）。
    /// `ids` は位置引数と名前つき引数の式の id（同じ順）。受け手がクラスなら、関数の値を置ける場所にする。
    Method {
        name: String,
        kws: Vec<String>,
        ids: Vec<NodeId>,
    },
    /// フィールドの読み出し `受け手.name`。引数は受け手1つ。受け手の型の先頭が決まるまで待つ。結果は
    /// フィールドの型（class.rs）。ops には書かない。
    Attr(String),
    /// フィールドへの代入 `受け手.name = 値`。引数は受け手と値。受け手の型の先頭が決まるまで待ち、
    /// フィールドの型と値の型を単一化する。結果はフィールドの型（class.rs）。ops には書かない。
    SetAttr(String),
    /// `受け手.sort()` の要素を並べられるか。引数は受け手と、メソッドの呼び出しの結果。どちらの
    /// 先頭も決まり、要素の型がすべて決まってから確かめる（sort の値の None は、メソッドの呼び出しが
    /// 先に決める）。ops には書かない。`key=` があれば、3つ目の引数は key の関数で、要素の代わりに
    /// その戻り値の型を並べられるかを確かめる。
    Sortable,
    /// n 個の代入先への分解（`x, y = v`、`for x, y in a`）。引数は分解する値1つ。結果は、要素の型の
    /// タプル（同じ要素数のタプルはそのまま、リスト・可変長タプル・繰り返しの値は要素の型を n 個
    /// 並べたもの。iter.rs の `unpacked_elems`）。
    /// それ以外の型は結果のタプルと合わない。どれも決まっていないときに既定の型を入れるなら、
    /// 値を結果のタプルにする。ops には書かない。
    Unpack(usize),
    /// 辞書のキーか集合の要素の型（引数1つ）が、int・str・bool と、それらのタプル・可変長タプルか。
    /// 決まっていない部分があれば、決まるまで待つ（決まっている部分がもう使えなければ、すぐに
    /// unhashable）。ops には書かない。
    Hashable,
    /// f 文字列の書式（`:` の後の文字列）が、式の型（引数1つ）に使えるか（format.rs の `spec_fits`）。型が
    /// すべて決まるまで待つ（診断に `?` を出さない。決まらなければ unresolved が出る）。ops には書かない。
    Format(String),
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
    /// 0 はモジュール直下。続けて、モジュール直下の def ごとに1つ（def 文の順）。その後に、使わない
    /// 入れ子の def ごとに1つ（使う入れ子の def は、外側の関数のコードで検査する）。
    pub(super) slots: Vec<Slot>,
    /// 今たどっているコードの slots の番号。
    pub(super) cur: usize,
    pending: Vec<Deferred>,
    /// 毒の型変数。代表が決まっていなければ、その代表も毒とみなす。1つでもあれば
    /// Checked を作らない。
    poison: Vec<TyVar>,
    /// モジュール直下の def（def 文の id → 引数と戻り値の型、既定値、slot）。
    defs: HashMap<NodeId, func::DefInfo<'a>>,
    /// 入れ子の def（def 文の id → その def）。モジュール直下の def の本体の中の、どの深さのものも。
    nested_defs: HashMap<NodeId, &'a FuncDef>,
    /// 使う入れ子の def。
    used_nested: HashSet<NodeId>,
    /// def 文の位置まで検査した入れ子の def の型と既定値（nested.rs）。
    nested: HashMap<NodeId, nested::NestedInfo<'a>>,
    /// def 文より前に（後で定義する入れ子の def として）使って、unsupported にした入れ子の def。
    /// 引数と戻り値の型は毒にする（nested.rs）。
    early_refs: HashSet<NodeId>,
    /// def（モジュール直下と入れ子）→ 本体を検査するコードの slots の番号。その def の Local と
    /// Param の型は、このコードに入る。
    owner_slot: HashMap<NodeId, usize>,
    /// 今たどっているコードの持ち主（モジュール直下か、どの def の本体か）。
    cur_owner: Owner,
    /// 今検査している関数の戻り値の型。モジュール直下では None。
    ret: Option<Type>,
    /// 今検査している関数の本体で return を見たか。
    saw_return: bool,
    /// 空のリテラル（`[]`）と、繰り返した空のタプル（`for x in ():`）の要素の型変数と、その
    /// 位置と、それを書いたコードの slots の番号。最後まで決まらなければ `elem_default_round` が
    /// int にする。
    pub(super) empty_elems: Vec<(Type, Span, usize)>,
    /// 最後まで到達できる、使う関数の戻り値の型と、本体の最後の文の位置と、本体のコードの slots の
    /// 番号。解き直しが進まなくなったら `fall_off_round` が確かめる。
    pub(super) fall_offs: Vec<(Type, Span, usize)>,
    /// 繰り返しの値をそのまま受け取る場所に置いた式（iter.rs）。
    consumed: HashSet<NodeId>,
    /// 繰り返しの値を作る式（iter.rs）。
    iter_values: Vec<iter::IterValue>,
    /// ジェネレータ式を書ける場所に置いた式と、その場所（iter.rs）。
    gen_places: HashMap<NodeId, iter::GenPlace>,
    /// 関数の値を置ける場所に置いた式（value.rs）。
    func_ok: HashSet<NodeId>,
    /// 型が関数の値になりうる式（名前と無名関数。value.rs）。
    func_exprs: Vec<value::FuncExpr>,
    /// 変数への代入（value.rs）。
    var_stores: Vec<value::VarStore>,
    /// ほかに誤りがなければ出す、値として使う str・bool に関数の値か繰り返しの値を渡した誤り（名前、
    /// 渡した値の型、位置。value.rs）。
    late_diags: Vec<(&'static str, Type, Span)>,
    /// 値として使った、既定値のある def の名前の位置（value.rs）。
    default_refs: HashSet<Span>,
    /// クラスの表（`Resolution::classes` の番号ごと。名前解決が断った class 文は None。class.rs）。
    classes: Vec<Option<class::ClassType>>,
    /// class 文の id → クラスの番号。
    class_of_stmt: HashMap<NodeId, usize>,
    /// クラスの名前 → クラスの番号（型注釈に使う）。
    class_by_name: HashMap<String, usize>,
    /// 使うクラス（判断8。class.rs の `used_code`）。
    used_classes: HashSet<usize>,
    /// 表示する値の型と位置（class.rs の `check_print_places`）。
    print_places: Vec<(Type, Span)>,
    /// None と別の型を入れた変数とフィールド（none.rs）。
    none_taints: Vec<none::NoneTaint>,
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
            nested_defs: HashMap::new(),
            used_nested: HashSet::new(),
            nested: HashMap::new(),
            early_refs: HashSet::new(),
            owner_slot: HashMap::new(),
            cur_owner: Owner::Module,
            ret: None,
            saw_return: false,
            empty_elems: Vec::new(),
            fall_offs: Vec::new(),
            consumed: HashSet::new(),
            iter_values: Vec::new(),
            gen_places: HashMap::new(),
            func_ok: HashSet::new(),
            func_exprs: Vec::new(),
            var_stores: Vec::new(),
            late_diags: Vec::new(),
            default_refs: HashSet::new(),
            classes: Vec::new(),
            class_of_stmt: HashMap::new(),
            class_by_name: HashMap::new(),
            used_classes: HashSet::new(),
            print_places: Vec::new(),
            none_taints: Vec::new(),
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
        // 既定値のある def を関数の値として使い、引数の数が合わない。
        if self.default_refs.contains(&at)
            && let (Type::Func(ps, _), Type::Func(qs, _)) =
                (self.store.resolve(expected), self.store.resolve(actual))
            && ps.len() != qs.len()
        {
            d = d.help(msg::default_func_value_help());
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
            Type::Int | Type::Float | Type::Bool | Type::Str | Type::None | Type::Class(_) => {}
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
    /// 関数の変数はその関数の本体を検査するコードの型（入れ子の def から読む外側の関数の変数も）。
    pub(super) fn var_type(&mut self, v: VarId) -> Type {
        let info = &self.res.vars[v.0 as usize];
        let slot = match (info.kind, info.owner) {
            (VarKind::Global, _) => None,
            (_, Owner::Module) => Some(0),
            (_, Owner::Def(d)) => Some(self.owner_slot.get(&d).copied().unwrap_or(self.cur)),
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
    /// 進まなくなったら、次のうち最初に進むものを1つして、また解き直す（4 と 5 は `only` が None の
    /// ときだけ）。2 から 4 は、生成するコード（`Slot::report_unresolved`）のものだけ。
    /// 1. 解けるものをすべて解く（`solve_round`）。
    /// 2. 最後まで到達できる関数の戻り値の型を確かめる。決まっていて None でなければ誤り、
    ///    決まっていなければ None にする（`fall_off_round`）。呼び出しと return で決まった型を、
    ///    既定の型より先に見る。
    /// 3. 片方が決まっている演算はもう片方を同じ型にし、どれも決まっていない演算は int（`in` と
    ///    `len` は str）にする。ただし、どれも決まっていない算術の演算の結果が float に決まって
    ///    いれば float にする。分解する値はタプルにする（`default_round`）。
    /// 4. 空のリテラルの要素の型を int にする（`elem_default_round`）。
    /// 5. 使う演算のメソッドの other の型を、そのクラスにする（class.rs の `special_other_round`。判断9）。
    ///
    /// 通らないもの（Python では通る）：空のままのリストの要素の演算の結果を、本体でそれを float に
    /// する関数に渡す。`x = []` が空のままで、`f(n)` が `n + 1.5` を返すとき、
    /// `for v in x: print(f(v * 2))` は、片方が決まっている `v * 2` の v を 2 と同じ int にする。
    /// `for v in x: print(f(v + v + v))` は、先に解く `v + v` の結果がまだ float に決まっていない
    /// ので、v を int にする。どちらも、int の演算の結果が f の引数の float と合わない。
    pub(super) fn solve(&mut self, only: Option<usize>) {
        loop {
            while self.solve_round(only) {}
            if self.fall_off_round(only)
                || self.default_round(only)
                || (only.is_none() && self.elem_default_round())
                || (only.is_none() && self.special_other_round())
            {
                continue;
            }
            return;
        }
    }

    /// 最後まで到達できる、使う関数の戻り値の型を確かめる（`fall_offs`）。決まっていて None で
    /// なければ no_return_path を本体の最後の文に出す。決まっていなければ None にする。これは
    /// 1つだけにして true を返す（解き直すと、ほかの関数の戻り値の型が決まることがある）。
    /// 確かめたものは `fall_offs` から除く。
    fn fall_off_round(&mut self, only: Option<usize>) -> bool {
        let mut progress = false;
        let mut rest = Vec::new();
        for (ret, at, body) in std::mem::take(&mut self.fall_offs) {
            let open = matches!(self.store.resolve(&ret), Type::Var(_));
            if only.is_some_and(|b| b != body) || (progress && open) {
                rest.push((ret, at, body));
                continue;
            }
            if self.is_poisoned(&ret) {
                continue;
            }
            match self.store.resolve(&ret) {
                Type::None => {}
                Type::Var(_) => {
                    // 決まっていない型変数と None の単一化は失敗しない。
                    let _ = self.store.unify(&ret, &Type::None, at);
                    progress = true;
                }
                _ => {
                    let shown = self.display(&ret);
                    let d = Diagnostic::error(msg::no_return_path(&shown), at)
                        .primary_label(msg::no_return_path_label());
                    self.diags.push(d);
                }
            }
        }
        self.fall_offs = rest;
        progress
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
            // 規則が作る型変数（空のタプルの要素の型）は、その制約のコードに覚える。
            let saved = std::mem::replace(&mut self.cur, d.body);
            let out = self.apply(&d.rule, &d.args, d.span);
            self.cur = saved;
            match out {
                Outcome::Wait => self.pending.push(d),
                out => {
                    self.settle(d, out);
                    progress = true;
                }
            }
        }
        progress
    }

    /// 当てはめた制約の結果を書く。
    fn settle(&mut self, d: Deferred, out: Outcome) {
        match out {
            Outcome::Done(t, imp) => {
                if let Err(e) = self.store.unify(&d.result, &t, d.span) {
                    // 結果を使う側が、先に別の型に決めていた。結果のまだ決まっていない部分（分解の
                    // 代入先など）には、unresolved を重ねない。
                    let origin = self.store.origin(&d.result);
                    self.mismatch(&e.left, &e.right, d.span, origin);
                    self.mark_poison(&d.result);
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
    }

    /// `empty_elems` のうち、生成するコードに書いた、まだ決まっていない最初の型変数を int にする。
    /// したら true。毒の型変数には入れない。要素は1つも入らないが、`sum` の結果には要素の型が出る
    /// （`print(sum(x))` は、int なら `0`、float なら `0.0`）。int なら、Python の `sum([])` と同じ `0`
    /// になる。
    fn elem_default_round(&mut self) -> bool {
        let found = self
            .empty_elems
            .iter()
            .find(|(t, _, body)| {
                self.slots[*body].report_unresolved
                    && matches!(self.store.resolve(t), Type::Var(_))
                    && !self.is_poisoned(t)
            })
            .cloned();
        let Some((t, span, _)) = found else {
            return false;
        };
        // 決まっていない型変数と int の単一化は失敗しない。
        self.store.unify(&t, &Type::Int, span).is_ok()
    }

    /// 生成するコードの制約の、決まっていない引数に既定の型を入れる。入れたら true。
    fn default_round(&mut self, only: Option<usize>) -> bool {
        let generated: Vec<bool> = self.slots.iter().map(|s| s.report_unresolved).collect();
        let in_scope = |d: &Deferred| only.is_none_or(|b| b == d.body) && generated[d.body];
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
            if in_scope(d) && nothing_known {
                let hint = self.float_result(d);
                if self.fill_defaults(i, hint.as_ref()) {
                    return true;
                }
            }
        }
        false
    }

    /// d が、int の引数なら int を返す算術の演算（`/` 以外の二項演算子と、単項の `-`・`+`）で、
    /// その結果がもう float に決まっていれば float。決まっていない引数を int にすると、演算の結果が
    /// int になって合わない（`f(v + v)` の f が、引数を float に決めたとき）。
    fn float_result(&self, d: &Deferred) -> Option<Type> {
        let arith = matches!(
            d.rule,
            Rule::Binary(
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow
            ) | Rule::Unary(UnaryOp::Neg | UnaryOp::Pos)
        );
        (arith && self.store.resolve(&d.result) == Type::Float).then_some(Type::Float)
    }

    /// i 番目の制約の、決まっていない引数に既定の型を入れる。1つでも入れられたら true。
    fn fill_defaults(&mut self, i: usize, known: Option<&Type>) -> bool {
        let d = &self.pending[i];
        let span = d.span;
        let mut fills = Vec::new();
        for (k, (t, _)) in d.args.iter().enumerate() {
            let def = match d.rule {
                // 分解する値は、代入先の数のタプル（結果の型）にする。
                Rule::Unpack(_) => Some(d.result.clone()),
                // sum の要素は、結果がもう float に決まっていれば float にする（`float_result` と同じ
                // 理由。空のままのリストの `sum(x) + 1.5`）。ほかは空のリテラルの既定の int に任せる。
                Rule::Call(Builtin::Sum) => {
                    (k == 1 && self.store.resolve(&d.result) == Type::Float).then_some(Type::Float)
                }
                _ => default_arg(&d.rule, k, known),
            };
            if matches!(self.store.resolve(t), Type::Var(_))
                && let Some(def) = def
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
        for slot in &self.slots {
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
                found.push(span);
            }
        }
        // 使うクラスのフィールド。
        for (t, span) in self.open_fields() {
            let mut vs = Vec::new();
            self.unbound(&t, &mut vs);
            if vs.is_empty()
                || vs.iter().any(|v| poison.contains(v))
                || vs.iter().all(|v| reported.contains(v))
            {
                continue;
            }
            reported.extend(vs);
            found.push(span);
        }
        for span in found {
            self.error(msg::unresolved(), span);
        }
    }

    /// すべての型を zonk して Checked にする。型変数が残っていれば、その場所を返す。
    fn into_checked(self) -> Result<Checked, Span> {
        let Infer {
            res,
            store,
            globals,
            slots,
            defs,
            classes,
            used_classes,
            ..
        } = self;
        let mut ids: Vec<VarId> = globals.keys().copied().collect();
        ids.sort();
        let mut gs = Vec::new();
        for v in ids {
            let decl = res.vars[v.0 as usize].decl;
            gs.push((v, zonk_full(&store, &globals[&v], decl)?));
        }
        let mut slots: Vec<Option<Slot>> = slots.into_iter().map(Some).collect();
        let main = slots[0].take().expect("モジュール直下のコードがない");
        let main = finish_body(main, &store, &res)?;
        let mut used: Vec<(NodeId, &func::DefInfo)> = defs
            .iter()
            .filter(|(_, info)| info.func.is_some())
            .map(|(id, info)| (*id, info))
            .collect();
        used.sort_by_key(|(_, info)| info.func);
        let mut functions = Vec::new();
        for (def, info) in used {
            let slot = slots[info.slot].take().expect("関数の本体のコードがない");
            let body = finish_body(slot, &store, &res)?;
            let at = info.f.name.span;
            let params = info
                .params
                .iter()
                .map(|t| zonk_full(&store, t, at))
                .collect::<Result<_, _>>()?;
            functions.push(Function {
                def,
                params,
                ret: zonk_full(&store, &info.ret, at)?,
                body,
                class: info.class,
            });
        }
        let classes = class::class_infos(
            &res,
            &store,
            &classes,
            &used_classes,
            &defs,
            (&gs, &main, &functions),
        )?;
        Ok(Checked {
            res,
            globals: gs,
            main,
            functions,
            classes,
        })
    }
}

/// 決まっていない引数 k に入れる型。`known` は決まっている引数の型（なければ None）。
fn default_arg(rule: &Rule, k: usize, known: Option<&Type>) -> Option<Type> {
    Some(match rule {
        // 分解（`Rule::Unpack`）は `fill_defaults` が入れる。
        Rule::AndOr
        | Rule::Method { .. }
        | Rule::Attr(_)
        | Rule::SetAttr(_)
        | Rule::Sortable
        | Rule::Orderable(_)
        | Rule::BuiltinRef(_)
        | Rule::Unpack(_)
        | Rule::Hashable
        | Rule::Format(_)
        | Rule::Call(Builtin::Sum | Builtin::Reversed | Builtin::Dict) => {
            return None;
        }
        // 代入と del の対象は、何にしても誤りになりうるので決めない（読み出しは str にする）。
        Rule::Index(_, Access::Store | Access::Del) if k == 0 => return None,
        Rule::Index(_, Access::Read) | Rule::Slice(_) if k == 0 => Type::Str,
        Rule::Index(..) | Rule::Slice(_) => Type::Int,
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
        Type::Int | Type::Float | Type::Bool | Type::Str | Type::None | Type::Class(_) => false,
    }
}

fn zonk_full(store: &TypeStore, t: &Type, span: Span) -> Result<Type, Span> {
    let z = store.zonk(t);
    if has_var(&z) { Err(span) } else { Ok(z) }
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
    for (id, params, ret, span) in slot.nested {
        let params = params
            .iter()
            .map(|t| zonk_full(store, t, span))
            .collect::<Result<_, _>>()?;
        body.nested
            .insert(id, (params, zonk_full(store, &ret, span)?));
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
