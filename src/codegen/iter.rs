//! 繰り返しの生成。`each` は、繰り返すもの1つを回す C++ のループを書く唯一の場所である
//! （`for`、`print(*x)`、リストへの `+=`、繰り返しの値の `in`）。繰り返しを作る・受け取る組み込み関数
//! （`list`・`sorted`・`sum`・`enumerate`・`zip`・`map`・`filter` など、`iter_builtin`）は、ループを
//! 書かずに、runtime/iter.hpp の関数に繰り返し（`source`）を渡す。`key=` は名前で探す。
//!
//! - `range(...)` は計画1のループ（`range_for`）にする。
//! - リスト・可変長タプル・文字列・辞書（キー）・集合は `pt::iter` の `next(out)` で回す。リストの
//!   繰り返しは元のハンドルのコピーを持ち、毎回いまの長さを見る（回している途中の追加・削除は
//!   Python と同じ順に要素を出し、変数に別のリストを入れても元のリストを回す）。辞書と集合も
//!   ハンドルのコピーを持ち、Run では回している途中のキーの増減で止まる（ランタイムが確かめる）。
//! - 繰り返しの値（型が Iterator。`d.items()` など）は、それ自身の `next(out)` で回す。
//! - 決まった長さのタプル（要素の型はすべて同じ）は、配列にして回す。
//! - Run では、どのループも、要素を代入する前に今の文（`for`）の行に戻す（本体が行を変えるので、
//!   取り出しと代入の誤りが `for` の行を示すように）。`pt::iter` は取り出しの直前に、range と
//!   タプルは本体の頭で戻す。

use super::expr::{Use, arg_expr, as_int, range_args, wrap};
use super::names::{cpp_type, int_lit, str_lit};
use super::value::one_arg;
use super::{Gen, Mode};
use crate::sema::checked::BuiltinCall;
use crate::sema::types::Type;
use crate::syntax::ast::*;

/// 繰り返したときの要素の型。
fn elem_type(t: &Type) -> &Type {
    match t {
        Type::List(e) | Type::VarTuple(e) | Type::Set(e) | Type::Iter(e) => e,
        Type::Dict(k, _) => k,
        Type::Str => t,
        Type::Tuple(items) => &items[0],
        _ => panic!("繰り返せない型を回そうとした: {t:?}"),
    }
}

/// 繰り返すもの（型 ty の値を読む式 code）を、runtime/iter.hpp の受け取る関数に渡す形にする。繰り返しの
/// 値はそのまま、決まった長さのタプルは `pt::tuple_iter`、ほかは `pt::iter`。`elem` は空のタプルの
/// 要素の型（タプルの型からはわからないので、呼ぶ側が結果の型から決める）。
pub(super) fn source(code: &str, ty: &Type, elem: &Type) -> String {
    match ty {
        Type::Iter(_) => code.to_string(),
        Type::Tuple(items) => {
            let elem = cpp_type(items.first().unwrap_or(elem));
            format!("pt::tuple_iter<{elem}>({code})")
        }
        _ => format!("pt::iter({code})"),
    }
}

/// 繰り返しを受け取る関数 b の i 番目の引数の要素の型を、結果の型 ty から決める（`source` の `elem`）。
/// 要素の型が結果に出ない関数（any・all）は int（要素はないので、何でもよい）。map・filter は、
/// 関数の引数の型から決める（呼ぶ側）。
pub(super) fn elem_from_result(b: BuiltinCall, ty: &Type, i: usize) -> Type {
    use BuiltinCall as C;
    let item = |t: &Type, k: usize| match t {
        Type::Tuple(items) => items[k].clone(),
        _ => panic!("結果の要素の型がタプルでない: {t:?}"),
    };
    match (b, ty) {
        (C::List | C::Sorted, Type::List(t))
        | (C::Tuple, Type::VarTuple(t))
        | (C::Set, Type::Set(t)) => (**t).clone(),
        (C::Dict, Type::Dict(k, v)) => Type::Tuple(vec![(**k).clone(), (**v).clone()]),
        (C::Sum | C::MinIter | C::MaxIter, t) => t.clone(),
        (C::Enumerate, Type::Iter(t)) => item(t, 1),
        (C::Zip, Type::Iter(t)) => item(t, i),
        _ => Type::Int,
    }
}

impl<'a> Gen<'a> {
    /// 名前つき引数 `key=` の値と `reverse=` の値（bool にしたもの。なければ false）を読む式
    /// （`sorted`・`min`・`max`・`a.sort`）。codes は args と同じ順の、引数の値を読む式。名前で探す。
    pub(super) fn key_reverse(&self, args: &[Arg], codes: &[String]) -> (Option<String>, String) {
        let at = |name: &str| {
            args.iter()
                .position(|a| matches!(a, Arg::Keyword(k, _) if k.name == name))
        };
        let key = at("key").map(|i| codes[i].clone());
        let reverse = match at("reverse") {
            Some(i) if *self.ty(arg_expr(&args[i])) == Type::Bool => codes[i].clone(),
            Some(i) => format!("pt::truthy({})", codes[i]),
            None => "false".to_string(),
        };
        (key, reverse)
    }

    /// 繰り返しを作る・受け取る組み込み関数の呼び出し e（`BuiltinCall::List` から `Range` まで）。引数は
    /// 書いた順に1回ずつ評価し、runtime/iter.hpp の関数に渡す。リストを受け取る `list(a)` は複製、
    /// `tuple(a)` は list.hpp の `to_vtuple`、辞書を受け取る `dict(d)` は複製にする。
    pub(super) fn iter_builtin(&mut self, e: &Expr, b: BuiltinCall, args: &[Arg]) -> String {
        use BuiltinCall as C;
        let ty = self.ty(e);
        match b {
            C::Range => return self.range_iter("pt::range_iter", args),
            C::ReversedRange => {
                let range = arg_expr(&args[0]);
                let inner = range_args(&self.checked.res.refs, range)
                    .expect("reversed の引数は range の呼び出し");
                return self.range_iter("pt::reversed_range", inner);
            }
            // 引数のない list()・tuple()・set()・dict()。
            _ if args.is_empty() => return format!("{}{{}}", cpp_type(ty)),
            _ => {}
        }
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        let items: Vec<(&Expr, Use)> = xs.iter().map(|x| (*x, Use::Once)).collect();
        let (pre, c) = self.seq(&items);
        let (x, xt) = (&c[0], self.ty(xs[0]));
        let (key, reverse) = self.key_reverse(args, &c);
        // map・filter の繰り返しの要素の型は、関数の引数の型。
        let elems: Vec<Type> = match (b, xt) {
            (C::Map | C::Filter, Type::Func(ps, _)) => std::iter::once(Type::Int)
                .chain(ps.iter().cloned())
                .collect(),
            _ => (0..xs.len()).map(|i| elem_from_result(b, ty, i)).collect(),
        };
        let src = |i: usize| source(&c[i], self.ty(xs[i]), &elems[i]);
        let code = match b {
            C::List | C::Tuple | C::Set | C::Sum => one_arg(b, x.clone(), xt, ty),
            C::MinIter | C::MaxIter if key.is_none() => one_arg(b, x.clone(), xt, ty),
            C::Dict if matches!(xt, Type::Dict(..)) => format!("{x}.copy()"),
            C::Dict => format!("pt::to_dict({})", src(0)),
            C::Sorted => match key {
                Some(k) => format!("pt::sorted_by({}, {k}, {reverse})", src(0)),
                None => format!("pt::sorted({}, {reverse})", src(0)),
            },
            C::MinIter | C::MaxIter => {
                let f = if b == C::MinIter { "min_by" } else { "max_by" };
                let k = key.expect("key= は上で扱った");
                format!("pt::{f}({}, {k})", src(0))
            }
            C::Map => {
                let srcs: Vec<String> = (1..xs.len()).map(src).collect();
                format!("pt::map_iter({x}, {})", srcs.join(", "))
            }
            C::Filter => format!("pt::filter_iter({x}, {})", src(1)),
            C::Any => format!("pt::any({})", src(0)),
            C::All => format!("pt::all({})", src(0)),
            C::Enumerate => {
                let start = match xs.get(1) {
                    Some(s) => as_int(c[1].clone(), self.ty(s)),
                    None => int_lit(0),
                };
                format!("pt::enumerate_iter({}, {start})", src(0))
            }
            C::Zip => {
                let srcs: Vec<String> = (0..xs.len()).map(src).collect();
                format!("pt::zip_iter({})", srcs.join(", "))
            }
            C::Reversed => format!("pt::reversed({x})"),
            _ => panic!("繰り返しを受け取る組み込み関数ではない: {b:?}"),
        };
        wrap(pre, code)
    }

    /// `range(...)` の値（f は `pt::range_iter`）か `reversed(range(...))`（`pt::reversed_range`）。
    /// args は range の引数で、始まり・終わり・step の順に1回ずつ評価する。終わりに `=` があれば、
    /// 終わりも含む。
    fn range_iter(&mut self, f: &str, args: &[Arg]) -> String {
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        let items: Vec<(&Expr, Use)> = xs.iter().map(|x| (*x, Use::Once)).collect();
        let (pre, c) = self.seq(&items);
        let ints: Vec<String> = c
            .into_iter()
            .zip(&xs)
            .map(|(c, x)| as_int(c, self.ty(x)))
            .collect();
        let stop_index = if ints.len() == 1 { 0 } else { 1 };
        let start = match ints.len() {
            1 => int_lit(0),
            _ => ints[0].clone(),
        };
        let step = ints.get(2).cloned().unwrap_or_else(|| int_lit(1));
        let inclusive = if matches!(args[stop_index], Arg::Inclusive(_)) {
            ", true"
        } else {
            ""
        };
        let stop = &ints[stop_index];
        wrap(pre, format!("{f}({start}, {stop}, {step}{inclusive})"))
    }

    /// iter の要素を1つずつ取り出すループを `{ }` の中に書き、body に要素を読む式を渡す。
    /// body の中では `break` と `continue` がそのまま使える。
    pub(super) fn each(&mut self, iter: &Expr, body: &mut dyn FnMut(&mut Gen<'a>, &str)) {
        self.line("{");
        self.depth += 1;
        let line = self.cur_line;
        match range_args(&self.checked.res.refs, iter) {
            Some(args) => self.range_for(args, &mut |g, x| {
                g.back_to_line(line);
                body(g, x);
            }),
            None => {
                let code = self.expr(iter);
                self.each_value(code, self.ty(iter), body);
            }
        }
        self.depth -= 1;
        self.line("}");
    }

    /// 型 ty の値を回す。`code` はループの前に1回だけ評価する。呼ぶ側が `{ }` で囲む。
    fn each_value(&mut self, code: String, ty: &Type, body: &mut dyn FnMut(&mut Gen<'a>, &str)) {
        let line = self.cur_line;
        match ty {
            Type::Tuple(items) if items.is_empty() => self.line(&format!("(void)({code});")),
            Type::Tuple(items) => {
                let (n, elem) = (items.len(), cpp_type(&items[0]));
                let (arr, xs, x) = (self.temp(), self.temp(), self.temp());
                self.line(&format!(
                    "const std::array<{elem}, {n}> {arr} = std::apply([](const auto&... {xs}) \
                     {{ return std::array<{elem}, {n}>{{{xs}...}}; }}, {code});"
                ));
                self.line(&format!("for (const {elem}& {x} : {arr}) {{"));
                self.depth += 1;
                self.back_to_line(line);
                body(self, &x);
                self.depth -= 1;
                self.line("}");
            }
            _ => {
                let (it, x) = (self.temp(), self.temp());
                let source = match ty {
                    Type::Iter(_) => code,
                    _ => format!("pt::iter({code})"),
                };
                self.line(&format!("auto {it} = {source};"));
                self.line(&format!("{} {x}{{}};", cpp_type(elem_type(ty))));
                let mut fetch = format!("{it}.next({x})");
                if self.mode == Mode::Run && line != 0 {
                    fetch = format!("(POTTO_LINE({line}), {fetch})");
                }
                self.line(&format!("while ({fetch}) {{"));
                self.depth += 1;
                body(self, &x);
                self.depth -= 1;
                self.line("}");
            }
        }
    }

    /// Run のとき、ループの本体の頭で `line`（`for` の行。0 なら何もしない）に戻す文を書く。
    fn back_to_line(&mut self, line: usize) {
        if self.mode == Mode::Run && line != 0 {
            self.line(&format!("POTTO_LINE({line});"));
        }
    }

    /// `l in r`（r は繰り返しの値、ty はその型）。l、r の順に評価し、先頭から探して、見つかったら
    /// 止める。
    pub(super) fn contains_iter(&mut self, l: &str, r: &str, ty: &Type, negate: bool) -> String {
        let (x, found) = (self.temp(), self.temp());
        let code = self.capture(|g| {
            g.line(&format!("const auto {x} = {l};"));
            g.line(&format!("bool {found} = false;"));
            g.line("{");
            g.each_value(r.to_string(), ty, &mut |g, y| {
                g.line(&format!("if ({y} == {x}) {{ {found} = true; break; }}"));
            });
            g.line("}");
        });
        let not = if negate { "!" } else { "" };
        format!("({{ {code} {not}{found}; }})")
    }

    /// `*x` のある print。引数を書いた順にすべて評価してから（`*x` はその位置で並べる）、
    /// 1つずつ sep をはさんで出す。値を返さない C++ の式を返す。
    pub(super) fn print_star(&mut self, args: &[Arg]) -> String {
        let has_call = args.iter().any(|a| self.calls_user(arg_expr(a)));
        let effect: Vec<bool> = args
            .iter()
            .map(|a| !self.is_simple(arg_expr(a), !has_call))
            .collect();
        let code = self.capture(|g| {
            let (mut sep, mut end) = (str_lit(" "), str_lit("\n"));
            // (`*x` か, 値を読む式, 型)
            let mut values: Vec<(bool, String, Type)> = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let x = arg_expr(a);
                let (code, ty) = (g.expr(x), g.ty(x));
                if matches!(a, Arg::Keyword(k, _) if k.name == "flush") {
                    if effect[i] {
                        g.line(&format!("(void)({code});"));
                    }
                    continue;
                }
                // 後の引数の評価が x を変えうるなら、その場で並べた値（複製）を持つ。
                let later = effect[i + 1..].iter().any(|&e| e);
                let star = matches!(a, Arg::Star(_));
                let (value, ty) = match ty {
                    Type::List(_) | Type::Dict(..) | Type::Set(_) if star && later => {
                        let t = g.temp();
                        g.line(&format!("{} {t} = {code}.copy();", cpp_type(ty)));
                        (t, ty.clone())
                    }
                    // 繰り返しの値は、要素をリストに集めて持つ。
                    Type::Iter(elem) if star && later => {
                        let (t, list) = (g.temp(), Type::list((**elem).clone()));
                        g.line(&format!("{} {t}{{}};", cpp_type(&list)));
                        g.line("{");
                        g.each_value(code, ty, &mut |g, x| g.line(&format!("{t}.append({x});")));
                        g.line("}");
                        (t, list)
                    }
                    _ if effect[i] || (star && later) => {
                        let t = g.temp();
                        g.line(&format!("{} {t} = {code};", cpp_type(ty)));
                        (t, ty.clone())
                    }
                    _ => (code, ty.clone()),
                };
                match a {
                    Arg::Keyword(k, _) if k.name == "sep" => sep = value,
                    Arg::Keyword(..) => end = value,
                    _ => values.push((star, value, ty)),
                }
            }
            let first = g.temp();
            g.line(&format!("bool {first} = true;"));
            let mut put = |g: &mut Gen<'a>, x: &str| {
                g.line(&format!("if (!{first}) pt::detail::put({sep});"));
                g.line(&format!("{first} = false;"));
                g.line(&format!("pt::detail::put({x});"));
            };
            for (star, value, ty) in values {
                if star {
                    g.line("{");
                    g.each_value(value, &ty, &mut put);
                    g.line("}");
                } else {
                    put(g, &value);
                }
            }
            g.line(&format!("pt::detail::put({end});"));
        });
        format!("({{ {code} }})")
    }
}
