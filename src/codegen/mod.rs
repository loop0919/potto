//! C++ の生成。構文木と型検査の結果（`Checked`）から、1つの C++ のプログラムを作る。
//! 名前・型・リテラルは names.rs、式は expr.rs、文は stmt.rs、コンテナのリテラル・添字・
//! 演算・メソッドは container.rs、繰り返し（`each`）と `print(*x)`、繰り返しを作る・受け取る組み込み
//! 関数、内包表記とジェネレータ式は iter.rs、無名関数と関数の値は value.rs。
//!
//! 生成する C++ の並び：`#include "potto.hpp"`（Run のときだけ）、モジュールの変数
//! （`static 型 g_x{};`。関数の値の変数は `pt::unset_func` で始める）、使う def の関数の宣言、その定義、
//! `static int potto_main()`（モジュール直下のコード）、`int main()`。ランタイムは含まない。
//!
//! - 式は Python と同じく左から右に評価する。副作用か失敗のありうる値が2つ以上並ぶときは、
//!   GNU の文の式 `({ ... })` の中で、最後のもの以外を一時変数に入れてから使う（expr.rs の `seq`）。
//! - Run のときだけ、各文の前と while の条件の前に `POTTO_LINE(行)` を出し、関数の本体の先頭に
//!   `pt::LineGuard` を置く（呼び出しから戻ったら呼び出し元の行に戻す）。`for` は要素を代入する
//!   前にも `for` の行にする（本体が行を変えるので、取り出しと代入の誤りが `for` の行を示すように）。
//! - コンテナの要素を読むとき（`a.get(i)`、`d.get(k)`）は参照を返すので、要素をコピーしない。
//!   参照は、その場で使い終えるか、後の値を評価する間も有効なとき（container.rs の
//!   `can_hold_element_ref`）だけ `const T&` で持つ。ほかは一時変数にコピーする。
//! - 利用者の変数と引数の宣言には、いつも `[[maybe_unused]]` を付ける（Python では使わない変数を
//!   書いてよい。`-Wall -Wextra -Werror` で、値として読まない変数を警告にしないため）。
//! - 入れ子の def は、def 文の位置で、参照で取り込むラムダの変数
//!   `auto n_<名前>_<id> = [&](this auto&& self, 引数...) -> 戻り値 { ... };` にする（stmt.rs の
//!   `nested_def`）。本体の中の自分の呼び出しは `self(...)`。その中の入れ子の def から呼べるように、本体の
//!   先頭で `auto& n_<名前>_<id> = self;` とも書く。外側の関数の変数は呼んだときの値を読み書きする。
//!   入れ子の def が使う外側の関数の変数のうち、def 文より後で作るものは、名前解決が決めた場所
//!   （`Resolution::predeclared`）で先に宣言する。

mod class;
mod container;
mod expr;
mod iter;
mod names;
mod stmt;
#[cfg(test)]
mod tests;
mod value;

use std::cell::RefCell;
use std::collections::HashMap;

use crate::sema::builtins::Builtin;
use crate::sema::checked::OpImpl;
use crate::sema::resolve::{Ref, VarId, VarKind};
use crate::sema::types::Type;
use crate::sema::{Body, Checked, Function};
use crate::source::{SourceFile, Span};
use crate::syntax::ast::*;
use names::{UNUSED, c_string, class_type, cpp_type, func_name, method_name, param_type, var_name};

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
    /// def 文の id → その def（モジュール直下と入れ子）。
    defs: HashMap<NodeId, &'a FuncDef>,
    /// 今本体を書いている入れ子の def（外から内へ）。
    nested_stack: Vec<NodeId>,
    globals: HashMap<VarId, &'a Type>,
    /// 今生成しているコード（モジュール直下か、関数の本体）の型と ops。
    body: &'a Body,
    /// 今生成している関数の本体。
    out: String,
    /// 今のインデントの深さ。
    depth: usize,
    /// 今の関数で作った一時変数の数。
    temps: usize,
    /// 式の id → その式の中に、def した関数の呼び出しか、コンテナを変えるメソッドの呼び出しが
    /// あるか（`calls_user` が覚える）。メソッドの解決はコードごとなので、`begin` で消す。
    user_calls: RefCell<HashMap<NodeId, bool>>,
    /// 最後に `POTTO_LINE` で記録した行（Run のときだけ使う）。`each` が要素を取り出す前に戻す。
    cur_line: usize,
    /// クラスの番号ごとの C++ の型の綴り（`pt::Obj<c_P>` か、値の構造体なら `c_P`）。
    classes: Vec<String>,
}

impl<'a> Gen<'a> {
    fn new(module: &'a Module, checked: &'a Checked, src: &'a SourceFile, mode: Mode) -> Gen<'a> {
        let mut defs = HashMap::new();
        each_def_in(&module.body, &mut |s, f| {
            defs.insert(s.id, f);
        });
        Gen {
            module,
            checked,
            src,
            mode,
            defs,
            nested_stack: Vec::new(),
            globals: checked.globals.iter().map(|(v, t)| (*v, t)).collect(),
            body: &checked.main,
            out: String::new(),
            depth: 1,
            temps: 0,
            user_calls: RefCell::new(HashMap::new()),
            cur_line: 0,
            classes: checked
                .classes
                .iter()
                .map(|c| class_type(&c.name, c.value))
                .collect(),
        }
    }

    fn program(mut self) -> String {
        let (checked, module) = (self.checked, self.module);
        let mut out = String::new();
        if self.mode == Mode::Run {
            out.push_str("#include \"potto.hpp\"\n\n");
        }
        out.push_str(&self.class_structs());
        out.push_str(&self.hook_decls());
        for (v, t) in &checked.globals {
            let info = &checked.res.vars[v.0 as usize];
            let ty = self.cpp(t);
            // 関数の値の変数は、代入より前に呼ぶと止まる関数で始める（runtime/core.hpp）。
            let init = match t {
                Type::Func(..) => format!(" = pt::unset_func<{ty}>()"),
                _ => "{}".to_string(),
            };
            out.push_str(&format!("{UNUSED}static {ty} {}{init};\n", var_name(info)));
        }
        for (i, func) in checked.functions.iter().enumerate() {
            out.push_str(&format!("{};\n", self.signature(i, func, false)));
        }
        out.push_str(&self.ctor_decls());
        out.push('\n');
        out.push_str(&self.hook_defs());
        out.push_str(&self.ctor_defs());
        for (i, func) in checked.functions.iter().enumerate() {
            let body = self.function_body(func);
            out.push_str(&format!(
                "{} {{\n{body}}}\n\n",
                self.signature(i, func, true)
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

    /// 関数の宣言（`names` が false）か、定義の頭（true）。
    fn signature(&self, index: usize, func: &Function, names: bool) -> String {
        let f = self.defs[&func.def];
        let params: Vec<String> = f
            .params
            .iter()
            .zip(&func.params)
            .enumerate()
            .map(|(k, (p, t))| {
                let ty = self.param_of(index, k, t);
                if !names {
                    return ty;
                }
                let v = self.var_of(p.name.id);
                format!("{UNUSED}{ty} {}", self.var_code(v))
            })
            .collect();
        format!(
            "{} {}({})",
            self.cpp(&func.ret),
            self.function_name(index),
            params.join(", ")
        )
    }

    /// `Checked::functions` の index 番目の関数の C++ の名前（メソッドは `f_P_m_番号`）。
    pub(super) fn function_name(&self, index: usize) -> String {
        let func = &self.checked.functions[index];
        let name = &self.defs[&func.def].name.name;
        match func.class {
            Some(c) => method_name(&self.checked.classes[c].name, name, index),
            None => func_name(name, index),
        }
    }

    fn function_body(&mut self, func: &'a Function) -> String {
        let f = self.defs[&func.def];
        self.begin(&func.body);
        if self.mode == Mode::Run {
            self.line("pt::LineGuard t_line;");
        }
        self.stmts(&f.body.stmts);
        if func.ret == Type::None {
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
        self.cur_line = 0;
        self.user_calls.borrow_mut().clear();
    }

    // ---- 書き出し ----

    pub(super) fn line(&mut self, text: &str) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    /// `f` が `line` で書く文を、書き出す代わりに1行の文字列に集めて返す（`({ ... })` の中身を
    /// 作るため）。
    pub(super) fn capture(&mut self, f: impl FnOnce(&mut Self)) -> String {
        let saved = (std::mem::take(&mut self.out), self.depth);
        self.depth = 0;
        f(self);
        let text = std::mem::replace(&mut self.out, saved.0);
        self.depth = saved.1;
        text.lines().map(str::trim).collect::<Vec<_>>().join(" ")
    }

    /// span の行を今の行にする `POTTO_LINE(行)`（Run のときだけ使う）。
    pub(super) fn mark_line(&mut self, span: Span) -> String {
        self.cur_line = self.line_of(span);
        format!("POTTO_LINE({})", self.cur_line)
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

    /// t の C++ の型。
    pub(super) fn cpp(&self, t: &Type) -> String {
        cpp_type(t, &self.classes)
    }

    /// 引数の型 t の C++ の型（names.rs の `param_type`）。
    pub(super) fn param(&self, t: &Type) -> String {
        param_type(t, &self.classes)
    }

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

    /// 関数の呼び出しで書き換えられうる変数か。モジュールの変数と、入れ子の def が値を入れる外側の
    /// 関数の変数（`Resolution::outer_writes`）。
    pub(super) fn shared(&self, v: VarId) -> bool {
        self.is_global(v) || self.checked.res.outer_writes.contains(&v)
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

    /// e の中に、def した関数の呼び出し（モジュールの変数とリストと、入れ子の def が値を入れる外側の
    /// 関数の変数を書き換えうる。入れ子の def の呼び出しも）か、コンテナを
    /// 変えるメソッドの呼び出し（`a.pop()` など。container.rs の `changes_container`）があるか。
    /// 関数の値の呼び出し（`f(x)`）と、関数の値を渡す呼び出し（`map(f, a)`・`min(a, key=f)` など。
    /// 渡した関数を呼ぶ）も、def した関数の呼び出しと同じに数える。
    /// 中身を変えないメソッド（`a.count(x)`）は数えないが、その受け手と引数の中は見る。
    /// 利用者の特殊メソッド（`__init__` 以外）を持つクラスを含む型の値を受け取る比べ・演算・組み込み関数・
    /// メソッド・辞書の添字・辞書と集合を作る式も、その特殊メソッドを呼びうるので数える（`a.count(x)` も、
    /// x がそのクラスなら数える）。
    /// 中の式は `ast::children` でたどる（無名関数の本体の中の呼び出しも数える。数えすぎるのは
    /// 安全な側の誤り）。式ごとに結果を覚える。seq は入れ子の式の段ごとに呼ぶので、覚えないと、長い式
    /// （`1+1+…+1`）で式の大きさの2乗の時間がかかる。
    pub(super) fn calls_user(&self, e: &Expr) -> bool {
        if let Some(&found) = self.user_calls.borrow().get(&e.id) {
            return found;
        }
        let mut found = self.user_call_here(e, true);
        children(e, &mut |x| found |= self.calls_user(x));
        self.user_calls.borrow_mut().insert(e.id, found);
        found
    }

    /// 式 e そのもの（中の式は見ない）が、利用者のコードを呼びうるか（`calls_user` の1段分）。
    /// `func_values` が false なら、組み込み関数の名前と無名関数を引数に渡すことだけでは数えない（無名関数は、
    /// 呼ぶ側が中の式として本体を見る。組み込み関数が特殊メソッドに届くかは、その型で `passes_specials` が見る）。
    fn user_call_here(&self, e: &Expr, func_values: bool) -> bool {
        match &e.kind {
            ExprKind::Call { func, args } => {
                let user = matches!(self.checked.res.refs.get(&func.id), Some(Ref::Func(_)));
                let changes = match self.body.ops.get(&e.id) {
                    Some(OpImpl::Method(m)) => container::changes_container(*m),
                    // メソッドと `__init__` は def した関数。
                    Some(
                        OpImpl::CallValue | OpImpl::MethodCall { .. } | OpImpl::Construct { .. },
                    ) => true,
                    _ => false,
                };
                let passes_func = args.iter().any(|a| {
                    let x = expr::arg_expr(a);
                    let plain = matches!(x.kind, ExprKind::Lambda { .. })
                        || matches!(self.body.ops.get(&x.id), Some(OpImpl::BuiltinRef(_)));
                    matches!(self.body.expr_types.get(&x.id), Some(Type::Func(..)))
                        && (func_values || !plain)
                });
                user || changes || passes_func || self.passes_specials(e)
            }
            // 左がクラスの `+`・`-`・`*` は、そのメソッドの呼び出し。
            ExprKind::Binary(..) => {
                matches!(self.body.ops.get(&e.id), Some(OpImpl::ClassBinary { .. }))
                    || self.passes_specials(e)
            }
            ExprKind::Compare(..) | ExprKind::FString(_) => self.passes_specials(e),
            ExprKind::Subscript(_, index) => {
                matches!(self.body.ops.get(&e.id), Some(OpImpl::DictIndex))
                    && self.typed_specials(index)
            }
            ExprKind::Dict(_)
            | ExprKind::Set(_)
            | ExprKind::SetComp { .. }
            | ExprKind::DictComp { .. } => self.typed_specials(e),
            _ => false,
        }
    }

    /// print の `*e`（繰り返しの値）を作って回すと、利用者のコード（def した関数・メソッド・特殊メソッド・関数の値の
    /// 変数の呼び出し、コンテナを変えるメソッド）か、print・exit が動きうるか。`calls_user` と違い、組み込み関数の
    /// 名前と無名関数を渡すことだけでは数えない（無名関数は本体を見る。`map(int, a)`・`map(x => x + 1, a)` は
    /// 数えない）。
    pub(super) fn iter_runs_user(&self, e: &Expr) -> bool {
        let outputs = matches!(&e.kind, ExprKind::Call { func, .. }
        if matches!(
            self.checked.res.refs.get(&func.id),
            Some(Ref::Builtin(Builtin::Print | Builtin::Exit))
        ));
        if outputs || self.user_call_here(e, false) {
            return true;
        }
        let mut found = false;
        children(e, &mut |x| found |= self.iter_runs_user(x));
        found
    }

    /// e の直下の式（メソッドの呼び出しの受け手も）の型に、利用者の特殊メソッドを持つクラスがあるか。
    fn passes_specials(&self, e: &Expr) -> bool {
        let mut found = false;
        children(e, &mut |x| {
            let x = match &x.kind {
                // メソッドの呼び出しの関数の位置（`a.count`）には型がない。受け手を見る。
                ExprKind::Attribute(base, _) if !self.body.expr_types.contains_key(&x.id) => base,
                _ => x,
            };
            found |= self.typed_specials(x);
        });
        found
    }

    /// 式 x の型に、利用者の特殊メソッドを持つクラスがあるか（class.rs の `has_specials`）。
    pub(super) fn typed_specials(&self, x: &Expr) -> bool {
        self.body
            .expr_types
            .get(&x.id)
            .is_some_and(|t| self.has_specials(t))
    }
}
