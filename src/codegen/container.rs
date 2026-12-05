//! コンテナの生成。リストのリテラル、添字の読み出し・代入・del、リストの `+=`・`*=`、`in`、
//! メソッド。
//!
//! 評価の順は Python に合わせる。
//! - `a[i] = v` は v、a、i の順に評価してから入れる。
//! - `a[i] op= v` は a、i、`a[i]` の読み出し、v、書き込みの順。
//! - メソッドの呼び出しは、受け手、引数の順（`g[u].append(g.pop())` は g[u] を先に読む）。
//! - 要素は参照（`get`）で読み、その場で使い終える。別の式を評価する間に持つときは、
//!   `can_hold_element_ref` が許せば参照のまま持ち、そうでなければコピーする。

use super::Gen;
use super::expr::{Use, arg_expr, as_int, wrap};
use super::names::cpp_type;
use crate::sema::checked::{ListMethod, MethodCall, OpImpl};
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

    /// メソッドの呼び出し `base.m(args)`。受け手、引数の順に評価する。値を返さないメソッド
    /// （`returns_none` が true）は void の C++ の式。
    pub(super) fn method_call(&mut self, m: MethodCall, base: &Expr, args: &[Arg]) -> String {
        match m {
            MethodCall::List(m) => self.list_method(m, base, args),
            MethodCall::Dict(d) => match d {},
            MethodCall::Set(d) => match d {},
            MethodCall::Str(d) => match d {},
        }
    }

    fn list_method(&mut self, m: ListMethod, base: &Expr, args: &[Arg]) -> String {
        use ListMethod as L;
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        if m == L::Extend && !matches!(self.ty(xs[0]), Type::List(_)) {
            return self.extend_each(base, xs[0]);
        }
        let mut items = vec![(base, Use::Once)];
        items.extend(xs.iter().map(|x| (*x, Use::Once)));
        let (pre, c) = self.seq(&items);
        let r = &c[0];
        let code = match m {
            L::Append => format!("{r}.append({})", c[1]),
            L::Pop if xs.is_empty() => format!("{r}.pop()"),
            L::Pop => format!("{r}.pop({})", as_int(c[1].clone(), self.ty(xs[0]))),
            L::Extend => format!("{r}.extend({})", c[1]),
            L::Insert => format!(
                "{r}.insert({}, {})",
                as_int(c[1].clone(), self.ty(xs[0])),
                c[2]
            ),
            L::Remove => format!("{r}.remove({})", c[1]),
            L::Index => format!("{r}.index({})", c[1]),
            L::Count => format!("{r}.count({})", c[1]),
            // 名前つき引数は reverse= だけ。
            L::Sort => {
                let reverse = match xs.first() {
                    Some(x) if *self.ty(x) == Type::Bool => c[1].clone(),
                    Some(_) => format!("pt::truthy({})", c[1]),
                    None => "false".to_string(),
                };
                format!("{r}.sort({reverse})")
            }
            L::Reverse => format!("{r}.reverse()"),
            L::Copy => format!("{r}.copy()"),
            L::Clear => format!("{r}.clear()"),
        };
        wrap(pre, code)
    }

    /// `a.extend(x)`（x はリストでない繰り返し）。a を評価してから、x の要素を1つずつ足す。
    /// 値を返さない C++ の式。
    fn extend_each(&mut self, base: &Expr, value: &Expr) -> String {
        let has_call = self.calls_user(base) || self.calls_user(value);
        let code = self.capture(|g| {
            let list = g.reusable(base, has_call);
            g.each(value, &mut |g, x| g.line(&format!("{list}.append({x});")));
        });
        format!("({{ {code} }})")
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

    /// 評価した e（生成した C++ の式が `code`）を、`later` を評価する間 `const T&` で持ってよいか
    /// （`seq` が使う）。次のすべてが成り立つときだけ持ち、ほかはコピーする。
    /// - e はリストか可変長タプルの要素の読み出しで、対象は名前に行き着く添字の読み出しの連なり
    ///   （`a[i]`、`g[i][j]`、`t[0][i]`）。関数の結果やリテラルの要素は持たない（`f()[0]`）。
    /// - e のどこにも、def した関数とコンテナを変えるメソッドの呼び出しがない。
    /// - `code` に文の式 `({ ... })` がない。つまり code は `g_dp.get(g_i).get(v_j)` のような、変数から
    ///   たどる左辺値の連なりで、参照は変数が持つリストの中を指す。文の式があると、参照は文の式が
    ///   返した一時的なハンドルの中を指しうる（内側の `get_item` が一時変数に入れたリストや、関数が
    ///   変数に別のリストを入れる前のリスト。解放後の読み出しや g++ の -Wdangling-reference になる）。
    ///   文字列リテラルの中の `({` でコピーになるのは、安全な側の誤りである。
    /// - `later` のどれも、def した関数も、コンテナを変えるメソッド（`a.pop()`、`g.append(x)` など）も
    ///   呼ばない（`calls_user` が両方を数える）。呼ばなければ、どのリストも変わらず、変数にも別の
    ///   値が入らないので、参照は使い終えるまで有効である。メソッドを呼ぶと、参照の指す要素が消えたり、
    ///   要素の入れ物が作り直されたりする（`g[1].append(g.pop()[0])` の g[1]、`a[0] + a.pop()` の
    ///   a[0]）。中身を変えないメソッド（`index`・`count`・`copy`）は、参照を持ったまま呼んでよい。
    ///
    /// これで `s[i][j + 1]`（s は `list[str]`）は行の文字列をコピーしない。持たないときのコピーは、
    /// 多くは int かリストのハンドルで安い。関数の値と無名関数の呼び出し（Task 11）、内包表記
    /// （Task 12）を足すときは、`calls_user`・`children` とこの判定を広げること。
    pub(super) fn can_hold_element_ref(&self, e: &Expr, code: &str, later: &[&Expr]) -> bool {
        let ExprKind::Subscript(base, _) = &e.kind else {
            return false;
        };
        matches!(self.op(e.id), OpImpl::ListIndex | OpImpl::VarTupleIndex)
            && self.rooted_at_var(base)
            && !self.calls_user(e)
            && !code.contains("({")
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

/// コンテナの中身を変えるメソッドか（codegen/mod.rs の `calls_user` が、def した関数の呼び出しと
/// 同じに数える）。
pub(super) fn changes_container(m: MethodCall) -> bool {
    use ListMethod as L;
    match m {
        MethodCall::List(m) => match m {
            L::Append
            | L::Pop
            | L::Extend
            | L::Insert
            | L::Remove
            | L::Sort
            | L::Reverse
            | L::Clear => true,
            L::Index | L::Count | L::Copy => false,
        },
        MethodCall::Dict(d) => match d {},
        MethodCall::Set(d) => match d {},
        MethodCall::Str(d) => match d {},
    }
}

/// 値を返さない（Python では None を返す）メソッドか。生成する C++ の式は void になる。
pub(super) fn returns_none(m: MethodCall) -> bool {
    use ListMethod as L;
    match m {
        MethodCall::List(m) => match m {
            L::Append | L::Extend | L::Insert | L::Remove | L::Sort | L::Reverse | L::Clear => true,
            L::Pop | L::Index | L::Count | L::Copy => false,
        },
        MethodCall::Dict(d) => match d {},
        MethodCall::Set(d) => match d {},
        MethodCall::Str(d) => match d {},
    }
}
