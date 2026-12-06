//! 繰り返し。繰り返したときの要素の型（`elem_of` の中身）、繰り返しを作る・受け取る組み込み関数、
//! 繰り返しの値の置き場所の検査。
//!
//! - 繰り返しの値（型が `Iterator` の値。`d.keys()`、`for` の外の `range(...)`、`enumerate`・`zip`・
//!   `reversed`・`map`・`filter` の結果）は、それをそのまま受け取る場所にだけ置ける（判断1）：`for` の
//!   反復対象、`in` の右辺、`print(*x)` の x、分解の右辺、繰り返しを受け取る引数（`a.extend(x)`、
//!   `a += x`、`list(x)`・`sorted(x)`・`sum(x)` など、`enumerate(x)`、`zip(x, y)`、`map(f, x, y)`・
//!   `filter(f, x)` の x と y）。式をたどるときに、その場所の式を `consume` で覚える。
//! - 繰り返しを受け取る組み込み関数は、要素の型を `elem_of` で決め、結果の型をすぐに返す。要素の型で
//!   決まること（sum の結果が int か float か、sorted・min・max の要素を並べられるか）は、要素の型が
//!   決まるまで待つ規則にする（`Rule::Call(Builtin::Sum)`、`Rule::Orderable`）。`key=` があれば、
//!   並べられるかを確かめるのは key の戻り値の型（value.rs の `key_arg`）。`reversed(x)` と
//!   `dict(x)` は、x の型の先頭が決まるまで待つ（`reversed` はリスト・文字列・可変長タプルだけ、`dict` は
//!   辞書なら複製）。
//! - 繰り返しの値を作るかもしれない式（`d.keys()` などの呼び出し）は `note_iter_value` で覚える。
//!   型がすべて決まった後、型が Iterator に決まった式のうち、`consume` していないものに
//!   `iter_value` を出す（`check_iter_positions`）。変数に入れた値は、作った式（代入の右辺）で
//!   1回だけ診断する。変数を使う式には出さない。その式を使った演算がもう誤りを出していれば
//!   （`len(d.keys())` の len）、重ねて出さない。
//! - 内包表記の `for` 節は `for` 文と同じ（`for_head`）。最初の `in` の式から、書いた順にたどる。変数は
//!   名前解決が内包表記の中だけの変数にした。
//! - ジェネレータ式の型は `Iterator[T]`。置けるのは、繰り返しを受け取る組み込み関数（`list`・`tuple`・
//!   `set`・`dict`・`sorted`・`sum`・`any`・`all`、繰り返し1つの `min`・`max`）と `join`・`extend` の
//!   引数と、`print(*x)` の x だけ（`GenPlace::Argument`）。生成する C++ は、要素を押す関数
//!   （runtime/iter.hpp の `pt::gen`）で、それを受け取る関数だけが回せる（`print(*x)` は、表示の前に
//!   `pt::to_list` でリストに集める）。名前だけを左辺にした代入の右辺（`GenPlace::Variable`）は、ほかの
//!   繰り返しの値と同じく誤りにする（文言は、置ける場所を引数とだけ言う `genexp_value`）。ほかの場所は
//!   `unsupported("ここでのジェネレータ式")` にし、中はたどらない（1つの誤りに診断は1つ）。

use super::{Impl, Infer, Outcome, Rule, has_var};
use crate::diag::{Diagnostic, Severity};
use crate::msg;
use crate::sema::builtins::Builtin;
use crate::sema::checked::{BuiltinCall, OpImpl};
use crate::sema::types::Type;
use crate::source::Span;
use crate::syntax::ast::*;

/// 長さの決まらない値（リスト・可変長タプル・繰り返しの値）を n 個に分解したときの、代入先ごとの型
/// （要素の型を n 個）。ほかの型は None（決まった長さのタプルは、呼ぶ側が要素の数を比べる）。
pub(super) fn unpacked_elems(head: &Type, n: usize) -> Option<Vec<Type>> {
    match head {
        Type::List(e) | Type::VarTuple(e) | Type::Iter(e) => Some(vec![(**e).clone(); n]),
        _ => None,
    }
}

/// 内包表記の for の代入先が、名前と名前の組（タプル・リスト）だけでできているか。構文のエラーの
/// 式は、構文解析が診断を出したので通す。
///
/// 内包表記の中で代入するのは内包表記の変数だけ、とするため（生成する C++ は、内包表記の外で
/// リストの要素の参照を持ったまま内包表記を評価することがある。codegen/container.rs の
/// `can_hold_element_ref`）。
fn names_only(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::Name(_) | ExprKind::Error => true,
        ExprKind::Tuple(xs) | ExprKind::List(xs) => xs.iter().all(names_only),
        _ => false,
    }
}

/// ジェネレータ式を置ける場所。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GenPlace {
    /// 繰り返しを受け取る組み込み関数と `join`・`extend` の引数、`print(*x)` の x。
    Argument,
    /// 名前だけを左辺にした代入の右辺（繰り返しの値の誤りにする）。
    Variable,
}

/// 繰り返しの値を作るかもしれない式。
pub(super) struct IterValue {
    id: NodeId,
    /// 値を作る関数の名前（診断に使う）。ジェネレータ式は None（`genexp_value` で診断する）。
    what: Option<&'static str>,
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
        self.note_value(e, Some(what));
    }

    /// e は、名前だけを左辺にした代入の右辺のジェネレータ式。
    fn note_genexp_value(&mut self, e: &Expr) {
        self.note_value(e, None);
    }

    fn note_value(&mut self, e: &Expr, what: Option<&'static str>) {
        self.iter_values.push(IterValue {
            id: e.id,
            what,
            span: e.span,
            body: self.cur,
        });
    }

    /// 型が Iterator に決まった、繰り返しの値を作る式のうち、そのまま受け取る場所にないものに
    /// iter_value（ジェネレータ式は genexp_value）を出す。型がすべて決まった後、unresolved の前に
    /// 呼ぶ。その式を含む位置にもう誤りがあれば（式を使った演算の誤り）、出さない。どちらでも、式の
    /// 型の決まっていない部分は毒にする（1つの誤りに診断は1つ）。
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
                let message = v.what.map_or_else(msg::genexp_value, msg::iter_value);
                let d = Diagnostic::error(message, v.span).help(msg::iter_value_help());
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
            Type::Var(_)
            | Type::Int
            | Type::Float
            | Type::Bool
            | Type::None
            | Type::Func(..)
            | Type::Class(_) => {
                return None;
            }
        })
    }

    // ---- 内包表記とジェネレータ式 ----

    /// e がジェネレータ式なら、place に置いたと覚える。
    pub(super) fn gen_place(&mut self, e: &Expr, place: GenPlace) {
        if matches!(e.kind, ExprKind::GenExp { .. }) {
            self.gen_places.insert(e.id, place);
        }
    }

    /// 組み込み関数 b の呼び出しの引数のうち、ジェネレータ式を置けるもの（繰り返しを受け取る関数の、繰り返す
    /// もの）を覚える。min・max は、位置引数が1つのときだけ。
    pub(super) fn gen_args(&mut self, b: Builtin, args: &[Arg]) {
        let mut pos = args.iter().filter_map(|a| match a {
            Arg::Positional(x) => Some(x),
            _ => None,
        });
        let takes = match b {
            Builtin::List
            | Builtin::Tuple
            | Builtin::Set
            | Builtin::Dict
            | Builtin::Sorted
            | Builtin::Sum
            | Builtin::Any
            | Builtin::All => true,
            Builtin::Min | Builtin::Max => pos.clone().count() == 1,
            _ => false,
        };
        if takes && let Some(x) = pos.next() {
            self.gen_place(x, GenPlace::Argument);
        }
    }

    /// 内包表記とジェネレータ式の for 節と if 節を、書いた順にたどる。
    fn comp_clauses(&mut self, gens: &[Comprehension]) {
        for g in gens {
            if names_only(&g.target) {
                self.for_head(&g.target, &g.iter);
            } else {
                // 名前でない代入先（`a[i]` など）は、まだ書けない（R35）。繰り返すものは検査し、
                // 代入先の名前は毒にする（代入先の中の式は、名前解決も読んでいない）。
                let elem = self.for_elem(&g.iter);
                self.mark_poison(&elem);
                self.unsupported("内包表記の for で a[i] に入れる書き方", g.target.span);
                self.poison_target(&g.target);
            }
            for c in &g.ifs {
                self.expr(c);
            }
        }
    }

    /// `[elt for ...]`。
    pub(super) fn list_comp(&mut self, elt: &Expr, gens: &[Comprehension]) -> Type {
        self.comp_clauses(gens);
        Type::list(self.expr(elt))
    }

    /// `{elt for ...}`。要素はハッシュできること。
    pub(super) fn set_comp(&mut self, elt: &Expr, gens: &[Comprehension]) -> Type {
        self.comp_clauses(gens);
        let t = self.expr(elt);
        self.hashable(&t, elt.span);
        Type::set(t)
    }

    /// `{key: value for ...}`。Python と同じく、キー、値の順にたどる。キーはハッシュできること。
    pub(super) fn dict_comp(&mut self, key: &Expr, value: &Expr, gens: &[Comprehension]) -> Type {
        self.comp_clauses(gens);
        let k = self.expr(key);
        let v = self.expr(value);
        self.hashable(&k, key.span);
        Type::dict(k, v)
    }

    /// `(elt for ...)`。置ける場所（`gen_places`）になければ unsupported にし、中はたどらない。
    pub(super) fn genexp(&mut self, e: &Expr, elt: &Expr, gens: &[Comprehension]) -> Type {
        let Some(place) = self.gen_places.get(&e.id).copied() else {
            return self.unsupported("ここでのジェネレータ式", e.span);
        };
        self.comp_clauses(gens);
        let t = self.expr(elt);
        if place == GenPlace::Variable {
            self.note_genexp_value(e);
        }
        Type::iter(t)
    }

    // ---- 繰り返しを作る・受け取る組み込み関数 ----

    /// `for` の外の `range(...)`。引数は `for` と同じ（1〜3個の int、始まりと終わりに `=`）。
    pub(super) fn range_value(&mut self, e: &Expr, args: &[Arg]) -> Type {
        self.range_args(e, args);
        self.put_op(e.id, OpImpl::Builtin(BuiltinCall::Range));
        self.note_iter_value(e, "range");
        Type::iter(Type::Int)
    }

    /// `reversed(range(...))`。range の呼び出しには、`for` の反復対象と同じく型を記録しない。
    pub(super) fn reversed_range(&mut self, e: &Expr, range: &Expr, args: &[Arg]) -> Type {
        self.range_args(range, args);
        self.put_op(e.id, OpImpl::Builtin(BuiltinCall::ReversedRange));
        self.note_iter_value(e, "reversed");
        Type::iter(Type::Int)
    }

    /// 繰り返しを受け取る組み込み関数（`list`・`tuple`・`set`・`dict`・`sorted`・`sum`・繰り返し1つの
    /// `min`・`max`・`any`・`all`・`enumerate`・`zip`・`reversed`・`map`・`filter`）の呼び出し e。
    /// `pos`・`kw` はたどった引数（数は確かめた）。
    pub(super) fn iter_builtin(
        &mut self,
        e: &Expr,
        b: Builtin,
        args: &[Arg],
        pos: &[(Type, Span)],
        kw: &[(String, Type, Span)],
    ) -> Type {
        use BuiltinCall as C;
        // 繰り返すものを受け取る引数（zip はすべての位置引数、map・filter は関数の後のすべての位置
        // 引数、ほかは最初）には、繰り返しの値をそのまま置ける。
        let (skip, n) = match b {
            Builtin::Zip => (0, pos.len()),
            Builtin::Map | Builtin::Filter => (1, pos.len()),
            _ => (0, 1),
        };
        let positional = args.iter().filter_map(|a| match a {
            Arg::Positional(x) => Some(x),
            _ => None,
        });
        for x in positional.take(n).skip(skip) {
            self.consume(x);
        }
        if matches!(b, Builtin::Map | Builtin::Filter) {
            return self.map_filter(e, b, pos);
        }
        let Some((x, span)) = pos.first().cloned() else {
            return self.empty_container(e, b);
        };
        let (call, t) = match b {
            Builtin::Reversed => {
                self.note_iter_value(e, "reversed");
                let t = self.rule(e.id, e.span, Rule::Call(b), vec![(x, span)]);
                (C::Reversed, t)
            }
            Builtin::Dict => {
                // 結果の辞書の型を先に作り、キーにハッシュできることを確かめる規則を付ける。キーと値の
                // 型が最後まで決まらないのは、空の繰り返しから作ったときだけなので、空のリテラルと同じく
                // int にする（`dict([])`）。
                let (k, v) = (self.empty_elem(e.span), self.empty_elem(e.span));
                self.hashable(&k, e.span);
                let args = vec![(x, span), (Type::dict(k, v), e.span)];
                (C::Dict, self.rule(e.id, e.span, Rule::Call(b), args))
            }
            _ => {
                let elem = self.elem_of(&x, span);
                let both = vec![(x, span), (elem.clone(), span)];
                match b {
                    Builtin::List => (C::List, Type::list(elem)),
                    Builtin::Tuple => (C::Tuple, Type::var_tuple(elem)),
                    Builtin::Set => {
                        self.hashable(&elem, e.span);
                        (C::Set, Type::set(elem))
                    }
                    Builtin::Sorted => {
                        if let Some((_, t, span)) = kw.iter().find(|(k, _, _)| k == "reverse")
                            && !self.is_poisoned(t)
                            && let Err(d) = self.bool_arg(&(t.clone(), *span))
                        {
                            self.diags.push(d);
                        }
                        self.orderable_or_key(b, both, kw, e.span);
                        (C::Sorted, Type::list(elem))
                    }
                    Builtin::Sum => (C::Sum, self.rule(e.id, e.span, Rule::Call(b), both)),
                    Builtin::Min | Builtin::Max => {
                        self.orderable_or_key(b, both, kw, e.span);
                        let c = if b == Builtin::Min {
                            C::MinIter
                        } else {
                            C::MaxIter
                        };
                        (c, elem)
                    }
                    Builtin::Any => (C::Any, Type::Bool),
                    Builtin::All => (C::All, Type::Bool),
                    Builtin::Enumerate => {
                        self.enumerate_start(e, b, pos, kw);
                        self.note_iter_value(e, "enumerate");
                        (C::Enumerate, Type::iter(Type::Tuple(vec![Type::Int, elem])))
                    }
                    Builtin::Zip => {
                        let mut elems = vec![elem];
                        for (t, span) in &pos[1..] {
                            elems.push(self.elem_of(t, *span));
                        }
                        self.note_iter_value(e, "zip");
                        (C::Zip, Type::iter(Type::Tuple(elems)))
                    }
                    _ => unreachable!("繰り返しを受け取る組み込み関数ではない: {b:?}"),
                }
            }
        };
        self.put_op(e.id, OpImpl::Builtin(call));
        t
    }

    /// sorted と繰り返し1つの min・max。`key=` があれば key の戻り値の型を、なければ要素の型を
    /// 並べられるか確かめる。`both` は繰り返すものと要素の型。
    fn orderable_or_key(
        &mut self,
        b: Builtin,
        both: Vec<(Type, Span)>,
        kw: &[(String, Type, Span)],
        span: Span,
    ) {
        match kw.iter().find(|(k, _, _)| k == "key") {
            Some((_, t, at)) => self.key_arg(b, &both[1].0, &(t.clone(), *at)),
            None => {
                self.rule_at(None, span, Rule::Orderable(b), both);
            }
        }
    }

    /// `map(f, x, ...)` と `filter(f, x)`。f は、要素の型を受け取る関数。map は f の戻り値の、filter は
    /// x の要素の繰り返しの値を作る。
    fn map_filter(&mut self, e: &Expr, b: Builtin, pos: &[(Type, Span)]) -> Type {
        let elems: Vec<Type> = pos[1..]
            .iter()
            .map(|(t, span)| self.elem_of(t, *span))
            .collect();
        let Some(ret) = self.func_arg(elems.clone(), &pos[0]) else {
            return self.poison();
        };
        let (call, t, what) = match b {
            Builtin::Map => (BuiltinCall::Map, Type::iter(ret), "map"),
            _ => (BuiltinCall::Filter, Type::iter(elems[0].clone()), "filter"),
        };
        self.put_op(e.id, OpImpl::Builtin(call));
        self.note_iter_value(e, what);
        t
    }

    /// 引数のない `list()`・`tuple()`・`set()`・`dict()`。空のリテラルと同じく、要素の型は
    /// empty_elems に覚える。
    fn empty_container(&mut self, e: &Expr, b: Builtin) -> Type {
        use BuiltinCall as C;
        let elem = self.empty_elem(e.span);
        let (call, t) = match b {
            Builtin::List => (C::List, Type::list(elem)),
            Builtin::Tuple => (C::Tuple, Type::var_tuple(elem)),
            Builtin::Set => {
                self.hashable(&elem, e.span);
                (C::Set, Type::set(elem))
            }
            Builtin::Dict => {
                let v = self.empty_elem(e.span);
                self.hashable(&elem, e.span);
                (C::Dict, Type::dict(elem, v))
            }
            _ => unreachable!("引数のない呼び出しを書ける関数ではない: {b:?}"),
        };
        self.put_op(e.id, OpImpl::Builtin(call));
        t
    }

    /// `enumerate` の始まりの番号（2番目の位置引数か `start=`）。int であること。
    fn enumerate_start(
        &mut self,
        e: &Expr,
        b: Builtin,
        pos: &[(Type, Span)],
        kw: &[(String, Type, Span)],
    ) {
        let start = match (pos.get(1), kw.first()) {
            (Some(_), Some(_)) => {
                self.error(msg::arg_count(b.name(), 2, 3), e.span);
                return;
            }
            (Some(p), None) => p.clone(),
            (None, Some((_, t, span))) => (t.clone(), *span),
            (None, None) => return,
        };
        self.expect_arg(b.name(), &start.0, start.1, &Type::Int);
    }

    /// `Rule::Orderable`。args は繰り返すものと要素の型。heads[0] は繰り返すものの型の先頭。
    pub(super) fn orderable_rule(
        &mut self,
        b: Builtin,
        args: &[(Type, Span)],
        iterable: &Type,
        span: Span,
    ) -> Outcome {
        let elem = self.store.zonk(&args[1].0);
        if has_var(&elem) {
            Outcome::Wait
        } else if self.orderable(&elem) {
            Outcome::Done(Type::None, Impl::None)
        } else {
            self.fail_order(b.name(), iterable, &elem, span)
        }
    }

    /// `Rule::Call(Builtin::Dict)`。x は繰り返すものの型の先頭、want は結果の辞書の型。x が辞書なら
    /// 同じ型（複製）、ほかは要素が2要素のタプル `tuple[キー, 値]` の繰り返し。
    pub(super) fn dict_rule(&mut self, x: &Type, want: &Type, span: Span) -> Outcome {
        let Type::Dict(k, v) = want else {
            unreachable!("dict の結果の型は辞書");
        };
        let ok = match x {
            Type::Dict(..) => self.store.unify(x, want, span).is_ok(),
            _ => {
                let Some(elem) = self.elem_of_head(x, span) else {
                    let d = Diagnostic::error(msg::not_iterable(&self.display(x)), span);
                    return Outcome::Fail(d);
                };
                let pair = Type::Tuple(vec![(**k).clone(), (**v).clone()]);
                self.store.unify(&elem, &pair, span).is_ok()
            }
        };
        if ok {
            Outcome::Done(want.clone(), Impl::None)
        } else {
            self.fail_op(Builtin::Dict.name(), x, None, span)
        }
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
