//! C++ の生成。構文木と型検査の結果（`Checked`）から、1つの C++ のプログラムを作る。
//! 名前・型・リテラルは names.rs、式は expr.rs、文は stmt.rs。
//!
//! 生成する C++ の並び：`#include "potto.hpp"`（Run のときだけ）、モジュールの変数
//! （`static 型 g_x{};`）、全インスタンスの宣言、全インスタンスの定義、`static int potto_main()`
//! （モジュール直下のコード）、`int main()`。ランタイムは含まない。
//!
//! - 式は Python と同じく左から右に評価する。副作用か失敗のありうる値が2つ以上並ぶときは、
//!   GNU の文の式 `({ ... })` の中で、最後のもの以外を一時変数に入れてから使う（expr.rs の `seq`）。
//! - Run のときだけ、各文の前と while の条件の前に `POTTO_LINE(行)` を出し、関数の本体の先頭に
//!   `pt::LineGuard` を置く（呼び出しから戻ったら呼び出し元の行に戻す）。
//! - 一度も値として読まれない変数と引数には `[[maybe_unused]]` を付ける（`-Wall -Wextra -Werror`
//!   で警告にしないため。Python では使わない変数を書いてよい）。

mod expr;
mod names;
mod stmt;

use std::collections::{HashMap, HashSet};

use crate::sema::resolve::{Ref, VarId, VarKind};
use crate::sema::types::Type;
use crate::sema::{Body, Checked, Instance};
use crate::source::{SourceFile, Span};
use crate::syntax::ast::*;
use names::{c_string, cpp_type, func_name, var_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Run,
    Build,
}

/// プログラムの C++ を作る（ランタイムは含まない）。`checked` はエラーのない型検査の結果。
pub fn generate(module: &Module, checked: &Checked, src: &SourceFile, mode: Mode) -> String {
    Gen::new(module, checked, src, mode).program()
}

pub(super) struct Gen<'a> {
    module: &'a Module,
    checked: &'a Checked,
    src: &'a SourceFile,
    mode: Mode,
    /// def 文の id → その def。
    defs: HashMap<NodeId, &'a FuncDef>,
    globals: HashMap<VarId, &'a Type>,
    /// 値として読まれる変数。
    read: HashSet<VarId>,
    /// 今生成しているコード（モジュール直下か、インスタンスの本体）の型と ops。
    body: &'a Body,
    /// 今生成している関数の本体。
    out: String,
    /// 今のインデントの深さ。
    depth: usize,
    /// 今の関数で作った一時変数の数。
    temps: usize,
}

impl<'a> Gen<'a> {
    fn new(module: &'a Module, checked: &'a Checked, src: &'a SourceFile, mode: Mode) -> Gen<'a> {
        let mut defs = HashMap::new();
        for s in &module.body {
            if let StmtKind::Def(f) = &s.kind {
                defs.insert(s.id, f);
            }
        }
        let mut read = HashSet::new();
        reads_in(&module.body, &checked.res.refs, &mut read);
        Gen {
            module,
            checked,
            src,
            mode,
            defs,
            globals: checked.globals.iter().map(|(v, t)| (*v, t)).collect(),
            read,
            body: &checked.main,
            out: String::new(),
            depth: 1,
            temps: 0,
        }
    }

    fn program(mut self) -> String {
        let (checked, module) = (self.checked, self.module);
        let mut out = String::new();
        if self.mode == Mode::Run {
            out.push_str("#include \"potto.hpp\"\n\n");
        }
        for (v, t) in &checked.globals {
            let info = &checked.res.vars[v.0 as usize];
            out.push_str(&format!("static {} {}{{}};\n", cpp_type(t), var_name(info)));
        }
        for (i, inst) in checked.instances.iter().enumerate() {
            out.push_str(&format!("{};\n", self.signature(i, inst, false)));
        }
        out.push('\n');
        for (i, inst) in checked.instances.iter().enumerate() {
            let body = self.instance_body(inst);
            out.push_str(&format!(
                "{} {{\n{body}}}\n\n",
                self.signature(i, inst, true)
            ));
        }
        self.begin(&checked.main);
        self.stmts(&module.body);
        self.line("return 0;");
        out.push_str(&format!("static int potto_main() {{\n{}}}\n\n", self.out));
        out.push_str(&format!(
            "int main() {{\n  pt::file_name = {};\n  return pt::run_main(potto_main);\n}}\n",
            c_string(self.src.name.as_bytes())
        ));
        out
    }

    /// インスタンスの関数の宣言（`names` が false）か、定義の頭（true）。
    fn signature(&self, index: usize, inst: &Instance, names: bool) -> String {
        let f = self.defs[&inst.def];
        let params: Vec<String> = f
            .params
            .iter()
            .zip(&inst.params)
            .map(|(p, t)| {
                if !names {
                    return cpp_type(t);
                }
                let v = self.var_of(p.name.id);
                format!(
                    "{}{} {}",
                    self.unused_attr(v),
                    cpp_type(t),
                    self.var_code(v)
                )
            })
            .collect();
        format!(
            "{} {}({})",
            cpp_type(&inst.ret),
            func_name(&f.name.name, index),
            params.join(", ")
        )
    }

    fn instance_body(&mut self, inst: &'a Instance) -> String {
        let f = self.defs[&inst.def];
        self.begin(&inst.body);
        if self.mode == Mode::Run {
            self.line("pt::LineGuard t_line;");
        }
        self.stmts(&f.body.stmts);
        if inst.ret == Type::None {
            self.line("return pt::None{};");
        }
        std::mem::take(&mut self.out)
    }

    /// 関数の本体を書き始める。
    fn begin(&mut self, body: &'a Body) {
        self.body = body;
        self.out.clear();
        self.depth = 1;
        self.temps = 0;
    }

    // ---- 書き出し ----

    pub(super) fn line(&mut self, text: &str) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// 新しい一時変数の名前。
    pub(super) fn temp(&mut self) -> String {
        self.temps += 1;
        format!("t_{}", self.temps)
    }

    pub(super) fn line_of(&self, span: Span) -> usize {
        self.src.line_col(span.start as usize).0
    }

    // ---- 型と変数 ----

    pub(super) fn ty(&self, e: &Expr) -> &'a Type {
        match self.body.expr_types.get(&e.id) {
            Some(t) => t,
            None => panic!("式の型がない: {}", dump_expr(e)),
        }
    }

    pub(super) fn var_of(&self, id: NodeId) -> VarId {
        match self.checked.res.refs.get(&id) {
            Some(Ref::Var(v)) => *v,
            other => panic!("変数の参照がない: {other:?}"),
        }
    }

    pub(super) fn is_global(&self, v: VarId) -> bool {
        self.checked.res.vars[v.0 as usize].kind == VarKind::Global
    }

    pub(super) fn var_code(&self, v: VarId) -> String {
        var_name(&self.checked.res.vars[v.0 as usize])
    }

    pub(super) fn var_type(&self, v: VarId) -> &'a Type {
        match self.globals.get(&v) {
            Some(t) => t,
            None => &self.body.var_types[&v],
        }
    }

    /// 値として読まれない変数の宣言に付ける属性。
    pub(super) fn unused_attr(&self, v: VarId) -> &'static str {
        if self.read.contains(&v) {
            ""
        } else {
            "[[maybe_unused]] "
        }
    }

    /// e の中に、def した関数の呼び出しがあるか（モジュールの変数を書き換えうる）。
    pub(super) fn calls_user(&self, e: &Expr) -> bool {
        let mut found = false;
        walk(e, &mut |x| {
            if let ExprKind::Call { func, .. } = &x.kind
                && matches!(self.checked.res.refs.get(&func.id), Some(Ref::Func(_)))
            {
                found = true;
            }
        });
        found
    }
}

/// e とその中のすべての式を訪れる。
pub(super) fn walk(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    match &e.kind {
        ExprKind::Unary(_, x) | ExprKind::Starred(x) | ExprKind::Attribute(x, _) => walk(x, f),
        ExprKind::Binary(_, a, b)
        | ExprKind::And(a, b)
        | ExprKind::Or(a, b)
        | ExprKind::Subscript(a, b) => {
            walk(a, f);
            walk(b, f);
        }
        ExprKind::Compare(a, rest) => {
            walk(a, f);
            for (_, x) in rest {
                walk(x, f);
            }
        }
        ExprKind::IfExpr { branches, orelse } => {
            for (c, v) in branches {
                walk(c, f);
                walk(v, f);
            }
            walk(orelse, f);
        }
        ExprKind::Call { func, args } => {
            walk(func, f);
            for a in args {
                match a {
                    Arg::Positional(x) | Arg::Keyword(_, x) | Arg::Star(x) | Arg::Inclusive(x) => {
                        walk(x, f)
                    }
                }
            }
        }
        ExprKind::Tuple(xs) | ExprKind::List(xs) | ExprKind::Set(xs) => {
            for x in xs {
                walk(x, f);
            }
        }
        // ほかの式（リスト・内包表記など）は型検査を通らないので、ここには来ない。
        _ => {}
    }
}

/// 値として読まれる変数を集める。代入先（`x += v` の x を含む）は読んだことにしない。
fn reads_in(ss: &[Stmt], refs: &HashMap<NodeId, Ref>, out: &mut HashSet<VarId>) {
    let mut blocks: Vec<&[Stmt]> = Vec::new();
    for s in ss {
        let mut value = |e: &Expr| {
            walk(e, &mut |x| {
                if let ExprKind::Name(_) = x.kind
                    && let Some(Ref::Var(v)) = refs.get(&x.id)
                {
                    out.insert(*v);
                }
            })
        };
        match &s.kind {
            StmtKind::Expr(e) | StmtKind::Return(Some(e)) => value(e),
            StmtKind::Assign { value: v, .. } | StmtKind::AugAssign { value: v, .. } => value(v),
            StmtKind::AnnAssign { value: Some(v), .. } => value(v),
            StmtKind::If { branches, orelse } => {
                for (c, b) in branches {
                    value(c);
                    blocks.push(&b.stmts);
                }
                if let Some(b) = orelse {
                    blocks.push(&b.stmts);
                }
            }
            StmtKind::While { cond, body } => {
                value(cond);
                blocks.push(&body.stmts);
            }
            StmtKind::For { iter, body, .. } => {
                value(iter);
                blocks.push(&body.stmts);
            }
            StmtKind::Assert { test, msg } => {
                value(test);
                if let Some(m) = msg {
                    value(m);
                }
            }
            StmtKind::Def(f) => blocks.push(&f.body.stmts),
            _ => {}
        }
    }
    for b in blocks {
        reads_in(b, refs, out);
    }
}
