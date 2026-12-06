//! 関数の値の生成。
//!
//! - 無名関数は、参照で取り込む C++ のラムダ `([&](P v_a) -> R { return ...; })` にする。Python と同じく、
//!   取り込んだ変数は呼んだときの値を読む。型検査が、関数の値を置ける場所を、呼び出しの引数と、一度だけ
//!   代入する変数に限っている（判断2）ので、ラムダは取り込んだ変数より長く生きない。Run のときは、
//!   本体の頭で無名関数の行にし、戻ったら呼び出し元の行に戻す（def の本体と同じ `pt::LineGuard`）。
//! - def と組み込み関数の名前は、それを呼ぶラムダ（何も取り込まない）にする。組み込み関数は、1引数の
//!   呼び出しと同じコード（`one_arg`）。入れ子の def の名前は、そのラムダの変数（`nested_ref`）。
//! - `Func` の型の変数は `std::function`（names.rs の `cpp_type`）、引数はその const 参照（`param_type`）。

use super::expr::{Use, arg_expr, as_float, as_int, wrap};
use super::iter::{elem_from_result, source};
use super::names::{UNUSED, func_name, int_lit, nested_name};
use super::{Gen, Mode};
use crate::sema::checked::BuiltinCall;
use crate::sema::types::Type;
use crate::syntax::ast::*;

/// 1引数の組み込み関数の呼び出しのコード。x は引数の値を読む式（評価済みか単純）、xt はその型、
/// ret は結果の型、classes はクラスの C++ の型の綴り。値として使う名前（`BuiltinRef`）と、ふつうの
/// 呼び出しが使う。
pub(super) fn one_arg(
    b: BuiltinCall,
    x: String,
    xt: &Type,
    ret: &Type,
    classes: &[String],
) -> String {
    use BuiltinCall as C;
    let src = || source(&x, xt, &elem_from_result(b, ret, 0), classes);
    match b {
        C::IntFromStr => format!("pt::int_from_str({x})"),
        C::IntFromFloat => format!("pt::int_from_float({x})"),
        C::IntFromInt => as_int(x, xt),
        C::FloatFromStr => format!("pt::float_from_str({x})"),
        C::FloatFromNum => as_float(x, xt),
        C::StrOf => format!("pt::to_str({x})"),
        C::BoolOf if *xt == Type::Bool => x,
        C::BoolOf => format!("pt::truthy({x})"),
        C::AbsInt => format!("pt::iabs({})", as_int(x, xt)),
        C::AbsFloat => format!("std::fabs({x})"),
        C::LenStr => format!("pt::i64({x}.size())"),
        C::Len => format!("{x}.len()"),
        C::LenTuple => {
            let Type::Tuple(items) = xt else {
                panic!("len のタプルの型が合わない");
            };
            int_lit(items.len() as i64)
        }
        C::Ord => format!("pt::ord({x})"),
        C::Chr => format!("pt::chr({})", as_int(x, xt)),
        C::List if matches!(xt, Type::List(_)) => format!("{x}.copy()"),
        C::List => format!("pt::to_list({})", src()),
        C::Tuple if matches!(xt, Type::List(_)) => format!("pt::to_vtuple({x})"),
        C::Tuple => format!("pt::to_vtuple({})", src()),
        C::Set => format!("pt::to_set({})", src()),
        C::Sorted => format!("pt::sorted({}, false)", src()),
        C::Sum if *ret == Type::Float => format!("pt::sum_float({})", src()),
        C::Sum => format!("pt::sum_int({})", src()),
        C::MinIter => format!("pt::min_of({})", src()),
        C::MaxIter => format!("pt::max_of({})", src()),
        _ => panic!("1引数の組み込み関数ではない: {b:?}"),
    }
}

impl<'a> Gen<'a> {
    /// 無名関数 `(a, b) => body`。引数の型は、無名関数を書いたコードの Param の型。
    pub(super) fn lambda(&mut self, e: &Expr, params: &[Ident], body: &Expr) -> String {
        let Type::Func(_, ret) = self.ty(e) else {
            panic!("無名関数の型が関数でない");
        };
        let ps: Vec<String> = params
            .iter()
            .map(|p| {
                let v = self.var_of(p.id);
                format!(
                    "{UNUSED}{} {}",
                    self.param(self.var_type(v)),
                    self.var_code(v)
                )
            })
            .collect();
        // 本体の行は、無名関数の中だけのもの。呼び出し元の今の行（`each` が戻す行）は変えない。
        let saved = self.cur_line;
        let mut head = String::new();
        if self.mode == Mode::Run {
            let mark = self.mark_line(body.span);
            head = format!("pt::LineGuard t_line; {mark}; ");
        }
        let code = self.expr(body);
        self.cur_line = saved;
        format!(
            "([&]({}) -> {} {{ {head}return {code}; }})",
            ps.join(", "),
            self.cpp(ret)
        )
    }

    /// 値として使う def の名前（`Checked::functions` の func 番目）。
    pub(super) fn func_ref(&mut self, e: &Expr, func: usize) -> String {
        let Type::Func(ps, ret) = self.ty(e) else {
            panic!("def の名前の型が関数でない");
        };
        let f = self.defs[&self.checked.functions[func].def];
        let names: Vec<String> = ps.iter().map(|_| self.temp()).collect();
        let decls: Vec<String> = ps
            .iter()
            .zip(&names)
            .map(|(t, n)| format!("{} {n}", self.param(t)))
            .collect();
        format!(
            "([]({}) -> {} {{ return {}({}); }})",
            decls.join(", "),
            self.cpp(ret),
            func_name(&f.name.name, func),
            names.join(", ")
        )
    }

    /// 入れ子の def（呼び出しと値）。その def の本体の中では `self`、ほかでは def 文で作ったラムダの
    /// 変数（その def の中の入れ子の def からは、本体の先頭で作った同じ名前の参照）。
    pub(super) fn nested_ref(&self, def: NodeId) -> String {
        if self.nested_stack.last() == Some(&def) {
            return "self".to_string();
        }
        nested_name(&self.defs[&def].name.name, def)
    }

    /// 値として使う組み込み関数の名前。中身は1引数の呼び出し b。
    pub(super) fn builtin_ref(&mut self, e: &Expr, b: BuiltinCall) -> String {
        let Type::Func(ps, ret) = self.ty(e) else {
            panic!("組み込み関数の名前の型が関数でない");
        };
        let x = self.temp();
        let body = one_arg(b, x.clone(), &ps[0], ret, &self.classes);
        format!(
            "([]({UNUSED}{} {x}) -> {} {{ return {body}; }})",
            self.cpp(&ps[0]),
            self.cpp(ret)
        )
    }

    /// 関数の値の呼び出し `f(x, ...)`。f、引数の順に評価する。
    pub(super) fn call_value(&mut self, func: &Expr, args: &[Arg]) -> String {
        let mut items = vec![(func, Use::Once)];
        items.extend(args.iter().map(|a| (arg_expr(a), Use::Once)));
        let (pre, c) = self.seq(&items);
        wrap(pre, format!("{}({})", c[0], c[1..].join(", ")))
    }
}
