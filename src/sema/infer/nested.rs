//! 入れ子の def（def の中の def）。
//!
//! - 型は def ごとに1つ。本体は def 文の位置で1回だけ、外側の関数の本体の途中で検査する
//!   （外側の関数の変数の型は、その関数のコードの型。mod.rs の `var_type`）。
//! - 使う入れ子の def（func.rs の `used_defs`）の本体は、外側の関数と同じコード（slot）で検査し、
//!   そのコードの `Body::nested` に引数と戻り値の型を入れる。使わない入れ子の def は、新しいコード
//!   （`report_unresolved` が false）で検査し、生成しない。
//! - 呼び出しと値として使う名前は、モジュール直下の def と同じ（func.rs の `infer_user_call`、value.rs
//!   の `def_value`）。def 文をまだ検査していない入れ子の def（入れ子の def の本体から、後で定義する
//!   入れ子の def を指す）は unsupported にする（設計判断10）。

use super::func::DefaultValue;
use super::{Infer, Slot};
use crate::sema::types::Type;
use crate::syntax::ast::*;

/// def 文の位置まで検査した入れ子の def。
pub(super) struct NestedInfo<'a> {
    pub(super) f: &'a FuncDef,
    /// 引数ごとの型（既定値で埋める引数も）。
    pub(super) params: Vec<Type>,
    /// 引数ごとの既定値。
    pub(super) defaults: Vec<Option<DefaultValue>>,
    pub(super) ret: Type,
    /// 生成する（使う def で、本体を外側の関数のコードで検査した）か。
    pub(super) used: bool,
}

impl<'a> Infer<'a> {
    /// 入れ子の def 文。引数と戻り値の型を作り、既定値の式の型を今のコードに記録して、本体を
    /// 検査する。
    pub(super) fn nested_def(&mut self, id: NodeId) {
        let f = self.nested_defs[&id];
        let (params, defaults, ret) = self.signature(f);
        if self.early_refs.contains(&id) {
            // 前で使ったところは unsupported にした。そこから決まるはずだった型を言わない。
            for t in params.iter().chain([&ret]) {
                self.mark_poison(t);
            }
        }
        self.default_exprs(f);
        // 使う入れ子の def は、使う関数の本体の中にしかない（名前は外側の関数の中でしか見えない）。
        let used = self.used_nested.contains(&id) && self.slots[self.cur].report_unresolved;
        let slot = if used {
            let entry = (id, params.clone(), ret.clone(), f.name.span);
            self.slots[self.cur].nested.push(entry);
            self.cur
        } else {
            self.slots.push(Slot::new(false));
            self.slots.len() - 1
        };
        self.owner_slot.insert(id, slot);
        let info = NestedInfo {
            f,
            params: params.clone(),
            defaults,
            ret: ret.clone(),
            used,
        };
        self.nested.insert(id, info);
        self.check_def_body(id, f, slot, &params, &ret);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{errs, run, show};
    use crate::sema::checked::{Checked, OpImpl};
    use crate::syntax::ast::*;

    fn checked(src: &str) -> (Module, Checked) {
        let (_, m, c, ds) = run(src);
        let msgs: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
        assert!(ds.is_empty(), "診断が出た: {msgs:?}");
        (m, c.expect("診断がないのに Checked がない"))
    }

    /// 関数の本体の入れ子の def を、名前の順に `名前(引数) -> 戻り値` で並べる。
    fn nested_sigs(src: &str) -> String {
        let (m, c) = checked(src);
        let mut names = std::collections::HashMap::new();
        each_def_in(&m.body, &mut |s, f| {
            names.insert(s.id, f.name.name.clone());
        });
        let mut out: Vec<String> = c
            .functions
            .iter()
            .flat_map(|f| &f.body.nested)
            .map(|(id, (ps, r))| {
                let ps: Vec<String> = ps.iter().map(show).collect();
                format!("{}({}) -> {}", names[id], ps.join(", "), show(r))
            })
            .collect();
        out.sort();
        out.join(" ")
    }

    #[test]
    fn used_nested_defs_are_in_the_outer_body() {
        assert_eq!(
            nested_sigs(
                "def f(n):\n    def g(a, k=2):\n        return a * k + n\n    def unused(s):\n        return s\n    return g(1) + g(2, k=3)\nprint(f(1))\n"
            ),
            "g(int, int) -> int"
        );
        // 入れ子の def の中の入れ子の def と、値として使う入れ子の def。
        let src = "def f():\n    def g(x):\n        def h():\n            return x + 1\n        return h()\n    return list(map(g, [1, 2]))\nprint(f())\n";
        assert_eq!(nested_sigs(src), "g(int) -> int h() -> int");
        let (_, c) = checked(src);
        let ops: Vec<&OpImpl> = c.functions[0].body.ops.values().collect();
        assert!(ops.iter().any(|op| matches!(op, OpImpl::NestedRef { .. })));
        assert!(ops.iter().any(|op| matches!(op, OpImpl::NestedCall { .. })));
    }

    #[test]
    fn unused_nested_defs_report_but_do_not_guess() {
        // 使わない入れ子の def も診断は出す。型が決まらないことは言わない。
        assert_eq!(
            errs("def f():\n    def g(a):\n        return 1 + \"a\"\n    return 1\nprint(f())\n"),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        assert_eq!(
            errs("def f():\n    def g(a):\n        return a\n    return 1\nprint(f())\n"),
            Vec::<String>::new()
        );
        // 使わない関数の中の入れ子の def も。
        assert_eq!(
            errs("def f():\n    def g(a):\n        return a\n    return g(1)\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn later_nested_defs_are_unsupported() {
        assert_eq!(
            errs(
                "def f():\n    def a():\n        return b()\n    def b():\n        return 1\n    return a()\nprint(f())\n"
            ),
            vec!["後で定義する入れ子の def の呼び出しにはまだ対応していません"]
        );
        assert_eq!(
            errs(
                "def f():\n    def a():\n        return sorted([2, 1], key=b)\n    def b(x):\n        return x\n    return a()\nprint(f())\n"
            ),
            vec!["後で定義する入れ子の def を値として使うことにはまだ対応していません"]
        );
        // 自分、前に定義した入れ子の def、外側の def は呼べる。
        assert_eq!(
            errs(
                "def f(n):\n    def a(k):\n        if k <= 0:\n            return 0\n        return a(k - 1) + g(k)\n    def b():\n        return a(n)\n    return b()\ndef g(k):\n    return k\nprint(f(3))\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn one_type_per_nested_def() {
        assert_eq!(
            errs("def f():\n    def g(a):\n        return a\n    g(1)\n    g(\"s\")\nf()\n"),
            vec!["型が合いません：int と str"]
        );
    }

    #[test]
    fn reference_before_outer_assignment() {
        assert_eq!(
            errs("def f():\n    def g():\n        return x\n    print(g())\n    x = 1\nf()\n"),
            vec!["x に値が入る前に g を使っています"]
        );
        assert_eq!(
            errs(
                "def f():\n    def dfs(v):\n        nonlocal cnt\n        cnt += 1\n    cnt = 0\n    dfs(0)\n    print(cnt)\nf()\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn nested_values_do_not_escape() {
        let escape = vec!["関数の値をここには入れられません"];
        assert_eq!(
            errs("def f():\n    def g():\n        return 1\n    return g\nf()\n"),
            escape
        );
        assert_eq!(
            errs(
                "def f():\n    def a():\n        return 1\n    h = a\n    def g():\n        nonlocal h\n        h = a\n    g()\n    return h()\nprint(f())\n"
            ),
            escape
        );
        assert_eq!(
            errs(
                "def f():\n    def g():\n        return 1\n    a = [g]\n    return len(a)\nprint(f())\n"
            ),
            escape
        );
        // 引数に渡すのと、外側の関数の変数に1回だけ入れるのはよい。
        assert_eq!(
            errs(
                "def f():\n    def k(x):\n        return -x\n    h = k\n    return sorted([1, 2], key=k)[0] + h(1)\nprint(f())\n"
            ),
            Vec::<String>::new()
        );
    }
}
