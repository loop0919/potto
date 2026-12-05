//! 繰り返しの生成。`each` は、繰り返すもの1つを回す C++ のループを書く唯一の場所である
//! （`for`、`print(*x)`、リストへの `+=`、繰り返しの値の `in`）。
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

use super::expr::{arg_expr, range_args};
use super::names::{cpp_type, str_lit};
use super::{Gen, Mode};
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

impl<'a> Gen<'a> {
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
