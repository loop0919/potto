//! 文の生成。potto のブロック（for・while・if の枝）は C++ のブロックにし、変数は名前解決が
//! 決めた場所（`Resolution::declares`、`hoisted`、`predeclared`）で宣言する。

use super::expr::as_int;
use super::names::{UNUSED, cpp_type, int_lit, nested_name};
use super::{Gen, Mode};
use crate::sema::checked::OpImpl;
use crate::sema::resolve::VarId;
use crate::sema::types::Type;
use crate::syntax::ast::*;

/// 評価した `range(...)`（`range_bounds`）。値を読む式は、整数リテラルか一時変数。
pub(super) struct RangeBounds {
    start: String,
    stop: String,
    step: String,
    /// step がリテラルなら、その値（書いていなければ 1）。
    step_lit: Option<i64>,
    /// 終わりを含む（`range(a, =b)`）。
    inclusive: bool,
    /// 評価した値を入れた一時変数。
    pub(super) temps: Vec<String>,
}

/// 整数リテラル（負も可）の値。
fn int_literal(x: &Expr) -> Option<i64> {
    match &x.kind {
        ExprKind::Int(v) => Some(*v as i64),
        ExprKind::Unary(UnaryOp::Neg, inner) => match inner.kind {
            ExprKind::Int(v) => Some(-(v as i64)),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Gen<'a> {
    pub(super) fn stmts(&mut self, ss: &[Stmt]) {
        let checked = self.checked;
        for s in ss {
            // 入れ子の def が使う変数のうち、def 文より後で作るもの（ブロックの最初の文の前）。
            for &v in checked.res.predeclared.get(&s.id).into_iter().flatten() {
                self.declare_empty(v);
            }
            self.stmt(s);
        }
    }

    /// 変数を、値を入れずに宣言する。
    fn declare_empty(&mut self, v: VarId) {
        let ty = self.cpp(self.var_type(v));
        let decl = format!("{UNUSED}{ty} {}{{}};", self.var_code(v));
        self.line(&decl);
    }

    fn block(&mut self, b: &Block) {
        self.depth += 1;
        self.stmts(&b.stmts);
        self.depth -= 1;
    }

    fn stmt(&mut self, s: &Stmt) {
        let runs = !matches!(
            s.kind,
            StmtKind::Def(_)
                | StmtKind::Class(_)
                | StmtKind::Global(_)
                | StmtKind::Nonlocal(_)
                | StmtKind::Import { .. }
                | StmtKind::Pass
                | StmtKind::Break
                | StmtKind::Continue
                | StmtKind::Error
        );
        if self.mode == Mode::Run && runs {
            let mark = self.mark_line(s.span);
            self.line(&format!("{mark};"));
        }
        match &s.kind {
            StmtKind::Expr(e) => self.expr_stmt(e),
            StmtKind::Assign { targets, value } => {
                if let [target] = targets.as_slice()
                    && self.self_append(target, value)
                {
                    return;
                }
                if let [target] = targets.as_slice()
                    && let ExprKind::Subscript(base, index) = &target.kind
                {
                    // 値を先に、対象と添字を後に評価する。
                    return self.store_item(target, (base, index), value);
                }
                if let [target] = targets.as_slice()
                    && let ExprKind::Attribute(base, name) = &target.kind
                {
                    // 値を先に、受け手を後に評価する。
                    return self.store_field((base, name), value);
                }
                let code = self.expr(value);
                if let [target] = targets.as_slice() {
                    self.assign_to(target, code);
                } else {
                    // a = b = v は v を1回だけ評価し、左から順に入れる。
                    let t = self.temp();
                    self.line(&format!("{} {t} = {code};", self.cpp(self.ty(value))));
                    for target in targets {
                        self.assign_to(target, t.clone());
                    }
                }
            }
            StmtKind::AnnAssign {
                target,
                value: Some(v),
                ..
            } => match &target.kind {
                ExprKind::Attribute(base, name) => self.store_field((base, name), v),
                _ => {
                    let code = self.expr(v);
                    self.assign_to(target, code);
                }
            },
            StmtKind::AnnAssign {
                target,
                value: None,
                ..
            } if matches!(target.kind, ExprKind::Attribute(..)) => {
                let ExprKind::Attribute(base, _) = &target.kind else {
                    unreachable!("上で確かめた");
                };
                self.annotate_field(base);
            }
            StmtKind::AnnAssign {
                target,
                value: None,
                ..
            } => {
                // 型注釈だけの文。変数を作る場所なら、値を入れずに宣言する。
                let v = self.var_of(target.id);
                if self.checked.res.declares.contains(&target.id) && !self.is_global(v) {
                    let ty = self.cpp(self.var_type(v));
                    let decl = format!("{UNUSED}{ty} {}{{}};", self.var_code(v));
                    self.line(&decl);
                }
            }
            StmtKind::AugAssign { target, value, .. } => self.aug_assign(s.id, target, value),
            StmtKind::If { branches, orelse } => self.if_stmt(s.id, branches, orelse.as_ref()),
            StmtKind::While { cond, body } => {
                // `while 1` は `while (true)` にする。g++ が本体の後へ進まないとわかるように
                // （型検査はそう決めているので、-Wreturn-type の警告にしない）。
                let mark = self.mark_line(cond.span);
                let mut c = if cond.is_always_true() {
                    "true".to_string()
                } else {
                    self.cond(cond)
                };
                if self.mode == Mode::Run {
                    c = format!("({mark}, {c})");
                }
                self.line(&format!("while ({c}) {{"));
                self.block(body);
                self.line("}");
            }
            StmtKind::For { target, iter, body } => {
                self.each(iter, &mut |g, x| {
                    g.assign_to(target, x.to_string());
                    g.stmts(&body.stmts);
                });
            }
            StmtKind::Break => self.line("break;"),
            StmtKind::Continue => self.line("continue;"),
            StmtKind::Return(Some(e)) => {
                let code = self.expr(e);
                self.line(&format!("return {code};"));
            }
            StmtKind::Return(None) => self.line("return pt::None{};"),
            StmtKind::Assert { test, msg } => {
                let c = self.cond(test);
                match msg {
                    None => self.line(&format!("pt::assert_({c});")),
                    Some(m) => {
                        // Python と同じく、文言は失敗したときだけ作る。
                        let mc = self.expr(m);
                        self.line(&format!(
                            "pt::assert_({c}, [&] {{ return pt::to_str({mc}); }});"
                        ));
                    }
                }
            }
            StmtKind::Input(decls) => self.input(decls),
            StmtKind::Del(targets) => {
                for t in targets {
                    self.del_item(t);
                }
            }
            StmtKind::Def(f) => self.nested_def(s.id, f),
            // class 文そのものは何も書かない（構造体とメソッドは、プログラムの頭と関数に書く）。
            StmtKind::Class(_)
            | StmtKind::Global(_)
            | StmtKind::Nonlocal(_)
            | StmtKind::Import { .. }
            | StmtKind::Pass
            | StmtKind::Error => {}
        }
    }

    /// 式文。値を返さない呼び出しはそのまま、def した関数の呼び出しは値を捨て、単純な式
    /// （docstring など）は何もしない。
    fn expr_stmt(&mut self, e: &Expr) {
        if let Some(code) = self.void_call(e) {
            self.line(&format!("{code};"));
            return;
        }
        if self.is_simple(e, true) {
            return;
        }
        let code = self.expr(e);
        if matches!(
            self.body.ops.get(&e.id),
            Some(
                OpImpl::Call { .. }
                    | OpImpl::NestedCall { .. }
                    | OpImpl::MethodCall { .. }
                    | OpImpl::Construct { .. }
            )
        ) {
            self.line(&format!("{code};"));
        } else {
            self.line(&format!("(void)({code});"));
        }
    }

    /// 入れ子の def 文。生成する def（今のコードの `Body::nested` にあるもの）を、参照で取り込むラムダの
    /// 変数にする。本体の中の自分は `self`。本体の中に入れ子の def があれば、そこから呼べるように、
    /// 本体の先頭で同じ名前の参照を作る（ラムダの変数は、自分の初期化の式の中では使えない）。
    /// モジュール直下の def 文と、使わない入れ子の def は何も書かない。
    fn nested_def(&mut self, id: NodeId, f: &FuncDef) {
        let body = self.body;
        let Some((params, ret)) = body.nested.get(&id) else {
            return;
        };
        let name = nested_name(&f.name.name, id);
        let mut ps = vec![format!("{UNUSED}this auto&& self")];
        for (p, t) in f.params.iter().zip(params) {
            let v = self.var_of(p.name.id);
            ps.push(format!("{UNUSED}{} {}", self.param(t), self.var_code(v)));
        }
        self.line(&format!(
            "{UNUSED}auto {name} = [&]({}) -> {} {{",
            ps.join(", "),
            self.cpp(ret)
        ));
        // 本体の行は、本体の中だけのもの。def 文の後の今の行は変えない。
        let saved_line = self.cur_line;
        self.depth += 1;
        if self.mode == Mode::Run {
            self.line("pt::LineGuard t_line;");
        }
        let mut inner = false;
        each_def_in(&f.body.stmts, &mut |s, _| {
            inner |= body.nested.contains_key(&s.id)
        });
        if inner {
            self.line(&format!("{UNUSED}auto& {name} = self;"));
        }
        self.nested_stack.push(id);
        self.stmts(&f.body.stmts);
        self.nested_stack.pop();
        if *ret == Type::None {
            self.line("return pt::None{};");
        }
        self.depth -= 1;
        self.cur_line = saved_line;
        self.line("};");
    }

    // ---- 代入 ----

    /// 変数に値を入れる。`target` がその変数を作る場所なら宣言する（モジュールの変数は
    /// ファイルの先頭で宣言済みなので、代入だけにする）。
    fn store(&mut self, target: NodeId, value: String) {
        let v = self.var_of(target);
        let name = self.var_code(v);
        if self.checked.res.declares.contains(&target) && !self.is_global(v) {
            let ty = self.cpp(self.var_type(v));
            let decl = format!("{UNUSED}{ty} {name} = {value};");
            self.line(&decl);
        } else {
            self.line(&format!("{name} = {value};"));
        }
    }

    /// 代入先（名前・添字か、それらのタプル）に値を入れる。名前でない代入先には、評価済みの
    /// 値（一時変数か、それを読む式）を渡す。タプルは値を一時変数に入れてから、左から順に分けて
    /// 入れる（`a, b = b, a` は右辺をすべて評価してから入れる）。値がリスト・可変長タプル・繰り返しの
    /// 値なら、数を確かめて（build でも止める）配列にしてから分ける。
    pub(super) fn assign_to(&mut self, target: &Expr, value: String) {
        match &target.kind {
            ExprKind::Name(_) => self.store(target.id, value),
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                let t = self.temp();
                let decl = match self.ty(target) {
                    Type::List(_) | Type::VarTuple(_) => {
                        format!("auto {t} = pt::unpack<{}>({value});", xs.len())
                    }
                    Type::Iter(_) => format!("auto {t} = pt::unpack_iter<{}>({value});", xs.len()),
                    ty => format!("{} {t} = {value};", self.cpp(ty)),
                };
                self.line(&decl);
                for (i, x) in xs.iter().enumerate() {
                    self.assign_to(x, format!("std::get<{i}>({t})"));
                }
            }
            ExprKind::Subscript(base, index) => self.set_item(target, (base, index), &value),
            ExprKind::Attribute(base, name) => self.set_field((base, name), &value),
            _ => panic!("型検査を通らない代入先: {}", dump_expr(target)),
        }
    }

    /// `x += v`。演算子の解決は文の id にある。
    fn aug_assign(&mut self, id: NodeId, target: &Expr, value: &Expr) {
        let imp = self.op(id);
        if let ExprKind::Subscript(base, index) = &target.kind {
            return self.aug_item(target, imp, (base, index), value);
        }
        if let ExprKind::Attribute(base, name) = &target.kind {
            return self.aug_field(target, imp, (base, name), value);
        }
        if *imp == OpImpl::StrConcat && self.append(target, value) {
            return;
        }
        if super::container::is_in_place(imp) {
            return self.var_in_place(imp, target, value);
        }
        let name = self.var_code(self.var_of(target.id));
        let code = self.binary(imp, target, value);
        self.line(&format!("{name} = {code};"));
    }

    /// `x = x + v`（x は str の変数）を、`x += v` と同じくその場で足す。CPython も関数の変数では
    /// その場で足すので、1文字ずつ足すループが2乗の時間にならない。できなければ false。
    fn self_append(&mut self, target: &Expr, value: &Expr) -> bool {
        let ExprKind::Binary(BinOp::Add, left, right) = &value.kind else {
            return false;
        };
        if !matches!(target.kind, ExprKind::Name(_))
            || !matches!(left.kind, ExprKind::Name(_))
            || self.body.ops.get(&value.id) != Some(&OpImpl::StrConcat)
            || self.checked.res.declares.contains(&target.id)
            || self.var_of(left.id) != self.var_of(target.id)
        {
            return false;
        }
        self.append(target, right)
    }

    /// str の変数 target の後ろに value を足す（`name += value;`）。value を評価してから足すので、
    /// value が target を読んでも元の値を読む（`s = s + s` は2倍になる）。ただし、モジュールの
    /// 変数（と入れ子の def が値を入れる変数）に、それを書き換えうる関数の呼び出しの結果を足すときは、
    /// Python と同じく先に元の値を読む必要があるので、false を返す（呼び出し元が `x = x + v` として
    /// 書く）。
    fn append(&mut self, target: &Expr, value: &Expr) -> bool {
        let v = self.var_of(target.id);
        if self.shared(v) && self.calls_user(value) {
            return false;
        }
        let code = self.expr(value);
        let name = self.var_code(v);
        self.line(&format!("{name} += {code};"));
        true
    }

    // ---- if ----

    fn if_stmt(&mut self, id: NodeId, branches: &[(Expr, Block)], orelse: Option<&Block>) {
        let checked = self.checked;
        // すべての枝で作る変数は、if の前で宣言する（モジュールの変数は宣言済み）。
        for &v in checked.res.hoisted.get(&id).into_iter().flatten() {
            if !self.is_global(v) {
                self.declare_empty(v);
            }
        }
        for (i, (c, b)) in branches.iter().enumerate() {
            let mark = (i > 0).then(|| self.mark_line(c.span));
            let mut cond = self.cond(c);
            if let Some(mark) = mark
                && self.mode == Mode::Run
            {
                cond = format!("({mark}, {cond})");
            }
            if i == 0 {
                self.line(&format!("if ({cond}) {{"));
            } else {
                self.line(&format!("}} else if ({cond}) {{"));
            }
            self.block(b);
        }
        if let Some(b) = orelse {
            self.line("} else {");
            self.block(b);
        }
        self.line("}");
    }

    // ---- for ----

    /// ループの本体。要素を読む式 value を body に渡す。
    fn loop_body(&mut self, value: String, body: &mut dyn FnMut(&mut Gen<'a>, &str)) {
        self.depth += 1;
        body(self, &value);
        self.depth -= 1;
    }

    /// range の引数を1回だけ評価する。整数リテラルはそのまま使う。ただし step の 0 は一時変数に
    /// 入れる（リテラルのままだと、`check_range_step` の後の割り算に g++ が -Wdiv-by-zero を出す）。
    /// 一時変数に入れたら、その名前を temps に足す。
    fn range_value(&mut self, x: &Expr, is_step: bool, temps: &mut Vec<String>) -> String {
        let code = as_int(self.expr(x), self.ty(x));
        if int_literal(x).is_some_and(|v| !is_step || v != 0) {
            return code;
        }
        let t = self.temp();
        self.line(&format!("pt::i64 {t} = {code};"));
        temps.push(t.clone());
        t
    }

    /// `range(...)` の引数を、始まり・終わり・step の順に1回ずつ評価する（Python の range を作るところ）。
    /// step がリテラルでなければ、ここで 0 でないことを確かめる。
    pub(super) fn range_bounds(&mut self, args: &[Arg]) -> RangeBounds {
        let pos: Vec<&Expr> = args
            .iter()
            .map(|a| match a {
                Arg::Positional(x) | Arg::Inclusive(x) => x,
                _ => panic!("range の引数は位置引数だけ"),
            })
            .collect();
        let mut temps = Vec::new();
        let stop_index = if pos.len() == 1 { 0 } else { 1 };
        let inclusive = matches!(args[stop_index], Arg::Inclusive(_));
        let start = match pos.len() {
            1 => int_lit(0),
            _ => self.range_value(pos[0], false, &mut temps),
        };
        let stop = self.range_value(pos[stop_index], false, &mut temps);
        let step = pos.get(2).copied();
        let step_lit = match step {
            None => Some(1),
            Some(x) => int_literal(x),
        };
        let step_code = match step {
            None => int_lit(1),
            Some(x) => self.range_value(x, true, &mut temps),
        };
        if !matches!(step_lit, Some(v) if v != 0) {
            self.line(&format!("pt::check_range_step({step_code});"));
        }
        RangeBounds {
            start,
            stop,
            step: step_code,
            step_lit,
            inclusive,
            temps,
        }
    }

    /// 評価した range（`range_bounds`）を回し、要素を読む式を body に渡す。step が 1 か -1 のリテラルなら
    /// 素直なループにし、ほかは要素の数を u64 で数える。どちらも、終わりが 64 ビットの端でもカウンタを
    /// あふれさせない。
    pub(super) fn range_loop(&mut self, r: &RangeBounds, body: &mut dyn FnMut(&mut Gen<'a>, &str)) {
        let (a, b, s, inclusive) = (&r.start, &r.stop, &r.step, r.inclusive);
        let c = self.temp();
        if let Some(d @ (1 | -1)) = r.step_lit {
            let (lt, inc) = if d == 1 { ("<", "++") } else { (">", "--") };
            if inclusive {
                self.line(&format!("if ({a} {lt}= {b}) {{"));
                self.depth += 1;
                self.line(&format!("pt::i64 {c} = {a};"));
                self.line("do {");
                self.loop_body(c.clone(), body);
                self.line(&format!("}} while ({c} != {b} && ({inc}{c}, true));"));
                self.depth -= 1;
                self.line("}");
            } else {
                self.line(&format!(
                    "for (pt::i64 {c} = {a}; {c} {lt} {b}; {inc}{c}) {{"
                ));
                self.loop_body(c, body);
                self.line("}");
            }
            return;
        }
        let up = r.step_lit.filter(|&v| v != 0).map(|v| v > 0);
        let by_sign = |p: String, n: String| match up {
            Some(true) => p,
            Some(false) => n,
            None => format!("({s} > 0 ? {p} : {n})"),
        };
        let (lt, gt) = if inclusive { ("<=", ">=") } else { ("<", ">") };
        let cond = by_sign(format!("{a} {lt} {b}"), format!("{a} {gt} {b}"));
        let mut dist = by_sign(
            format!("pt::u64({b}) - pt::u64({a})"),
            format!("pt::u64({a}) - pt::u64({b})"),
        );
        if !inclusive {
            dist = format!("({dist}) - 1");
        }
        let abs = by_sign(format!("pt::u64({s})"), format!("0 - pt::u64({s})"));
        let n = self.temp();
        self.line(&format!("if ({cond}) {{"));
        self.depth += 1;
        // n は最後の要素の番号。k 番目の要素は a + k * step（u64 で巻き戻して計算し、値は収まる）。
        self.line(&format!("const pt::u64 {n} = ({dist}) / ({abs});"));
        self.line(&format!("pt::u64 {c} = 0;"));
        self.line("do {");
        let value = format!("pt::i64(pt::u64({a}) + {c} * pt::u64({s}))");
        self.loop_body(value, body);
        self.line(&format!("}} while ({c}++ != {n});"));
        self.depth -= 1;
        self.line("}");
    }

    // ---- input: ----

    /// `input:` のブロック。宣言ごとに、配列の数を外側の配列から順に（タプルの中は左から）1回ずつ
    /// 評価してから、トークンを読む。名前を並べた宣言（`a, b: [int; n]`）も数の評価は1回で、
    /// 名前ごとに読む。
    fn input(&mut self, decls: &[InputDecl]) {
        for d in decls {
            if self.mode == Mode::Run {
                let mark = self.mark_line(d.span);
                self.line(&format!("{mark};"));
            }
            let mut counts = Vec::new();
            self.input_counts(&d.ty, &mut counts);
            let (read, _) = read_code(&d.ty, &mut counts.into_iter());
            for n in &d.names {
                self.store(n.id, read.clone());
            }
        }
    }

    /// t の中の配列の数を、外側から順に評価して counts に並べる。整数リテラルはそのまま使い、
    /// ほかは一時変数に入れる（後の数の評価や、要素を読む間に変わらないように）。
    fn input_counts(&mut self, t: &InputType, counts: &mut Vec<String>) {
        match t {
            InputType::Array(elem, len) => {
                let n = match int_literal(len) {
                    Some(v) => int_lit(v),
                    None => {
                        let code = as_int(self.expr(len), self.ty(len));
                        let n = self.temp();
                        self.line(&format!("const pt::i64 {n} = {code};"));
                        n
                    }
                };
                counts.push(n);
                self.input_counts(elem, counts);
            }
            InputType::Tuple(items) => {
                for t in items {
                    self.input_counts(t, counts);
                }
            }
            InputType::Int
            | InputType::Int1
            | InputType::Float
            | InputType::Str
            | InputType::Error => {}
        }
    }
}

/// t の値を読む式と、その型。配列の数は、`input_counts` が並べた順に counts から取る。
/// 配列は `pt::read_list(数, 要素を1つ読む関数)`、タプルは波かっこの初期化（要素を左から読む）。
fn read_code(t: &InputType, counts: &mut impl Iterator<Item = String>) -> (String, Type) {
    match t {
        InputType::Int => ("pt::read_int()".to_string(), Type::Int),
        // int1 は読んだ値から 1 を引く。
        InputType::Int1 => (
            format!("pt::sub(pt::read_int(), {})", int_lit(1)),
            Type::Int,
        ),
        InputType::Float => ("pt::read_float()".to_string(), Type::Float),
        InputType::Str => ("pt::read_token()".to_string(), Type::Str),
        InputType::Array(elem, _) => {
            let n = counts.next().expect("数は input_counts が評価した");
            let (item, ty) = read_code(elem, counts);
            let code = format!("pt::read_list({n}, [&] {{ return {item}; }})");
            (code, Type::list(ty))
        }
        InputType::Tuple(items) => {
            let (codes, types): (Vec<String>, Vec<Type>) =
                items.iter().map(|t| read_code(t, counts)).unzip();
            let ty = Type::Tuple(types);
            // input: の型にクラスはない。
            (
                format!("{}{{{}}}", cpp_type(&ty, &[]), codes.join(", ")),
                ty,
            )
        }
        InputType::Error => panic!("型検査を通らない input: の型"),
    }
}
