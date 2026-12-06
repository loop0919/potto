//! コンテナの生成。リスト・辞書・集合のリテラル、添字の読み出し・代入・del、リストの `+=`・`*=` と
//! 集合の `|=` など、`in`、メソッド。
//!
//! 評価の順は Python に合わせる。
//! - `a[i] = v`（`d[k] = v` も）は v、a、i の順に評価してから入れる。
//! - `a[i] op= v` は a、i、`a[i]` の読み出し、v、書き込みの順。
//! - メソッドの呼び出しは、受け手、引数の順（`g[u].append(g.pop())` は g[u] を先に読む）。
//! - 辞書のリテラルは、キー、値の順に、左の組から評価する。
//! - 要素は参照（`get`）で読み、その場で使い終える。別の式を評価する間に持つときは、
//!   `can_hold_element_ref` が許せば参照のまま持ち、そうでなければコピーする。
//! - リスト・辞書の添字の代入と del は、どちらも `set`・`erase` を呼ぶ。添字はリストなら int にし、
//!   辞書ならキーのまま渡す（`index_code`）。

use super::Gen;
use super::expr::{Use, arg_expr, as_int, range_args, wrap};
use super::iter::source;
use crate::sema::checked::{
    DictMethod, ListMethod, MethodCall, OpImpl, SetMethod, SetOp, StrMethod,
};
use crate::sema::types::Type;
use crate::syntax::ast::*;

impl<'a> Gen<'a> {
    /// `[a, b]` と `{a, b}`。要素は左から右に評価する。
    pub(super) fn literal(&mut self, e: &Expr, xs: &[Expr]) -> String {
        let items: Vec<(&Expr, Use)> = xs.iter().map(|x| (x, Use::Once)).collect();
        let (pre, codes) = self.seq(&items);
        wrap(
            pre,
            format!("{}{{{}}}", self.cpp(self.ty(e)), codes.join(", ")),
        )
    }

    /// `{k: v, ...}`。キー、値の順に、左の組から評価する。同じキーが2回あれば、最初の位置に後の
    /// 値が入る（Python と同じ。ランタイムの `set` が上書きする）。
    pub(super) fn dict_literal(&mut self, e: &Expr, kvs: &[(Expr, Expr)]) -> String {
        let items: Vec<(&Expr, Use)> = kvs
            .iter()
            .flat_map(|(k, v)| [(k, Use::Once), (v, Use::Once)])
            .collect();
        let (pre, codes) = self.seq(&items);
        let pairs: Vec<String> = codes
            .chunks(2)
            .map(|kv| format!("{{{}, {}}}", kv[0], kv[1]))
            .collect();
        wrap(
            pre,
            format!("{}{{{}}}", self.cpp(self.ty(e)), pairs.join(", ")),
        )
    }

    /// リスト・可変長タプル・辞書の添字の読み出し `e`（`base[index]`）。要素の参照を返す。
    pub(super) fn get_item(&mut self, e: &Expr, base: &Expr, index: &Expr) -> String {
        let (pre, c) = self.seq(&[(base, Use::Once), (index, Use::Once)]);
        let i = self.index_code(e, c[1].clone(), index);
        wrap(pre, format!("{}.get({i})", c[0]))
    }

    /// スライス `base[lo:hi:step]`。対象、書いた端の順に左から右へ評価し、省いた端は `std::nullopt` にする。
    /// 結果は新しい値なので、要素の参照にはならない。
    pub(super) fn slice(&mut self, base: &Expr, index: &Expr) -> String {
        let ExprKind::Slice { lo, hi, step } = &index.kind else {
            panic!("スライスでない添字: {}", dump_expr(index));
        };
        let parts = [lo, hi, step];
        let mut items: Vec<(&Expr, Use)> = vec![(base, Use::Once)];
        items.extend(
            parts
                .iter()
                .filter_map(|p| p.as_deref())
                .map(|p| (p, Use::Once)),
        );
        let (pre, c) = self.seq(&items);
        let mut codes = c[1..].iter();
        let args: Vec<String> = parts
            .iter()
            .map(|p| match p {
                Some(x) => as_int(codes.next().expect("端の値").clone(), self.ty(x)),
                None => "std::nullopt".to_string(),
            })
            .collect();
        let f = if *self.ty(base) == Type::Str {
            format!("pt::str_slice({}, ", c[0])
        } else {
            format!("{}.slice(", c[0])
        };
        wrap(pre, format!("{f}{})", args.join(", ")))
    }

    /// 添字の式 `e`（`base[index]`）の、評価した添字 code を、対象の `get`・`set`・`erase` に渡す形に
    /// する。リストと可変長タプルは int（bool も）、辞書はキーのまま。
    fn index_code(&self, e: &Expr, code: String, index: &Expr) -> String {
        match self.op(e.id) {
            OpImpl::ListIndex | OpImpl::VarTupleIndex => as_int(code, self.ty(index)),
            OpImpl::DictIndex => code,
            op => panic!("添字の解決が合わない: {op:?}"),
        }
    }

    /// `a[i] = v`（代入の文の左辺が添字1つ）。v、a、i の順に評価してから入れる。
    pub(super) fn store_item(
        &mut self,
        target: &Expr,
        (base, index): (&Expr, &Expr),
        value: &Expr,
    ) {
        let items = [(value, Use::Once), (base, Use::Once), (index, Use::Once)];
        let (pre, c) = self.seq(&items);
        let i = self.index_code(target, c[2].clone(), index);
        self.line(&format!("{pre}{}.set({i}, {});", c[1], c[0]));
    }

    /// 評価済みの値（一時変数か、それを読む式）を `a[i]` に入れる（分解・for の代入先と、
    /// `x = a[i] = v`）。a、i の順に評価する。
    pub(super) fn set_item(&mut self, target: &Expr, (base, index): (&Expr, &Expr), value: &str) {
        let (pre, c) = self.seq(&[(base, Use::Once), (index, Use::Once)]);
        let i = self.index_code(target, c[1].clone(), index);
        self.line(&format!("{pre}{}.set({i}, {value});", c[0]));
    }

    /// `del a[i]`・`del d[k]`。
    pub(super) fn del_item(&mut self, target: &Expr) {
        let ExprKind::Subscript(base, index) = &target.kind else {
            panic!("型検査を通らない del: {}", dump_expr(target));
        };
        let (pre, c) = self.seq(&[(base, Use::Once), (index, Use::Once)]);
        let i = self.index_code(target, c[1].clone(), index);
        self.line(&format!("{pre}{}.erase({i});", c[0]));
    }

    /// `a[i] op= v`。a、i、`a[i]` の読み出し、v、書き込みの順に評価する。`imp` は文の演算。
    pub(super) fn aug_item(
        &mut self,
        target: &Expr,
        imp: &OpImpl,
        (base, index): (&Expr, &Expr),
        value: &Expr,
    ) {
        let has_call = [base, index, value].iter().any(|e| self.calls_user(e))
            || matches!(imp, OpImpl::ClassBinary { .. });
        let obj = self.reusable(base, has_call);
        let idx = self.reusable(index, has_call);
        let idx = self.index_code(target, idx, index);
        let elem = self.ty(target);
        let read = format!("{obj}.get({idx})");
        if is_in_place(imp) {
            // 要素のリスト・集合のハンドルを読み、その場で変えてから書き戻す（Python と同じく書き戻す）。
            let cur = self.temp();
            self.line(&format!("{} {cur} = {read};", self.cpp(elem)));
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
            self.line(&format!("{} {t} = {read};", self.cpp(elem)));
            t
        };
        let v = self.expr(value);
        let code = self.binary_op(imp, elem, self.ty(value), cur, v);
        self.line(&format!("{obj}.set({idx}, {code});"));
    }

    /// `x += v`・`x *= n`（x はリストの変数）と `x |= v` など（x は集合の変数）。その場で変える。
    pub(super) fn var_in_place(&mut self, imp: &OpImpl, target: &Expr, value: &Expr) {
        let v = self.var_of(target.id);
        let name = self.var_code(v);
        // モジュールの変数（と入れ子の def が値を入れる変数）に、それを書き換えうる関数の呼び出しを含む値を
        // 足すときは、先に元のコンテナを読む（Python は元のコンテナを変えてから、それを変数に入れ直す）。
        if self.shared(v) && self.calls_user(value) {
            let t = self.temp();
            self.line(&format!("{} {t} = {name};", self.cpp(self.var_type(v))));
            self.in_place(imp, &t, value);
            self.line(&format!("{name} = {t};"));
        } else {
            self.in_place(imp, &name, value);
        }
    }

    /// リストか集合 `list`（何度も読める式）を value でその場で変える。value はここで評価する。
    pub(super) fn in_place(&mut self, imp: &OpImpl, list: &str, value: &Expr) {
        match imp {
            OpImpl::SetOp(op) => {
                let v = self.expr(value);
                let name = match op {
                    SetOp::Or => "or",
                    SetOp::And => "and",
                    SetOp::Sub => "sub",
                    SetOp::Xor => "xor",
                };
                self.line(&format!("{list}.update_{name}({v});"));
            }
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
            MethodCall::Dict(m) => self.dict_method(m, base, args),
            MethodCall::Set(m) => self.set_method(m, base, args),
            MethodCall::Str(m) => self.str_method(m, base, args),
        }
    }

    /// 受け手と引数を、この順に評価する。返すのは、一時変数を宣言する文の並びと、受け手、引数の順に
    /// 値を読む式。
    fn receiver_and_args(&mut self, base: &Expr, xs: &[&Expr]) -> (String, Vec<String>) {
        let mut items = vec![(base, Use::Once)];
        items.extend(xs.iter().map(|x| (*x, Use::Once)));
        self.seq(&items)
    }

    fn list_method(&mut self, m: ListMethod, base: &Expr, args: &[Arg]) -> String {
        use ListMethod as L;
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        let genexp = |x: &Expr| matches!(x.kind, ExprKind::GenExp { .. });
        if m == L::Extend && !matches!(self.ty(xs[0]), Type::List(_)) && !genexp(xs[0]) {
            return self.extend_each(base, xs[0]);
        }
        let (pre, c) = self.receiver_and_args(base, &xs);
        let r = &c[0];
        let code = match m {
            L::Append => format!("{r}.append({})", c[1]),
            L::Pop if xs.is_empty() => format!("{r}.pop()"),
            L::Pop => format!("{r}.pop({})", as_int(c[1].clone(), self.ty(xs[0]))),
            // ジェネレータ式は、ランタイムの受け取る関数で回す（`each` は回せない）。
            L::Extend if genexp(xs[0]) => format!("pt::extend({r}, {})", c[1]),
            L::Extend => format!("{r}.extend({})", c[1]),
            L::Insert => format!(
                "{r}.insert({}, {})",
                as_int(c[1].clone(), self.ty(xs[0])),
                c[2]
            ),
            L::Remove => format!("{r}.remove({})", c[1]),
            L::Index => format!("{r}.index({})", c[1]),
            L::Count => format!("{r}.count({})", c[1]),
            // 名前つき引数は key= と reverse=（名前で探す）。
            L::Sort => match self.key_reverse(args, &c[1..]) {
                (Some(key), reverse) => format!("pt::sort_by({r}, {key}, {reverse})"),
                (None, reverse) => format!("{r}.sort({reverse})"),
            },
            L::Reverse => format!("{r}.reverse()"),
            L::Copy => format!("{r}.copy()"),
            L::Clear => format!("{r}.clear()"),
        };
        wrap(pre, code)
    }

    /// 辞書のメソッド。`keys`・`values`・`items` は、受け手のハンドルを持つランタイムの繰り返し。
    fn dict_method(&mut self, m: DictMethod, base: &Expr, args: &[Arg]) -> String {
        use DictMethod as D;
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        let (pre, c) = self.receiver_and_args(base, &xs);
        let r = &c[0];
        let code = match m {
            D::Get => format!("{r}.get_or({}, {})", c[1], c[2]),
            D::Keys => format!("pt::iter({r})"),
            D::Values => format!("pt::dict_values({r})"),
            D::Items => format!("pt::dict_items({r})"),
            D::Pop if xs.len() == 1 => format!("{r}.pop({})", c[1]),
            D::Pop => format!("{r}.pop_or({}, {})", c[1], c[2]),
            D::Setdefault => format!("{r}.setdefault({}, {})", c[1], c[2]),
            D::Clear => format!("{r}.clear()"),
            D::Copy => format!("{r}.copy()"),
        };
        wrap(pre, code)
    }

    /// 文字列のメソッド。`pt::str_<名前>(受け手, 引数...)`。join の引数は繰り返しで、ランタイムの
    /// 受け取る関数に渡す形にする。int の引数（`bool` も書ける）は `as_int` を通す。
    fn str_method(&mut self, m: StrMethod, base: &Expr, args: &[Arg]) -> String {
        use StrMethod as S;
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        let (pre, c) = self.receiver_and_args(base, &xs);
        let mut name = match m {
            S::Split => "split",
            S::Strip => "strip",
            S::Lstrip => "lstrip",
            S::Rstrip => "rstrip",
            S::Join => "join",
            S::Count => "count",
            S::Find => "find",
            S::Rfind => "rfind",
            // s[i] の `pt::str_index` と別の名前にする。
            S::Index => "index_of",
            S::Replace => "replace",
            S::Startswith => "startswith",
            S::Endswith => "endswith",
            S::Upper => "upper",
            S::Lower => "lower",
            S::Isdigit => "isdigit",
            S::Isalpha => "isalpha",
            S::Isupper => "isupper",
            S::Islower => "islower",
            S::Zfill => "zfill",
            S::Ljust => "ljust",
            S::Rjust => "rjust",
            S::Center => "center",
        };
        // 引数を Python の並びに直す（名前つき引数は名前の位置へ）。書いていない引数は None。
        let params = m.params();
        let mut slots: Vec<Option<String>> = vec![None; params.len()];
        let mut next = 0;
        for (i, a) in args.iter().enumerate() {
            let slot = match a {
                Arg::Keyword(k, _) => params.iter().position(|p| *p == k.name),
                _ => {
                    next += 1;
                    Some(next - 1)
                }
            };
            let slot = slot.expect("型検査が引数の名前を確かめた");
            let x = xs[i];
            slots[slot] = Some(match m {
                S::Join => source(&c[i + 1], self.ty(x), &Type::Str, &self.classes),
                _ if m.int_params().contains(&params[slot]) => as_int(c[i + 1].clone(), self.ty(x)),
                _ => c[i + 1].clone(),
            });
        }
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| slots[i].clone())
        };
        let mut call = vec![c[0].clone()];
        match m {
            // sep がなければ空白で区切る。
            S::Split if slots[0].is_none() => {
                name = "split_ws";
                call.extend(get("maxsplit"));
            }
            // 省いた引数の前に書かなかった引数があれば、既定値で埋める（maxsplit だけ名前で渡した形）。
            _ => {
                let used = slots.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
                call.extend(
                    slots[..used]
                        .iter()
                        .map(|x| x.clone().expect("前の引数がある")),
                );
            }
        }
        wrap(pre, format!("pt::str_{name}({})", call.join(", ")))
    }

    fn set_method(&mut self, m: SetMethod, base: &Expr, args: &[Arg]) -> String {
        use SetMethod as S;
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        let (pre, c) = self.receiver_and_args(base, &xs);
        let r = &c[0];
        let code = match m {
            S::Add => format!("{r}.add({})", c[1]),
            S::Remove => format!("{r}.remove({})", c[1]),
            S::Discard => format!("{r}.discard({})", c[1]),
            S::Clear => format!("{r}.clear()"),
            S::Copy => format!("{r}.copy()"),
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
    pub(super) fn reusable(&mut self, e: &Expr, has_call: bool) -> String {
        let code = self.expr(e);
        if self.is_simple(e, !has_call) {
            return code;
        }
        let t = self.temp();
        self.line(&format!("{} {t} = {code};", self.cpp(self.ty(e))));
        t
    }

    /// 評価した e（生成した C++ の式が `code`）を、`later` を評価する間 `const T&` で持ってよいか
    /// （`seq` が使う）。次のすべてが成り立つときだけ持ち、ほかはコピーする。
    /// - e はリストか可変長タプルの要素の読み出しで、対象は名前に行き着く添字の読み出しの連なり
    ///   （`a[i]`、`g[i][j]`、`t[0][i]`）。関数の結果やリテラルの要素は持たない（`f()[0]`）。辞書の
    ///   要素（`d[k]`、`d[k][i]`）も持たない（コピーする。辞書は、キーを足すと要素の入れ物を作り直す）。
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
    ///   a[0]）。中身を変えないメソッド（`index`・`count`・`copy`、辞書の `get`・`keys` など）は、参照を
    ///   持ったまま呼んでよい。
    ///
    /// これで `s[i][j + 1]`（s は `list[str]`）は行の文字列をコピーしない。持たないときのコピーは、
    /// 多くは int かリストのハンドルで安い。関数の値の呼び出しと関数の値を渡す呼び出しは、
    /// `calls_user` が数える。内包表記とジェネレータ式の中の呼び出しも、`calls_user` が数える
    ///（`ast::children` が要素の式、for 節、if 節をたどる）。それ以外に内包表記がすることは、新しい
    /// リスト（集合・辞書）を作ることと、内包表記の変数に代入することだけなので、ほかのリストと変数は
    /// 変わらない。内包表記の for の代入先は名前と名前の組だけで、`a[i]` などは型検査が誤りにする
    ///（sema/infer/iter.rs の `names_only`）。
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

    /// e が変数か、変数に行き着く添字とフィールドの読み出し（`a`、`a[i]`、`t[0][i]`、`self.a[i]`）か。
    /// フィールドの読み出しは、オブジェクトの中のハンドルを指す左辺値で、オブジェクトは変数が持つ。
    fn rooted_at_var(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Name(_) => true,
            ExprKind::Attribute(base, _) => self.rooted_at_var(base),
            ExprKind::Subscript(base, _) => {
                matches!(
                    self.op(e.id),
                    OpImpl::ListIndex | OpImpl::VarTupleIndex | OpImpl::TupleIndex(_)
                ) && self.rooted_at_var(base)
            }
            _ => false,
        }
    }

    /// `l in r`。l と r は値を読む式（評価済みか、l、r の順に評価してよい式）、re は右辺の式。
    /// どう探すかは右辺の型で決める。辞書（キー）と集合は、ランタイムの `contains` で探す。右辺に
    /// 直接書いた `range(...)` も、ランタイムの `contains` が数で決める（Python と同じく、回さない）。
    /// ほかの繰り返しの値は、先頭から探す。
    pub(super) fn contains(&mut self, l: &str, r: &str, re: &Expr, negate: bool) -> String {
        let not = if negate { "!" } else { "" };
        match self.ty(re) {
            Type::Dict(..) | Type::Set(_) => format!("({not}{r}.contains({l}))"),
            Type::Tuple(_) => self.contains_tuple(l, r, negate),
            Type::Iter(_) if range_args(&self.checked.res.refs, re).is_some() => {
                format!("({not}{r}.contains({l}))")
            }
            ty @ Type::Iter(_) => self.contains_iter(l, r, ty, negate),
            _ => self.contains_seq(l, r, negate),
        }
    }

    /// `l in r`（r はリストか可変長タプル）。l、r の順に1回ずつ評価し、先頭から探す。
    /// どちらも値をコピーして持つ（`f()[0]` のような、一時的なリストの要素の参照を、文の
    /// 終わりの後まで持たないように。r のコピーはハンドルのコピーで、中身はコピーしない）。
    fn contains_seq(&mut self, l: &str, r: &str, negate: bool) -> String {
        let (x, c, found, k) = (self.temp(), self.temp(), self.temp(), self.temp());
        let not = if negate { "!" } else { "" };
        format!(
            "({{ const auto {x} = {l}; const auto {c} = {r}; bool {found} = false; \
             for (pt::i64 {k} = 0; {k} < {c}.len(); ++{k}) \
             if ({c}.get({k}) == {x}) {{ {found} = true; break; }} {not}{found}; }})"
        )
    }

    /// `l in r`（r は決まった長さのタプル）。l、r の順に1回ずつ評価する（Python と同じく、タプルの
    /// 要素は、見つかった要素の後のものもすべて評価してから探す）。
    fn contains_tuple(&mut self, l: &str, r: &str, negate: bool) -> String {
        let (x, c, ys) = (self.temp(), self.temp(), self.temp());
        let not = if negate { "!" } else { "" };
        format!(
            "({{ const auto {x} = {l}; const auto {c} = {r}; \
             {not}std::apply([&](const auto&... {ys}) {{ return (false || ... || ({ys} == {x})); }}, {c}); }})"
        )
    }
}

/// その場で変える演算（文の id に入れた、リストの `+=`・`*=` と集合の `|=` など）か。
pub(super) fn is_in_place(imp: &OpImpl) -> bool {
    matches!(
        imp,
        OpImpl::ListExtend | OpImpl::ListRepeatInPlace | OpImpl::SetOp(_)
    )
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
        MethodCall::Dict(m) => match m {
            DictMethod::Pop | DictMethod::Setdefault | DictMethod::Clear => true,
            DictMethod::Get
            | DictMethod::Keys
            | DictMethod::Values
            | DictMethod::Items
            | DictMethod::Copy => false,
        },
        MethodCall::Set(m) => match m {
            SetMethod::Add | SetMethod::Remove | SetMethod::Discard | SetMethod::Clear => true,
            SetMethod::Copy => false,
        },
        // 文字列は変わらない。
        MethodCall::Str(_) => false,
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
        MethodCall::Dict(m) => match m {
            DictMethod::Clear => true,
            DictMethod::Get
            | DictMethod::Keys
            | DictMethod::Values
            | DictMethod::Items
            | DictMethod::Pop
            | DictMethod::Setdefault
            | DictMethod::Copy => false,
        },
        MethodCall::Set(m) => match m {
            SetMethod::Add | SetMethod::Remove | SetMethod::Discard | SetMethod::Clear => true,
            SetMethod::Copy => false,
        },
        // 文字列のメソッドは、どれも値を返す。
        MethodCall::Str(_) => false,
    }
}
