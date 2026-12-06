//! None を変数・引数・フィールドに入れない（計画3の判断1）。値を返さない関数の戻り値（`print(f())`、
//! 文としての呼び出し、関数の値の型の戻り値の位置）だけが None を持てる。
//!
//! 解き終わった後に、変数とフィールドの型を調べる。型が None を含めば、変数は最初に値を入れた位置
//! （引数は名前）、フィールドは作った位置に `none_value` を出す。None と別の型を同じ変数やフィールドに
//! 入れた誤り（`x = None` の後の `x = 1`）は、型の不一致を出さずに `none_taint` に覚え、型に None が
//! 残らなかった分（`x = 1` の後の `x = None`）だけ、その入れた位置に出す。

use std::collections::HashSet;

use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::resolve::VarId;
use crate::sema::types::{Type, UnifyError};
use crate::source::Span;

use super::Infer;

/// None と別の型を入れた誤り。
pub(super) enum NoneTaint {
    /// 変数と、入れた位置。
    Var(VarId, Span),
    /// クラスの番号とフィールドの名前。位置はフィールドを作った位置。
    Field(usize, String),
}

/// 型が None を含むか。関数の値の型の戻り値が None なのは、値を返さない関数なので含めない。
fn contains_none(t: &Type) -> bool {
    match t {
        Type::None => true,
        Type::Tuple(items) => items.iter().any(contains_none),
        Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => contains_none(t),
        Type::Dict(k, v) => contains_none(k) || contains_none(v),
        Type::Func(ps, r) => {
            ps.iter().any(contains_none) || (**r != Type::None && contains_none(r))
        }
        Type::Var(_) | Type::Int | Type::Float | Type::Bool | Type::Str | Type::Class(_) => false,
    }
}

impl Infer<'_> {
    /// 単一化の誤り err が None に関わるか。関わるなら taint を覚え、true（診断は `check_none` が出す）。
    pub(super) fn note_none_clash(&mut self, err: &UnifyError, taint: NoneTaint) -> bool {
        if err.left != Type::None && err.right != Type::None {
            return false;
        }
        self.none_taints.push(taint);
        true
    }

    /// 変数とフィールドの型に None が入っていないかを確かめる。
    pub(super) fn check_none(&mut self) {
        let mut found: Vec<Span> = Vec::new();
        let mut vars: Vec<(VarId, Type)> =
            self.globals.iter().map(|(v, t)| (*v, t.clone())).collect();
        for s in &self.slots {
            vars.extend(s.body.var_types.iter().map(|(v, t)| (*v, t.clone())));
        }
        vars.sort_by_key(|(v, _)| *v);
        vars.dedup_by_key(|(v, _)| *v);
        let mut done_vars: HashSet<VarId> = HashSet::new();
        for (v, t) in vars {
            if self.has_none(&t) {
                done_vars.insert(v);
                found.push(self.res.vars[v.0 as usize].decl);
            }
        }
        let mut done_fields: HashSet<(usize, String)> = HashSet::new();
        for (c, table) in self.classes.iter().enumerate() {
            for (name, t, at) in table.iter().flat_map(|t| t.fields.iter()) {
                if self.has_none(t) {
                    done_fields.insert((c, name.clone()));
                    found.push(*at);
                }
            }
        }
        for taint in std::mem::take(&mut self.none_taints) {
            match taint {
                NoneTaint::Var(v, at) if done_vars.insert(v) => found.push(at),
                NoneTaint::Field(c, name) if done_fields.insert((c, name.clone())) => {
                    let at = self.classes[c]
                        .as_ref()
                        .and_then(|t| t.fields.iter().find(|(n, _, _)| *n == name))
                        .map(|(_, _, at)| *at);
                    found.extend(at);
                }
                _ => {}
            }
        }
        for span in found {
            let d = Diagnostic::error(msg::none_value(), span).help(msg::none_value_help());
            self.diags.push(d);
        }
    }

    /// 型 t が（決まった部分に）None を含み、毒の型でないか。
    fn has_none(&self, t: &Type) -> bool {
        let z = self.store.zonk(t);
        contains_none(&z) && !self.is_poisoned(&z)
    }
}
