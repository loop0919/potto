//! コンテナの生成。リストのリテラル、添字の読み出し・代入・del、リストの `+=`・`*=`、`in`。
//!
//! 評価の順は Python に合わせる。
//! - `a[i] = v` は v、a、i の順に評価してから入れる。
//! - `a[i] op= v` は a、i、`a[i]` の読み出し、v、書き込みの順。
//! - 要素は参照（`get`）で読み、その場で使い終える。別の式を評価する間に持つときは、
//!   `can_hold_element_ref` が許せば参照のまま持ち、そうでなければコピーする。

use super::Gen;
use super::expr::{Use, as_int, wrap};
use super::names::cpp_type;
use crate::sema::checked::OpImpl;
use crate::sema::types::Type;
use crate::syntax::ast::*;

impl<'a> Gen<'a> {
    /// `[a, b]`。要素は左から右に評価する。
    pub(super) fn list_literal(&mut self, e: &Expr, xs: &[Expr]) -> String {
        let items: Vec<(&Expr, Use)> = xs.iter().map(|x| (x, Use::Once)).collect();
        let (pre, codes) = self.seq(&items);
        wrap(
            pre,
            format!("{}{{{}}}", cpp_type(self.ty(e)), codes.join(", ")),
        )
    }

    /// リストと可変長タプルの添字の読み出し。要素の参照を返す。
    pub(super) fn get_item(&mut self, base: &Expr, index: &Expr) -> String {
        let (pre, c) = self.seq(&[(base, Use::Once), (index, Use::Once)]);
        let i = as_int(c[1].clone(), self.ty(index));
        wrap(pre, format!("{}.get({i})", c[0]))
    }

    /// `a[i] = v`（代入の文の左辺が添字1つ）。v、a、i の順に評価してから入れる。
    pub(super) fn store_item(
        &mut self,
        target: &Expr,
        (base, index): (&Expr, &Expr),
        value: &Expr,
    ) {
        self.expect_list_index(target);
        let items = [(value, Use::Once), (base, Use::Once), (index, Use::Once)];
        let (pre, c) = self.seq(&items);
        let i = as_int(c[2].clone(), self.ty(index));
        self.line(&format!("{pre}{}.set({i}, {});", c[1], c[0]));
    }

    /// 評価済みの値（一時変数か、それを読む式）を `a[i]` に入れる（分解・for の代入先と、
    /// `x = a[i] = v`）。a、i の順に評価する。
    pub(super) fn set_item(&mut self, target: &Expr, (base, index): (&Expr, &Expr), value: &str) {
        self.expect_list_index(target);
        let (pre, c) = self.seq(&[(base, Use::Once), (index, Use::Once)]);
        let i = as_int(c[1].clone(), self.ty(index));
        self.line(&format!("{pre}{}.set({i}, {value});", c[0]));
    }

    /// `del a[i]`。
    pub(super) fn del_item(&mut self, target: &Expr) {
        let ExprKind::Subscript(base, index) = &target.kind else {
            panic!("型検査を通らない del: {}", dump_expr(target));
        };
        self.expect_list_index(target);
        let (pre, c) = self.seq(&[(base, Use::Once), (index, Use::Once)]);
        let i = as_int(c[1].clone(), self.ty(index));
        self.line(&format!("{pre}{}.erase({i});", c[0]));
    }

    fn expect_list_index(&self, target: &Expr) {
        match self.op(target.id) {
            OpImpl::ListIndex => {}
            op => panic!("代入先の添字の解決が合わない: {op:?}"),
        }
    }

    /// `a[i] op= v`。a、i、`a[i]` の読み出し、v、書き込みの順に評価する。`imp` は文の演算。
    pub(super) fn aug_item(
        &mut self,
        target: &Expr,
        imp: &OpImpl,
        (base, index): (&Expr, &Expr),
        value: &Expr,
    ) {
        self.expect_list_index(target);
        let has_call = [base, index, value].iter().any(|e| self.calls_user(e));
        let obj = self.reusable(base, has_call);
        let idx = as_int(self.reusable(index, has_call), self.ty(index));
        let elem = self.ty(target);
        let read = format!("{obj}.get({idx})");
        if matches!(imp, OpImpl::ListExtend | OpImpl::ListRepeatInPlace) {
            // 要素のリストのハンドルを読み、その場で変えてから書き戻す（Python と同じく書き戻す）。
            let cur = self.temp();
            self.line(&format!("{} {cur} = {read};", cpp_type(elem)));
            self.in_place(imp, &cur, value);
            self.line(&format!("{obj}.set({idx}, {cur});"));
            return;
        }
        // 値が単純なら、読み出しをその場で使う。そうでなければ、読み出しを先にコピーしておく
        // （値の評価がリストを変えても、読んだ値を使う）。
        let cur = if self.is_simple(value, !has_call) {
            read
        } else {
            let t = self.temp();
            self.line(&format!("{} {t} = {read};", cpp_type(elem)));
            t
        };
        let v = self.expr(value);
        let code = super::expr::binary_code(imp, elem, self.ty(value), cur, v);
        self.line(&format!("{obj}.set({idx}, {code});"));
    }

    /// `x += v`・`x *= n`（x はリストの変数）。その場で変える。
    pub(super) fn list_in_place(&mut self, imp: &OpImpl, target: &Expr, value: &Expr) {
        let v = self.var_of(target.id);
        let name = self.var_code(v);
        // モジュールの変数に、それを書き換えうる関数の呼び出しを含む値を足すときは、先に元の
        // リストを読む（Python は元のリストを変えてから、それを変数に入れ直す）。
        if self.is_global(v) && self.calls_user(value) {
            let t = self.temp();
            self.line(&format!("{} {t} = {name};", cpp_type(self.var_type(v))));
            self.in_place(imp, &t, value);
            self.line(&format!("{name} = {t};"));
        } else {
            self.in_place(imp, &name, value);
        }
    }

    /// リスト `list`（何度も読める式）を value でその場で変える。value はここで評価する。
    fn in_place(&mut self, imp: &OpImpl, list: &str, value: &Expr) {
        match imp {
            OpImpl::ListRepeatInPlace => {
                let n = as_int(self.expr(value), self.ty(value));
                self.line(&format!("{list}.repeat_in_place({n});"));
            }
            OpImpl::ListExtend => match self.ty(value) {
                Type::List(_) => {
                    let v = self.expr(value);
                    self.line(&format!("{list}.extend({v});"));
                }
                // リストでない繰り返し（`a += "xy"`）は、要素を1つずつ足す。
                _ => {
                    let list = list.to_string();
                    self.each(value, &mut |g, x| g.line(&format!("{list}.append({x});")));
                }
            },
            op => panic!("その場で変える演算の解決が合わない: {op:?}"),
        }
    }

    /// e を評価し、何度も読める式にする（単純でなければ一時変数に入れる）。
    fn reusable(&mut self, e: &Expr, has_call: bool) -> String {
        let code = self.expr(e);
        if self.is_simple(e, !has_call) {
            return code;
        }
        let t = self.temp();
        self.line(&format!("{} {t} = {code};", cpp_type(self.ty(e))));
        t
    }

    /// 評価した e を、`later` を評価する間 `const T&` で持ってよいか（`seq` が使う）。次の2つが
    /// 成り立つときだけ持つ。ほかはコピーする。
    /// - e はリストか可変長タプルの要素の読み出しで、対象が変数に根を持つ（名前か、名前に行き着く
    ///   添字の読み出しの連なり）。関数の結果やリテラルの要素は、文の終わりで消えるリストを指す
    ///   ので持たない（`f()[0]`）。
    /// - `later` のどれも def した関数を呼ばない。呼ばなければ、どのリストも変わらず、変数にも
    ///   別の値が入らないので、参照は使い終えるまで有効である。
    ///
    /// これで `s[i][j + 1]`（s は `list[str]`）は行の文字列をコピーしない。リストを変える
    /// メソッドの呼び出し（Task 6）と関数の値の呼び出し（Task 11）も、持てない理由に足す。
    pub(super) fn can_hold_element_ref(&self, e: &Expr, later: &[&Expr]) -> bool {
        let ExprKind::Subscript(base, _) = &e.kind else {
            return false;
        };
        matches!(self.op(e.id), OpImpl::ListIndex | OpImpl::VarTupleIndex)
            && self.rooted_at_var(base)
            && !later.iter().any(|x| self.calls_user(x))
    }

    /// e が変数か、変数に行き着く添字の読み出し（`a`、`a[i]`、`t[0][i]`）か。
    fn rooted_at_var(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Name(_) => true,
            ExprKind::Subscript(base, _) => {
                matches!(
                    self.op(e.id),
                    OpImpl::ListIndex | OpImpl::VarTupleIndex | OpImpl::TupleIndex(_)
                ) && self.rooted_at_var(base)
            }
            _ => false,
        }
    }

    /// `l in r`（r はリストか可変長タプル）。l、r の順に1回ずつ評価し、先頭から探す。
    /// どちらも値をコピーして持つ（`f()[0]` のような、一時的なリストの要素の参照を、文の
    /// 終わりの後まで持たないように。r のコピーはハンドルのコピーで、中身はコピーしない）。
    pub(super) fn contains(&mut self, l: &str, r: &str, negate: bool) -> String {
        let (x, c, found, k) = (self.temp(), self.temp(), self.temp(), self.temp());
        let not = if negate { "!" } else { "" };
        format!(
            "({{ const auto {x} = {l}; const auto {c} = {r}; bool {found} = false; \
             for (pt::i64 {k} = 0; {k} < {c}.len(); ++{k}) \
             if ({c}.get({k}) == {x}) {{ {found} = true; break; }} {not}{found}; }})"
        )
    }
}
