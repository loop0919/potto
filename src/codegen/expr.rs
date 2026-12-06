//! 式の生成。どの式も、その型（`Body::expr_types`）の C++ の値になる式を返す。
//! None の値は `pt::None{}`。print・exit などの void の呼び出しは、値として使うときだけ
//! `(呼び出し, pt::None{})` にする。

use super::Gen;
use super::names::{char_lit, cpp_type, float_lit, func_name, int_lit, str_lit};
use super::value::one_arg;
use crate::sema::checked::{
    ArithOp, BitOp, BuiltinCall, CmpImpl, DictMethod, MethodCall, OpImpl, SetOp,
};
use crate::sema::format::parse_format_spec;
use crate::sema::resolve::Ref;
use crate::sema::types::Type;
use crate::syntax::ast::*;

/// 並べて評価する値の使い方。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Use {
    /// 1回だけ使う。
    Once,
    /// 2回以上使う（副作用か失敗がありうるなら、いつも一時変数に入れる）。
    Many,
    /// 副作用のためだけに評価し、値は使わない。
    Discard,
}

/// 書式（型検査が読めて型に合うと確かめたもの）の `pt::Spec{fill, align, sign, alt, zero, width, grouping,
/// precision, type}`。ないものは 0 か -1。
fn spec_code(spec: &str) -> String {
    let s = parse_format_spec(spec).expect("型検査が読めた書式");
    let ch = |c: Option<char>| c.map_or_else(|| "0".to_string(), char_lit);
    let num = |n: Option<u32>| n.map_or_else(|| "-1".to_string(), |n| n.to_string());
    format!(
        "pt::Spec{{{}, {}, {}, {}, {}, {}, {}, {}, {}}}",
        char_lit(s.fill),
        ch(s.align),
        ch(s.sign),
        s.alt,
        s.zero,
        num(s.width),
        ch(s.grouping),
        num(s.precision),
        ch(s.kind)
    )
}

/// int として使う値。bool は pt::i64 にする（C++ の多重定義と警告を避ける）。
pub(super) fn as_int(code: String, t: &Type) -> String {
    if *t == Type::Bool {
        format!("pt::i64({code})")
    } else {
        code
    }
}

/// float として使う値。int と bool は double にする。
pub(super) fn as_float(code: String, t: &Type) -> String {
    if *t == Type::Float {
        code
    } else {
        format!("double({code})")
    }
}

/// 文の式で包む。`pre` が空なら `code` のまま。
pub(super) fn wrap(pre: String, code: String) -> String {
    if pre.is_empty() {
        code
    } else {
        format!("({{ {pre}{code}; }})")
    }
}

fn cmp_symbol(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Lt => "<",
        CmpOp::Gt => ">",
        CmpOp::Le => "<=",
        CmpOp::Ge => ">=",
        CmpOp::Eq => "==",
        CmpOp::Ne => "!=",
        _ => unreachable!("in・is は記号で比べない"),
    }
}

/// 整数か bool の比較 `l op r`。両辺が同じ式なら、g++ の -Wtautological-compare（`x == x` は
/// いつも真）の警告にしないため、標準の関数オブジェクト（`std::less<>` など）で比べる。
fn int_cmp(op: CmpOp, l: String, r: String) -> String {
    if l != r {
        return format!("({l} {} {r})", cmp_symbol(op));
    }
    let f = match op {
        CmpOp::Lt => "less",
        CmpOp::Gt => "greater",
        CmpOp::Le => "less_equal",
        CmpOp::Ge => "greater_equal",
        CmpOp::Eq => "equal_to",
        CmpOp::Ne => "not_equal_to",
        _ => unreachable!("in・is は記号で比べない"),
    };
    format!("std::{f}<>{{}}({l}, {r})")
}

/// int と float を正確に比べるランタイムの関数の名前の頭。
fn cmp_name(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Lt => "lt",
        CmpOp::Gt => "gt",
        CmpOp::Le => "le",
        CmpOp::Ge => "ge",
        CmpOp::Eq => "eq",
        CmpOp::Ne => "ne",
        _ => unreachable!("in・is は記号で比べない"),
    }
}

pub(super) fn arg_expr(a: &Arg) -> &Expr {
    match a {
        Arg::Positional(x) | Arg::Keyword(_, x) | Arg::Star(x) | Arg::Inclusive(x) => x,
    }
}

impl<'a> Gen<'a> {
    pub(super) fn expr(&mut self, e: &Expr) -> String {
        match &e.kind {
            ExprKind::Int(v) => int_lit(*v as i64),
            ExprKind::Float(v) => float_lit(*v),
            ExprKind::Str(s) => str_lit(s),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::None => "pt::None{}".to_string(),
            ExprKind::Name(_) => match self.body.ops.get(&e.id) {
                Some(OpImpl::FuncRef { func }) => self.func_ref(e, *func),
                Some(OpImpl::NestedRef { def }) => self.nested_ref(*def),
                Some(OpImpl::BuiltinRef(b)) => self.builtin_ref(e, *b),
                _ => self.var_code(self.var_of(e.id)),
            },
            ExprKind::Lambda { params, body } => self.lambda(e, params, body),
            ExprKind::Unary(_, x) => self.unary(e, x),
            ExprKind::Binary(_, a, b) => {
                let imp = self.op(e.id);
                self.binary(imp, a, b)
            }
            ExprKind::And(a, b) => self.and_or(e, a, b, true),
            ExprKind::Or(a, b) => self.and_or(e, a, b, false),
            ExprKind::Compare(first, rest) => self.compare(e, first, rest),
            ExprKind::IfExpr { branches, orelse } => self.if_expr(branches, orelse),
            ExprKind::Call { args, .. } => self.call(e, args),
            ExprKind::Subscript(base, index) => self.subscript(e, base, index),
            ExprKind::Tuple(xs) => {
                // 波かっこの初期化は要素を左から右に評価するが、std::tuple の構築子は参照で受けるので、
                // モジュールの変数は後の要素の呼び出しで書き換えられてから読まれうる。seq で先に読む。
                let items: Vec<(&Expr, Use)> = xs.iter().map(|x| (x, Use::Once)).collect();
                let (pre, codes) = self.seq(&items);
                let code = format!("{}{{{}}}", self.cpp(self.ty(e)), codes.join(", "));
                wrap(pre, code)
            }
            ExprKind::List(xs) | ExprKind::Set(xs) => self.literal(e, xs),
            ExprKind::Dict(kvs) => self.dict_literal(e, kvs),
            ExprKind::ListComp { .. } | ExprKind::SetComp { .. } | ExprKind::DictComp { .. } => {
                self.comprehension(e)
            }
            ExprKind::GenExp { elt, gens } => self.genexp(e, elt, gens),
            ExprKind::FString(parts) => self.fstring(parts),
            ExprKind::Attribute(base, name) => self.field_read(base, name),
            _ => panic!("型検査を通らない式: {}", dump_expr(e)),
        }
    }

    /// f 文字列。部品を左から順に、評価してすぐ文字列にしてつなぐ（Python と同じ順。後の部品の呼び出しが
    /// 前の部品のリストを変えても、前の部品は変える前の値で書く）。書式のある部品は
    /// `pt::format(x, pt::Spec{...})`、書式のない部品と空の書式は `pt::to_str(x)`。
    fn fstring(&mut self, parts: &[FStringPart]) -> String {
        let mut pieces = Vec::new();
        for p in parts {
            pieces.push(match p {
                FStringPart::Lit(s) => str_lit(s),
                FStringPart::Expr { expr, spec } => {
                    let x = self.expr(expr);
                    match spec.as_deref().filter(|s| !s.is_empty()) {
                        None => format!("pt::to_str({x})"),
                        Some(spec) => format!("pt::format({x}, {})", spec_code(spec)),
                    }
                }
            });
        }
        if pieces.len() <= 1 {
            return pieces.pop().unwrap_or_else(|| str_lit(""));
        }
        let t = self.temp();
        let adds: String = pieces.iter().map(|p| format!("{t} += {p}; ")).collect();
        format!("({{ pt::Str {t}; {adds}std::move({t}); }})")
    }

    /// 条件として使う値（bool 以外は truthy）。
    pub(super) fn cond(&mut self, e: &Expr) -> String {
        let code = self.expr(e);
        if *self.ty(e) == Type::Bool {
            code
        } else {
            format!("pt::truthy({code})")
        }
    }

    pub(super) fn op(&self, id: NodeId) -> &'a OpImpl {
        match self.body.ops.get(&id) {
            Some(op) => op,
            None => panic!("演算子の解決がない: {id:?}"),
        }
    }

    // ---- 評価の順番 ----

    /// 副作用も失敗もなく、何度評価してもよい式。モジュールの変数と入れ子の def が値を入れる変数
    /// （`shared`）は、関数の呼び出しと並ぶと書き換えられうるので、`allow_global` が false なら
    /// 含めない。
    pub(super) fn is_simple(&self, e: &Expr, allow_global: bool) -> bool {
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None => true,
            ExprKind::Unary(UnaryOp::Neg, x) => {
                matches!(x.kind, ExprKind::Int(_) | ExprKind::Float(_))
            }
            // def と組み込み関数の名前（関数の値）は、何も読まない。
            ExprKind::Name(_) => match self.checked.res.refs.get(&e.id) {
                Some(Ref::Var(v)) => allow_global || !self.shared(*v),
                _ => true,
            },
            // 無名関数を作るだけでは、何も読まない（取り込んだ変数は、呼んだときに読む）。
            ExprKind::Lambda { .. } => true,
            // フィールドは、関数の呼び出しで書き換えられうる（`shared` の変数と同じ）。
            ExprKind::Attribute(base, _) => allow_global && self.is_simple(base, allow_global),
            ExprKind::Tuple(xs) => xs.iter().all(|x| self.is_simple(x, allow_global)),
            _ => false,
        }
    }

    /// 値を左から右に評価する。返すのは、一時変数を宣言する文の並び（空なら一時変数なし）と、
    /// それぞれの値を読む式（Discard は空文字列）。副作用か失敗のありうる値のうち、最後の
    /// Once の値だけはその場で評価し、ほかは一時変数に入れる（Discard は文として評価する）。
    /// 要素の読み出しは、`can_hold_element_ref` が許せば、コピーせずに `const T&` で持つ。
    pub(super) fn seq(&mut self, items: &[(&Expr, Use)]) -> (String, Vec<String>) {
        let has_call = items.iter().any(|(e, _)| self.calls_user(e));
        let effect: Vec<bool> = items
            .iter()
            .map(|(e, _)| !self.is_simple(e, !has_call))
            .collect();
        let last = effect.iter().rposition(|&x| x);
        let mut pre = String::new();
        let mut codes = Vec::new();
        for (i, (e, u)) in items.iter().enumerate() {
            let code = self.expr(e);
            if *u == Use::Discard {
                if effect[i] {
                    pre.push_str(&format!("(void)({code}); "));
                }
                codes.push(String::new());
            } else if !effect[i] || (Some(i) == last && *u == Use::Once) {
                codes.push(code);
            } else {
                let later: Vec<&Expr> = items[i + 1..].iter().map(|(x, _)| *x).collect();
                let ty = self.cpp(self.ty(e));
                let decl = if self.can_hold_element_ref(e, &code, &later) {
                    format!("const {ty}&")
                } else {
                    ty
                };
                let t = self.temp();
                pre.push_str(&format!("{decl} {t} = {code}; "));
                codes.push(t);
            }
        }
        (pre, codes)
    }

    /// 値を左から右に評価し、一時変数にコピーして持つ。`seq` と違い、最後の値もその場では評価せず、要素を
    /// 参照で持たない。値を使う前に利用者のコードが動くとき（print の表示の途中の `__str__`）に使う。
    /// リテラルと、利用者のコードが書き換えられない変数（`is_simple` の allow_global が false）だけは、
    /// そのまま読む。Discard は文として評価する。
    pub(super) fn seq_owned(&mut self, items: &[(&Expr, Use)]) -> (String, Vec<String>) {
        let mut pre = String::new();
        let mut codes = Vec::new();
        for (e, u) in items {
            let code = self.expr(e);
            let simple = self.is_simple(e, false);
            if *u == Use::Discard {
                if !simple {
                    pre.push_str(&format!("(void)({code}); "));
                }
                codes.push(String::new());
            } else if simple {
                codes.push(code);
            } else {
                let t = self.temp();
                pre.push_str(&format!("{} {t} = {code}; ", self.cpp(self.ty(e))));
                codes.push(t);
            }
        }
        (pre, codes)
    }

    // ---- 演算子 ----

    fn unary(&mut self, e: &Expr, x: &Expr) -> String {
        let t = self.ty(x);
        match self.op(e.id) {
            OpImpl::Not => format!("(!{})", self.cond(x)),
            OpImpl::IntNeg => match x.kind {
                // 64 ビットに収まるリテラルの符号を変えても、あふれない。
                ExprKind::Int(v) => int_lit(-(v as i64)),
                _ => format!("pt::neg({})", as_int(self.expr(x), t)),
            },
            OpImpl::FloatNeg => format!("(-{})", self.expr(x)),
            OpImpl::IntPos => as_int(self.expr(x), t),
            OpImpl::FloatPos => self.expr(x),
            OpImpl::IntInvert => format!("(~{})", as_int(self.expr(x), t)),
            op => panic!("単項演算子の解決が合わない: {op:?}"),
        }
    }

    /// 二項演算子。`x += v` の生成でも使う（a は代入先の名前）。
    pub(super) fn binary(&mut self, imp: &OpImpl, a: &Expr, b: &Expr) -> String {
        let (ta, tb) = (self.ty(a), self.ty(b));
        let (pre, codes) = self.seq(&[(a, Use::Once), (b, Use::Once)]);
        let [x, y]: [String; 2] = codes.try_into().expect("値は2つ");
        wrap(pre, self.binary_op(imp, ta, tb, x, y))
    }

    /// `and`・`or`。bool 同士なら && と ||。ほかは Python と同じく、左辺の値か右辺の値を返す。
    fn and_or(&mut self, e: &Expr, a: &Expr, b: &Expr, is_and: bool) -> String {
        let OpImpl::AndOr { bool_only } = self.op(e.id) else {
            panic!("and・or の解決が合わない");
        };
        let x = self.expr(a);
        let y = self.expr(b);
        if *bool_only {
            let sym = if is_and { "&&" } else { "||" };
            return format!("({x} {sym} {y})");
        }
        let pick = |t: &str| {
            if is_and {
                format!("pt::truthy({t}) ? {y} : {t}")
            } else {
                format!("pt::truthy({t}) ? {t} : {y}")
            }
        };
        // 右辺は左辺が決めたときだけ評価するので、左辺が単純なら2回書いてよい。
        if self.is_simple(a, true) {
            return format!("({})", pick(&x));
        }
        let t = self.temp();
        format!("({{ {} {t} = {x}; {}; }})", self.cpp(self.ty(a)), pick(&t))
    }

    /// 比較。連鎖の中央の値は1回だけ評価し、前の段が偽なら残りを評価しない。`in` の右辺の
    /// `d.keys()` は、`d` に置き換えて、辞書の `in` にする（評価するものは同じ `d`）。
    fn compare(&mut self, e: &Expr, first: &Expr, rest: &[(CmpOp, Expr)]) -> String {
        let OpImpl::Compare(impls) = self.op(e.id) else {
            panic!("比較の解決が合わない");
        };
        let mut items = vec![first];
        items.extend(rest.iter().map(|(op, x)| match op {
            CmpOp::In | CmpOp::NotIn => self.keys_receiver(x).unwrap_or(x),
            _ => x,
        }));
        let ops: Vec<CmpOp> = rest.iter().map(|(op, _)| *op).collect();
        if ops.len() == 1 {
            let (pre, c) = self.seq(&[(first, Use::Once), (items[1], Use::Once)]);
            let code = self.stage(ops[0], impls[0], &c[0], first, &c[1], items[1]);
            return wrap(pre, code);
        }
        let has_call = items.iter().any(|x| self.calls_user(x));
        let simple: Vec<bool> = items.iter().map(|x| self.is_simple(x, !has_call)).collect();
        let mut pre = String::new();
        let mut x0 = self.expr(first);
        if !simple[0] && !simple[1] {
            let t = self.temp();
            pre = format!("{} {t} = {x0}; ", self.cpp(self.ty(first)));
            x0 = t;
        }
        let code = self.chain(1, x0, &items, &ops, impls, &simple);
        wrap(pre, code)
    }

    /// 連鎖の k 番目の値から先。`prev` は k - 1 番目の値を読む式（評価済みか単純）。
    fn chain(
        &mut self,
        k: usize,
        prev: String,
        items: &[&Expr],
        ops: &[CmpOp],
        impls: &[CmpImpl],
        simple: &[bool],
    ) -> String {
        let cur = self.expr(items[k]);
        let (op, imp, left) = (ops[k - 1], impls[k - 1], items[k - 1]);
        if k == ops.len() {
            return self.stage(op, imp, &prev, left, &cur, items[k]);
        }
        if simple[k] {
            let st = self.stage(op, imp, &prev, left, &cur, items[k]);
            let more = self.chain(k + 1, cur, items, ops, impls, simple);
            return format!("({st} && {more})");
        }
        let t = self.temp();
        let st = self.stage(op, imp, &prev, left, &t, items[k]);
        let decl = format!("{} {t} = {cur};", self.cpp(self.ty(items[k])));
        let more = self.chain(k + 1, t, items, ops, impls, simple);
        format!("({{ {decl} {st} && {more}; }})")
    }

    /// 比較の1段。l と r は値を読む式、le と re はその式（型を見る）。
    fn stage(&mut self, op: CmpOp, imp: CmpImpl, l: &str, le: &Expr, r: &str, re: &Expr) -> String {
        let (lt, rt) = (self.ty(le), self.ty(re));
        match imp {
            CmpImpl::Int => int_cmp(op, as_int(l.to_string(), lt), as_int(r.to_string(), rt)),
            CmpImpl::Bool => int_cmp(op, l.to_string(), r.to_string()),
            // int と float は丸めずに正確に比べる（2**53 + 1 == 2.0**53 は False）。
            CmpImpl::Float => match (*lt == Type::Float, *rt == Type::Float) {
                // float どうしは NaN があるので、同じ式どうしでも g++ は警告しない。
                (true, true) => format!("({l} {} {r})", cmp_symbol(op)),
                (false, _) => format!(
                    "pt::{}_if({}, {r})",
                    cmp_name(op),
                    as_int(l.to_string(), lt)
                ),
                (true, false) => {
                    format!(
                        "pt::{}_fi({l}, {})",
                        cmp_name(op),
                        as_int(r.to_string(), rt)
                    )
                }
            },
            // 演算子が関数の呼び出しになる型は、同じ式どうしでも g++ が警告しない。
            CmpImpl::Str | CmpImpl::Tuple | CmpImpl::None | CmpImpl::Seq | CmpImpl::Unordered => {
                format!("({l} {} {r})", cmp_symbol(op))
            }
            CmpImpl::StrIn { negate } => {
                let sym = if negate { "==" } else { "!=" };
                format!("({r}.find({l}) {sym} pt::Str::npos)")
            }
            CmpImpl::In { negate } => self.contains(l, r, re, negate),
            // == には同じオブジェクトかの近道を入れない（`a == a` も __eq__ の結果。Python と同じ）。
            CmpImpl::Object => match op {
                CmpOp::Eq => format!("pt_eq({l}, {r})"),
                CmpOp::Ne => format!("(!pt_eq({l}, {r}))"),
                CmpOp::Lt => format!("pt_lt({l}, {r})"),
                // Python は __gt__ がなければ、右の __lt__ を左を引数にして呼ぶ。
                CmpOp::Gt => format!("pt_lt({r}, {l})"),
                _ => unreachable!("オブジェクトの <= と >= は型検査が断った"),
            },
            CmpImpl::Is => {
                let not = if op == CmpOp::IsNot { "!" } else { "" };
                format!("({not}({l}).same({r}))")
            }
        }
    }

    /// e が `d.keys()` の呼び出しなら、その受け手 d。
    fn keys_receiver<'e>(&self, e: &'e Expr) -> Option<&'e Expr> {
        let keys = OpImpl::Method(MethodCall::Dict(DictMethod::Keys));
        (self.body.ops.get(&e.id) == Some(&keys)).then(|| method_receiver(e))
    }

    fn if_expr(&mut self, branches: &[(Expr, Expr)], orelse: &Expr) -> String {
        let parts: Vec<(String, String)> = branches
            .iter()
            .map(|(c, v)| (self.cond(c), self.expr(v)))
            .collect();
        let mut code = self.expr(orelse);
        for (c, v) in parts.into_iter().rev() {
            code = format!("({c} ? {v} : {code})");
        }
        code
    }

    fn subscript(&mut self, e: &Expr, base: &Expr, index: &Expr) -> String {
        match self.op(e.id) {
            OpImpl::StrIndex => {
                let (pre, c) = self.seq(&[(base, Use::Once), (index, Use::Once)]);
                let code = format!(
                    "pt::str_index({}, {})",
                    c[0],
                    as_int(c[1].clone(), self.ty(index))
                );
                wrap(pre, code)
            }
            // 添字はリテラルなので、評価しなくてよい。
            OpImpl::TupleIndex(i) => format!("std::get<{i}>({})", self.expr(base)),
            OpImpl::ListIndex | OpImpl::VarTupleIndex | OpImpl::DictIndex => {
                self.get_item(e, base, index)
            }
            OpImpl::Slice(_) => self.slice(base, index),
            op => panic!("添字の解決が合わない: {op:?}"),
        }
    }

    // ---- 呼び出し ----

    fn call(&mut self, e: &Expr, args: &[Arg]) -> String {
        if let Some(code) = self.void_call(e) {
            return format!("({code}, pt::None{{}})");
        }
        match self.op(e.id) {
            OpImpl::Builtin(b) => self.builtin(e, *b, args),
            OpImpl::Call { func } => self.user_call(*func, args),
            OpImpl::NestedCall { def } => self.nested_call(*def, args),
            OpImpl::Method(m) => self.method_call(*m, method_receiver(e), args),
            OpImpl::MethodCall { func } => self.user_method_call(e, *func, args),
            OpImpl::Construct { class } => self.construct(*class, args),
            OpImpl::CallValue => {
                let ExprKind::Call { func, .. } = &e.kind else {
                    panic!("呼び出しでない");
                };
                self.call_value(func, args)
            }
            op => panic!("呼び出しの解決が合わない: {op:?}"),
        }
    }

    /// 値を返さない呼び出し（print・exit・sys.exit・sys.setrecursionlimit と、`a.append(x)` など
    /// None を返すメソッド）なら、void の C++ の式。
    pub(super) fn void_call(&mut self, e: &Expr) -> Option<String> {
        let ExprKind::Call { args, .. } = &e.kind else {
            return None;
        };
        Some(match self.body.ops.get(&e.id)? {
            OpImpl::Method(m) if super::container::returns_none(*m) => {
                self.method_call(*m, method_receiver(e), args)
            }
            OpImpl::Builtin(BuiltinCall::Print) => self.print(args),
            OpImpl::Builtin(BuiltinCall::Exit) | OpImpl::SysExit => match args.first() {
                Some(a) => {
                    let x = arg_expr(a);
                    format!("pt::exit({})", as_int(self.expr(x), self.ty(x)))
                }
                None => "pt::exit(INT64_C(0))".to_string(),
            },
            // 上限は決めない（深い再帰はランタイムの大きなスタックで動く）。引数は評価する。
            OpImpl::SysSetRecursionLimit => {
                let x = arg_expr(&args[0]);
                format!("(void)({})", self.expr(x))
            }
            _ => return None,
        })
    }

    /// `print(*args, sep=, end=, flush=)`。flush= は評価だけして使わない（ランタイムが流す）。
    /// 表示する値の型に利用者の特殊メソッドを持つクラスがあれば、表示の途中で利用者のコード（`__str__`・
    /// `__repr__`）が動き、後ろの引数が読んだ変数やリストを変えうる。そのときは Python と同じく、引数を
    /// すべて評価して一時変数に持ってから表示する（`seq_owned`）。
    fn print(&mut self, args: &[Arg]) -> String {
        let runs_user = args
            .iter()
            .any(|a| !matches!(a, Arg::Keyword(..)) && self.typed_specials(arg_expr(a)));
        if args.iter().any(|a| matches!(a, Arg::Star(_))) {
            return self.print_star(args, runs_user);
        }
        let items: Vec<(&Expr, Use)> = args
            .iter()
            .map(|a| match a {
                Arg::Keyword(k, x) if k.name == "flush" => (x, Use::Discard),
                _ => (arg_expr(a), Use::Once),
            })
            .collect();
        let (pre, codes) = if runs_user {
            self.seq_owned(&items)
        } else {
            self.seq(&items)
        };
        let mut sep = str_lit(" ");
        let mut end = str_lit("\n");
        let mut values = String::new();
        for (a, code) in args.iter().zip(codes) {
            match a {
                Arg::Keyword(k, _) if k.name == "sep" => sep = code,
                Arg::Keyword(k, _) if k.name == "end" => end = code,
                Arg::Keyword(..) => {}
                _ => {
                    values.push_str(", ");
                    values.push_str(&code);
                }
            }
        }
        wrap(pre, format!("pt::print({sep}, {end}{values})"))
    }

    /// 組み込み関数の呼び出し e。
    fn builtin(&mut self, e: &Expr, b: BuiltinCall, args: &[Arg]) -> String {
        use BuiltinCall as C;
        let xs: Vec<&Expr> = args.iter().map(arg_expr).collect();
        let once: Vec<(&Expr, Use)> = xs.iter().map(|x| (*x, Use::Once)).collect();
        match b {
            C::Input => "pt::input_line()".to_string(),
            C::List
            | C::Tuple
            | C::Set
            | C::Dict
            | C::Sorted
            | C::Sum
            | C::MinIter
            | C::MaxIter
            | C::Any
            | C::All
            | C::Enumerate
            | C::Zip
            | C::Reversed
            | C::ReversedRange
            | C::Range
            | C::Map
            | C::Filter => self.iter_builtin(e, b, args),
            C::IntFromStr
            | C::IntFromFloat
            | C::IntFromInt
            | C::FloatFromStr
            | C::FloatFromNum
            | C::StrOf
            | C::AbsInt
            | C::AbsFloat
            | C::LenStr
            | C::Len
            | C::Ord
            | C::Chr => {
                let x = self.expr(xs[0]);
                one_arg(b, x, self.ty(xs[0]), self.ty(e), &self.classes)
            }
            C::IntFromStrBase => {
                let (pre, c) = self.seq(&once);
                let code = format!(
                    "pt::int_from_str({}, {})",
                    c[0],
                    as_int(c[1].clone(), self.ty(xs[1]))
                );
                wrap(pre, code)
            }
            C::BoolOf => self.cond(xs[0]),
            C::Min | C::Max if args.iter().any(|a| matches!(a, Arg::Keyword(..))) => {
                // key= があれば、値を書いた順に評価して配列にし、key で比べる。
                let (pre, c) = self.seq(&once);
                let f = if b == C::Min { "min_by" } else { "max_by" };
                let t = self.cpp(self.ty(e));
                let mut values = Vec::new();
                let mut key = String::new();
                for (a, code) in args.iter().zip(c) {
                    match a {
                        Arg::Keyword(..) => key = code,
                        _ => values.push(code),
                    }
                }
                let n = values.len();
                let code = format!(
                    "pt::{f}(pt::ArrayIter<{t}, {n}>(std::array<{t}, {n}>{{{}}}), {key})",
                    values.join(", ")
                );
                wrap(pre, code)
            }
            C::Min | C::Max => {
                // 波かっこの初期化は左から右に評価する。std::min・max は最初の最小・最大を返す。
                let f = if b == C::Min { "min" } else { "max" };
                let t = self.cpp(self.ty(xs[0]));
                let items: Vec<String> = xs.iter().map(|x| self.expr(x)).collect();
                format!(
                    "std::{f}(std::initializer_list<{t}>{{{}}})",
                    items.join(", ")
                )
            }
            C::PowInt | C::PowFloat | C::PowMod => {
                let (pre, c) = self.seq(&once);
                let code = match b {
                    C::PowInt => format!(
                        "pt::ipow({}, {})",
                        as_int(c[0].clone(), self.ty(xs[0])),
                        as_int(c[1].clone(), self.ty(xs[1]))
                    ),
                    C::PowFloat => format!(
                        "pt::fpow({}, {})",
                        as_float(c[0].clone(), self.ty(xs[0])),
                        as_float(c[1].clone(), self.ty(xs[1]))
                    ),
                    _ => {
                        let ints: Vec<String> = c
                            .iter()
                            .zip(&xs)
                            .map(|(c, x)| as_int(c.clone(), self.ty(x)))
                            .collect();
                        format!("pt::pow_mod({})", ints.join(", "))
                    }
                };
                wrap(pre, code)
            }
            C::DivmodInt | C::DivmodFloat => {
                let (pre, c) = self.seq(&[(xs[0], Use::Many), (xs[1], Use::Many)]);
                let code = if b == C::DivmodInt {
                    let (x, y) = (
                        as_int(c[0].clone(), self.ty(xs[0])),
                        as_int(c[1].clone(), self.ty(xs[1])),
                    );
                    format!(
                        "std::tuple<pt::i64, pt::i64>{{pt::floordiv({x}, {y}), pt::mod({x}, {y})}}"
                    )
                } else {
                    let (x, y) = (
                        as_float(c[0].clone(), self.ty(xs[0])),
                        as_float(c[1].clone(), self.ty(xs[1])),
                    );
                    format!(
                        "std::tuple<double, double>{{pt::ffloordiv({x}, {y}), pt::fmod_py({x}, {y})}}"
                    )
                };
                wrap(pre, code)
            }
            C::LenTuple => {
                let Type::Tuple(items) = self.ty(xs[0]) else {
                    panic!("len のタプルの型が合わない");
                };
                let n = int_lit(items.len() as i64);
                if self.is_simple(xs[0], true) {
                    n
                } else {
                    format!("((void)({}), {n})", self.expr(xs[0]))
                }
            }
            C::Bin => format!("pt::bin({})", as_int(self.expr(xs[0]), self.ty(xs[0]))),
            C::Print | C::Exit => unreachable!("void_call で扱った"),
        }
    }

    /// def した関数の呼び出し。
    fn user_call(&mut self, index: usize, args: &[Arg]) -> String {
        let checked = self.checked;
        let func = &checked.functions[index];
        let f = self.defs[&func.def];
        self.call_def(
            func_name(&f.name.name, index),
            None,
            &param_slots(&f.params),
            &func.params,
            args,
        )
    }

    /// 入れ子の def の呼び出し。
    fn nested_call(&mut self, def: NodeId, args: &[Arg]) -> String {
        let body = self.body;
        let (params, _) = &body.nested[&def];
        let f = self.defs[&def];
        let name = self.nested_ref(def);
        self.call_def(name, None, &param_slots(&f.params), params, args)
    }

    /// def（C++ の名前は name、引数の名前と既定値は ps、その型は params）の呼び出し。引数を書いた順に評価し、
    /// 位置引数・名前つき引数・既定値の順に埋める。メソッドは、受け手 recv を最初に評価して最初の引数にする
    /// （ps と params は self の後の引数）。dataclass を作る呼び出しでは、ps はフィールドの名前と既定値。
    pub(super) fn call_def(
        &mut self,
        name: String,
        recv: Option<&Expr>,
        ps: &[ParamSlot],
        params: &[Type],
        args: &[Arg],
    ) -> String {
        let mut items: Vec<(&Expr, Use)> = recv.iter().map(|r| (*r, Use::Once)).collect();
        items.extend(args.iter().map(|a| (arg_expr(a), Use::Once)));
        let (pre, mut codes) = self.seq(&items);
        let recv_code = recv.map(|_| codes.remove(0));
        let mut slots: Vec<Option<String>> = vec![None; ps.len()];
        let mut next = 0;
        for (a, code) in args.iter().zip(codes) {
            let i = match a {
                Arg::Keyword(k, _) => ps
                    .iter()
                    .position(|(p, _)| *p == k.name)
                    .expect("名前つき引数の名前は型検査で確かめた"),
                _ => {
                    next += 1;
                    next - 1
                }
            };
            slots[i] = Some(code);
        }
        let values: Vec<String> = recv_code
            .into_iter()
            .chain(slots.into_iter().zip(ps).zip(params).map(|((slot, p), t)| {
                slot.unwrap_or_else(|| {
                    let d = p.1.expect("既定値のない引数は型検査で確かめた");
                    const_value(d, t)
                })
            }))
            .collect();
        wrap(pre, format!("{name}({})", values.join(", ")))
    }
}

/// 呼び出し先の引数の名前と既定値（def の引数か、dataclass のフィールド）。
pub(super) type ParamSlot<'e> = (&'e str, Option<&'e Expr>);

/// def の引数の名前と既定値。
pub(super) fn param_slots(ps: &[Param]) -> Vec<ParamSlot<'_>> {
    ps.iter()
        .map(|p| (p.name.name.as_str(), p.default.as_ref()))
        .collect()
}

/// 二項演算子の C++ の式。x と y は評価済みか単純な、値を読む式。ta と tb はその型。
pub(super) fn binary_code(imp: &OpImpl, ta: &Type, tb: &Type, x: String, y: String) -> String {
    let int = |x: String, y: String| (as_int(x, ta), as_int(y, tb));
    let float = |x: String, y: String| (as_float(x, ta), as_float(y, tb));
    match imp {
        OpImpl::IntArith(op) => {
            let f = match op {
                ArithOp::Add => "add",
                ArithOp::Sub => "sub",
                ArithOp::Mul => "mul",
                ArithOp::FloorDiv => "floordiv",
                ArithOp::Mod => "mod",
                ArithOp::Div => unreachable!("int / int は FloatArith"),
            };
            let (x, y) = int(x, y);
            format!("pt::{f}({x}, {y})")
        }
        OpImpl::FloatArith(ArithOp::Div) => {
            // int のオペランドは int のまま渡す（int / int は正確な商を1回だけ丸める）。
            let (x, y) = int(x, y);
            format!("pt::truediv({x}, {y})")
        }
        OpImpl::FloatArith(op) => {
            let (x, y) = float(x, y);
            match op {
                ArithOp::Add => format!("({x} + {y})"),
                ArithOp::Sub => format!("({x} - {y})"),
                ArithOp::Mul => format!("({x} * {y})"),
                ArithOp::FloorDiv => format!("pt::ffloordiv({x}, {y})"),
                ArithOp::Mod => format!("pt::fmod_py({x}, {y})"),
                ArithOp::Div => unreachable!("上で扱った"),
            }
        }
        OpImpl::IntPow => {
            let (x, y) = int(x, y);
            format!("pt::ipow({x}, {y})")
        }
        OpImpl::FloatPow => {
            let (x, y) = float(x, y);
            format!("pt::fpow({x}, {y})")
        }
        OpImpl::IntBit(op) => {
            let (x, y) = int(x, y);
            match op {
                BitOp::And => format!("({x} & {y})"),
                BitOp::Or => format!("({x} | {y})"),
                BitOp::Xor => format!("({x} ^ {y})"),
                BitOp::LShift => format!("pt::lshift({x}, {y})"),
                BitOp::RShift => format!("pt::rshift({x}, {y})"),
            }
        }
        OpImpl::BoolBit(op) => {
            let sym = match op {
                BitOp::And => "&",
                BitOp::Or => "|",
                BitOp::Xor => "^",
                BitOp::LShift | BitOp::RShift => unreachable!("bool のシフトは IntBit"),
            };
            format!("static_cast<bool>({x} {sym} {y})")
        }
        OpImpl::StrConcat => format!("({x} + {y})"),
        OpImpl::StrRepeat { str_on_left: true } => {
            format!("pt::str_repeat({x}, {})", as_int(y, tb))
        }
        OpImpl::StrRepeat { str_on_left: false } => {
            format!("pt::str_repeat({y}, {})", as_int(x, ta))
        }
        OpImpl::TupleConcat => format!("std::tuple_cat({x}, {y})"),
        OpImpl::ListConcat => format!("({x} + {y})"),
        OpImpl::ListRepeat { list_on_left: true } => format!("{x}.repeat({})", as_int(y, tb)),
        OpImpl::ListRepeat {
            list_on_left: false,
        } => format!("{y}.repeat({})", as_int(x, ta)),
        OpImpl::SetOp(op) => {
            let sym = match op {
                SetOp::Or => "|",
                SetOp::And => "&",
                SetOp::Sub => "-",
                SetOp::Xor => "^",
            };
            format!("({x} {sym} {y})")
        }
        op => panic!("二項演算子の解決が合わない: {op:?}"),
    }
}

/// 既定値（定数）の式。型は t（Function::params の型）。
fn const_value(e: &Expr, t: &Type) -> String {
    match (&e.kind, t) {
        (ExprKind::Int(v), _) => int_lit(*v as i64),
        (ExprKind::Float(v), _) => float_lit(*v),
        (ExprKind::Str(s), _) => str_lit(s),
        (ExprKind::Bool(b), _) => b.to_string(),
        (ExprKind::None, _) => "pt::None{}".to_string(),
        (ExprKind::Unary(UnaryOp::Neg, x), _) => match x.kind {
            ExprKind::Int(v) => int_lit(-(v as i64)),
            ExprKind::Float(v) => format!("(-{})", float_lit(v)),
            _ => panic!("既定値が定数でない"),
        },
        (ExprKind::Tuple(xs), Type::Tuple(ts)) => {
            let items: Vec<String> = xs.iter().zip(ts).map(|(x, t)| const_value(x, t)).collect();
            // 定数のタプルにクラスはない。
            format!("{}{{{}}}", cpp_type(t, &[]), items.join(", "))
        }
        _ => panic!("既定値が定数でない: {}", dump_expr(e)),
    }
}

/// メソッドの呼び出し `a.m(...)` の受け手 a。
pub(super) fn method_receiver(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Call { func, .. } => match &func.kind {
            ExprKind::Attribute(base, _) => base,
            _ => panic!("メソッドの呼び出しの形でない: {}", dump_expr(e)),
        },
        _ => panic!("呼び出しでない: {}", dump_expr(e)),
    }
}

/// 名前が組み込みの range を指す呼び出しなら、その引数。
pub(super) fn range_args<'e>(
    refs: &std::collections::HashMap<NodeId, Ref>,
    e: &'e Expr,
) -> Option<&'e [Arg]> {
    if let ExprKind::Call { func, args } = &e.kind
        && let ExprKind::Name(_) = func.kind
        && refs.get(&func.id) == Some(&Ref::Builtin(crate::sema::builtins::Builtin::Range))
    {
        return Some(args);
    }
    None
}
