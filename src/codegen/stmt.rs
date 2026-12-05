//! 文の生成。potto のブロック（for・while・if の枝）は C++ のブロックにし、変数は名前解決が
//! 決めた場所（`Resolution::declares`、`hoisted`）で宣言する。

use super::expr::{as_int, range_args};
use super::names::{UNUSED, cpp_type, int_lit};
use super::{Gen, Mode};
use crate::sema::checked::OpImpl;
use crate::syntax::ast::*;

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

impl Gen<'_> {
    pub(super) fn stmts(&mut self, ss: &[Stmt]) {
        for s in ss {
            self.stmt(s);
        }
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
                | StmtKind::Global(_)
                | StmtKind::Nonlocal(_)
                | StmtKind::Import { .. }
                | StmtKind::Pass
                | StmtKind::Del(_)
                | StmtKind::Break
                | StmtKind::Continue
                | StmtKind::Error
        );
        if self.mode == Mode::Run && runs {
            let line = self.line_of(s.span);
            self.line(&format!("POTTO_LINE({line});"));
        }
        match &s.kind {
            StmtKind::Expr(e) => self.expr_stmt(e),
            StmtKind::Assign { targets, value } => {
                if let [target] = targets.as_slice()
                    && self.self_append(target, value)
                {
                    return;
                }
                let code = self.expr(value);
                if let [target] = targets.as_slice() {
                    self.assign_to(target, code);
                } else {
                    // a = b = v は v を1回だけ評価し、左から順に入れる。
                    let t = self.temp();
                    self.line(&format!("{} {t} = {code};", cpp_type(self.ty(value))));
                    for target in targets {
                        self.assign_to(target, t.clone());
                    }
                }
            }
            StmtKind::AnnAssign {
                target,
                value: Some(v),
                ..
            } => {
                let code = self.expr(v);
                self.assign_to(target, code);
            }
            StmtKind::AnnAssign {
                target,
                value: None,
                ..
            } => {
                // 型注釈だけの文。変数を作る場所なら、値を入れずに宣言する。
                let v = self.var_of(target.id);
                if self.checked.res.declares.contains(&target.id) && !self.is_global(v) {
                    let ty = cpp_type(self.var_type(v));
                    let decl = format!("{UNUSED}{ty} {}{{}};", self.var_code(v));
                    self.line(&decl);
                }
            }
            StmtKind::AugAssign { target, value, .. } => self.aug_assign(s.id, target, value),
            StmtKind::If { branches, orelse } => self.if_stmt(s.id, branches, orelse.as_ref()),
            StmtKind::While { cond, body } => {
                // `while 1` は `while (true)` にする。g++ が本体の後へ進まないとわかるように
                // （型検査はそう決めているので、-Wreturn-type の警告にしない）。
                let mut c = if cond.is_always_true() {
                    "true".to_string()
                } else {
                    self.cond(cond)
                };
                if self.mode == Mode::Run {
                    c = format!("(POTTO_LINE({}), {c})", self.line_of(cond.span));
                }
                self.line(&format!("while ({c}) {{"));
                self.block(body);
                self.line("}");
            }
            StmtKind::For { target, iter, body } => {
                self.line("{");
                self.depth += 1;
                match range_args(&self.checked.res.refs, iter) {
                    Some(args) => self.range_for(target, args, body),
                    None => self.str_for(target, iter, body),
                }
                self.depth -= 1;
                self.line("}");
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
            StmtKind::Def(_)
            | StmtKind::Global(_)
            | StmtKind::Nonlocal(_)
            | StmtKind::Import { .. }
            | StmtKind::Pass
            | StmtKind::Del(_)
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
        if matches!(self.body.ops.get(&e.id), Some(OpImpl::Call { .. })) {
            self.line(&format!("{code};"));
        } else {
            self.line(&format!("(void)({code});"));
        }
    }

    // ---- 代入 ----

    /// 変数に値を入れる。`target` がその変数を作る場所なら宣言する（モジュールの変数は
    /// ファイルの先頭で宣言済みなので、代入だけにする）。
    fn store(&mut self, target: NodeId, value: String) {
        let v = self.var_of(target);
        let name = self.var_code(v);
        if self.checked.res.declares.contains(&target) && !self.is_global(v) {
            let ty = cpp_type(self.var_type(v));
            let decl = format!("{UNUSED}{ty} {name} = {value};");
            self.line(&decl);
        } else {
            self.line(&format!("{name} = {value};"));
        }
    }

    /// 代入先（名前か、名前のタプル）に値を入れる。タプルは値を一時変数に入れてから、
    /// 左から順に分けて入れる（`a, b = b, a` は右辺をすべて評価してから入れる）。
    fn assign_to(&mut self, target: &Expr, value: String) {
        match &target.kind {
            ExprKind::Name(_) => self.store(target.id, value),
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                let t = self.temp();
                self.line(&format!("{} {t} = {value};", cpp_type(self.ty(target))));
                for (i, x) in xs.iter().enumerate() {
                    self.assign_to(x, format!("std::get<{i}>({t})"));
                }
            }
            _ => panic!("型検査を通らない代入先: {}", dump_expr(target)),
        }
    }

    /// `x += v`。演算子の解決は文の id にある。
    fn aug_assign(&mut self, id: NodeId, target: &Expr, value: &Expr) {
        let imp = self.op(id);
        if *imp == OpImpl::StrConcat && self.append(target, value) {
            return;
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
    /// 変数に、それを書き換えうる関数の呼び出しの結果を足すときは、Python と同じく先に元の値を
    /// 読む必要があるので、false を返す（呼び出し元が `x = x + v` として書く）。
    fn append(&mut self, target: &Expr, value: &Expr) -> bool {
        let v = self.var_of(target.id);
        if self.is_global(v) && self.calls_user(value) {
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
                let ty = cpp_type(self.var_type(v));
                let decl = format!("{UNUSED}{ty} {}{{}};", self.var_code(v));
                self.line(&decl);
            }
        }
        for (i, (c, b)) in branches.iter().enumerate() {
            let mut cond = self.cond(c);
            if i > 0 && self.mode == Mode::Run {
                cond = format!("(POTTO_LINE({}), {cond})", self.line_of(c.span));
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

    /// ループの本体。対象の変数に値を入れてから本体を書く。
    fn loop_body(&mut self, target: &Expr, value: String, body: &Block) {
        self.depth += 1;
        self.store(target.id, value);
        self.stmts(&body.stmts);
        self.depth -= 1;
    }

    /// `for c in s`。s は1回だけ評価し、その値を1バイトずつ回る（本体で s を書き換えてもよい）。
    fn str_for(&mut self, target: &Expr, iter: &Expr, body: &Block) {
        let code = self.expr(iter);
        let (s, ch) = (self.temp(), self.temp());
        self.line(&format!("const pt::Str {s} = {code};"));
        self.line(&format!("for (const char {ch} : {s}) {{"));
        self.loop_body(target, format!("pt::Str(1, {ch})"), body);
        self.line("}");
    }

    /// range の引数を1回だけ評価する。整数リテラルはそのまま使う。ただし step の 0 は一時変数に
    /// 入れる（リテラルのままだと、`check_range_step` の後の割り算に g++ が -Wdiv-by-zero を出す）。
    fn range_value(&mut self, x: &Expr, is_step: bool) -> String {
        let code = as_int(self.expr(x), self.ty(x));
        if int_literal(x).is_some_and(|v| !is_step || v != 0) {
            return code;
        }
        let t = self.temp();
        self.line(&format!("pt::i64 {t} = {code};"));
        t
    }

    /// `for i in range(...)`。引数は始まり・終わり・step の順に1回ずつ評価する。step が 1 か -1 の
    /// リテラルなら素直なループにし、ほかは要素の数を u64 で数える。どちらも、終わりが 64 ビットの
    /// 端でもカウンタをあふれさせない。
    fn range_for(&mut self, target: &Expr, args: &[Arg], body: &Block) {
        let pos: Vec<&Expr> = args
            .iter()
            .map(|a| match a {
                Arg::Positional(x) | Arg::Inclusive(x) => x,
                _ => panic!("range の引数は位置引数だけ"),
            })
            .collect();
        let stop_index = if pos.len() == 1 { 0 } else { 1 };
        let inclusive = matches!(args[stop_index], Arg::Inclusive(_));
        let a = match pos.len() {
            1 => int_lit(0),
            _ => self.range_value(pos[0], false),
        };
        let b = self.range_value(pos[stop_index], false);
        let step = pos.get(2).copied();
        let step_lit = match step {
            None => Some(1),
            Some(x) => int_literal(x),
        };
        let s = match step {
            None => int_lit(1),
            Some(x) => self.range_value(x, true),
        };
        let c = self.temp();
        if let Some(d @ (1 | -1)) = step_lit {
            let (lt, inc) = if d == 1 { ("<", "++") } else { (">", "--") };
            if inclusive {
                self.line(&format!("if ({a} {lt}= {b}) {{"));
                self.depth += 1;
                self.line(&format!("pt::i64 {c} = {a};"));
                self.line("do {");
                self.loop_body(target, c.clone(), body);
                self.line(&format!("}} while ({c} != {b} && ({inc}{c}, true));"));
                self.depth -= 1;
                self.line("}");
            } else {
                self.line(&format!(
                    "for (pt::i64 {c} = {a}; {c} {lt} {b}; {inc}{c}) {{"
                ));
                self.loop_body(target, c, body);
                self.line("}");
            }
            return;
        }
        let up = step_lit.filter(|&v| v != 0).map(|v| v > 0);
        if up.is_none() {
            self.line(&format!("pt::check_range_step({s});"));
        }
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
        self.loop_body(target, value, body);
        self.line(&format!("}} while ({c}++ != {n});"));
        self.depth -= 1;
        self.line("}");
    }

    // ---- input: ----

    fn input(&mut self, decls: &[InputDecl]) {
        for d in decls {
            if self.mode == Mode::Run {
                let line = self.line_of(d.span);
                self.line(&format!("POTTO_LINE({line});"));
            }
            let read = match d.ty {
                InputType::Int => "pt::read_int()".to_string(),
                // int1 は読んだ値から 1 を引く。
                InputType::Int1 => format!("pt::sub(pt::read_int(), {})", int_lit(1)),
                InputType::Float => "pt::read_float()".to_string(),
                InputType::Str => "pt::read_token()".to_string(),
                _ => panic!("型検査を通らない input: の型"),
            };
            for n in &d.names {
                self.store(n.id, read.clone());
            }
        }
    }
}
