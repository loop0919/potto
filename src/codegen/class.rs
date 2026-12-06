//! クラスの生成。使うクラス（`ClassInfo::used`）ごとに、フィールドを持つ構造体 `struct c_P { 型 a_x{}; ... };`
//! と、オブジェクトを作る関数 `k_P(引数...)`、`==` と repr のつなぎ `pt_eq`・`pt_repr` を書く。オブジェクトは
//! `pt::Obj<c_P>`（参照カウントで共有するハンドル）で、代入と引数はハンドルのコピー（同じオブジェクトを指す）。
//!
//! - 作る関数は `auto self = pt::Obj<c_P>::make();` の後、`__init__` があればそれを呼び、`self` を返す。
//!   呼び出しの位置の引数は、def の呼び出しと同じく、書いた順に評価してから並べ替え、既定値で埋める。
//! - メソッドは関数 `f_P_m_番号(受け手, 引数...)`。受け手を先に、引数を左から評価する。
//! - フィールドの読み出しは `(受け手)->a_x`。代入は Python と同じく値、受け手の順に評価する。
//!   `x.f op= v` は受け手を1回だけ評価し、読み出し、v、書き込みの順（添字の `a[i] op= v` と同じ）。
//! - つなぎ（runtime/object.hpp が ADL で呼ぶ）：`pt_eq` は `__eq__`、なければ同じオブジェクトかどうか。
//!   `pt_hash` は辞書のキーや集合の要素にできるクラスだけで、`__hash__`、なければオブジェクトの id。`pt_lt` は
//!   `__lt__` を書いたクラスだけ。`pt_repr` は Python の object.__repr__ と同じ形（`<__main__.P object at 0x…>`。
//!   実行時エラーの文言にだけ出る）。
//! - 左がクラスの `+`・`-`・`*` は、そのメソッドの呼び出し `f_P___add___番号(左, 右)`。

use super::Gen;
use super::expr::Use;
use super::names::{class_struct, ctor_name, field_name, str_lit};
use crate::sema::checked::{ClassInfo, OpImpl};
use crate::sema::types::Type;
use crate::syntax::ast::*;

impl<'a> Gen<'a> {
    /// 使うクラス。
    fn used_classes(&self) -> impl Iterator<Item = &'a ClassInfo> + use<'a> {
        self.checked.classes.iter().filter(|c| c.used)
    }

    /// 構造体の前方宣言と定義（フィールドの型がほかのクラスのハンドルでもよいように、先にすべて宣言する）。
    pub(super) fn class_structs(&self) -> String {
        let mut out = String::new();
        for c in self.used_classes() {
            out.push_str(&format!("struct {};\n", class_struct(&c.name)));
        }
        for c in self.used_classes() {
            out.push_str(&format!("struct {} {{\n", class_struct(&c.name)));
            for (name, t) in &c.fields {
                out.push_str(&format!("  {} {}{{}};\n", self.cpp(t), field_name(name)));
            }
            out.push_str("};\n");
        }
        out
    }

    /// クラスのハンドルの型（`pt::Obj<c_P>`）。
    fn handle(&self, class: usize) -> &str {
        &self.classes[class]
    }

    /// 使うクラスのつなぎ（頭と本体）。ランタイムが ADL で呼ぶ（runtime/object.hpp）。
    /// - `pt_eq`：`__eq__` を呼ぶ。なければ同じオブジェクトかどうか。コンテナの `==`・`in`・`count` は、同じ
    ///   オブジェクトなら呼ばずに等しいとする（runtime/object.hpp）。
    /// - `pt_hash`：辞書のキーや集合の要素にできるクラス（`__hash__` を書いたか、`__eq__` を書いていない）だけ。
    ///   `__hash__` の値か、オブジェクトの id のハッシュ。
    /// - `pt_lt`：`__lt__` を書いたクラスだけ。
    /// - `pt_repr`：Python の object.__repr__ と同じ形（`repr_hook`）。表示はできないので、実行時エラーの文言
    ///   （`a.index(x)`・`a.remove(x)` の x）にだけ出る。
    ///
    /// 書いた特殊メソッドを生成しないのは、使うコードから届かず、生成するコードの型にだけ出てくるクラスである
    /// （そのオブジェクトは作られず、何も指さないハンドルだけが届く）。そのつなぎは、何も指さないハンドルを
    /// 使ったときと同じく止まる。
    fn hooks(&self) -> Vec<(String, String)> {
        let unset = |params: &str| format!("{params}pt::fail(pt::msg::unset_object);");
        let mut out = Vec::new();
        for (i, c) in self.checked.classes.iter().enumerate() {
            if !c.used {
                continue;
            }
            let h = self.handle(i);
            let wrote = |name: &str| {
                self.checked.res.classes[i]
                    .methods
                    .iter()
                    .any(|(n, _)| n == name)
            };
            let call = |name: &str| {
                c.specials
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, f)| self.function_name(*f))
            };
            let eq = match call("__eq__") {
                Some(f) => format!("return {f}(a, b);"),
                None if wrote("__eq__") => unset("(void)a; (void)b; "),
                None => "return a.same(b);".to_string(),
            };
            out.push((format!("bool pt_eq(const {h}& a, const {h}& b)"), eq));
            if wrote("__hash__") || !wrote("__eq__") {
                let hash = match call("__hash__") {
                    Some(f) => format!("return pt::hash(pt::i64{{{f}(x)}});"),
                    None if wrote("__hash__") => unset("(void)x; "),
                    None => "return pt::hash(static_cast<pt::i64>(x.id()));".to_string(),
                };
                out.push((format!("pt::u64 pt_hash(const {h}& x)"), hash));
            }
            if wrote("__lt__") {
                let lt = match call("__lt__") {
                    Some(f) => format!("return {f}(a, b);"),
                    None => unset("(void)a; (void)b; "),
                };
                out.push((format!("bool pt_lt(const {h}& a, const {h}& b)"), lt));
            }
            out.push((format!("pt::Str pt_repr(const {h}& x)"), self.repr_hook(i)));
        }
        out
    }

    /// クラスの `pt_repr` の本体（引数は x）。`__repr__` のないクラスの既定の形。
    fn repr_hook(&self, class: usize) -> String {
        let name = &self.checked.classes[class].name;
        format!("return pt::object_repr({}, x.id());", str_lit(name))
    }

    /// つなぎの宣言。
    pub(super) fn hook_decls(&self) -> String {
        self.hooks()
            .iter()
            .map(|(h, _)| format!("{h};\n"))
            .collect()
    }

    /// つなぎの定義。
    pub(super) fn hook_defs(&self) -> String {
        self.hooks()
            .iter()
            .map(|(h, body)| format!("{h} {{ {body} }}\n"))
            .collect()
    }

    /// 作る関数を書くクラス：使うクラスのうち、`__init__` を生成するか、`__init__` を書いていないもの
    /// （生成するコードの型にだけ出てくるクラスは、`__init__` を書いていれば作られない）。
    fn ctor_classes(&self) -> Vec<usize> {
        let res = &self.checked.res;
        self.checked
            .classes
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                c.used
                    && (c.init.is_some()
                        || !res.classes[*i].methods.iter().any(|(n, _)| n == "__init__"))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// 作る関数の頭。引数は `__init__` の self の後の引数。
    fn ctor_head(&self, class: usize) -> String {
        let c = &self.checked.classes[class];
        let params: Vec<String> = match c.init {
            Some(init) => self.checked.functions[init].params[1..]
                .iter()
                .enumerate()
                .map(|(k, t)| format!("{} p_{k}", self.param(t)))
                .collect(),
            None => Vec::new(),
        };
        format!(
            "{} {}({})",
            self.handle(class),
            ctor_name(&c.name),
            params.join(", ")
        )
    }

    /// 作る関数の宣言。
    pub(super) fn ctor_decls(&self) -> String {
        self.ctor_classes()
            .into_iter()
            .map(|c| format!("{};\n", self.ctor_head(c)))
            .collect()
    }

    /// 作る関数の定義。
    pub(super) fn ctor_defs(&self) -> String {
        let mut out = String::new();
        for class in self.ctor_classes() {
            let c = &self.checked.classes[class];
            out.push_str(&format!("{} {{\n", self.ctor_head(class)));
            out.push_str(&format!("  auto self = {}::make();\n", self.handle(class)));
            if let Some(init) = c.init {
                let n = self.checked.functions[init].params.len() - 1;
                let mut args = vec!["self".to_string()];
                args.extend((0..n).map(|k| format!("p_{k}")));
                out.push_str(&format!(
                    "  {}({});\n",
                    self.function_name(init),
                    args.join(", ")
                ));
            }
            out.push_str("  return self;\n}\n\n");
        }
        out
    }

    // ---- 式 ----

    /// クラスの名前の呼び出し `P(...)`。
    pub(super) fn construct(&mut self, class: usize, args: &[Arg]) -> String {
        let checked = self.checked;
        let c = &checked.classes[class];
        let name = ctor_name(&c.name);
        match c.init {
            Some(init) => {
                let func = &checked.functions[init];
                let f = self.defs[&func.def];
                self.call_def(name, None, &f.params[1..], &func.params[1..], args)
            }
            None => format!("{name}()"),
        }
    }

    /// メソッドの呼び出し `受け手.m(...)`（e）。受け手、引数の順に評価する。
    pub(super) fn user_method_call(&mut self, e: &Expr, func: usize, args: &[Arg]) -> String {
        let checked = self.checked;
        let function = &checked.functions[func];
        let f = self.defs[&function.def];
        let recv = super::expr::method_receiver(e);
        let name = self.function_name(func);
        self.call_def(
            name,
            Some(recv),
            &f.params[1..],
            &function.params[1..],
            args,
        )
    }

    /// フィールドの読み出し `base.name`。
    pub(super) fn field_read(&mut self, base: &Expr, name: &Ident) -> String {
        format!("({})->{}", self.expr(base), field_name(&name.name))
    }

    /// `base.name = value`（代入の文の左辺がフィールド1つ）。値、受け手の順に評価してから入れる。
    pub(super) fn store_field(&mut self, (base, name): (&Expr, &Ident), value: &Expr) {
        let (pre, c) = self.seq(&[(value, Use::Once), (base, Use::Once)]);
        self.line(&format!(
            "{pre}({})->{} = {};",
            c[1],
            field_name(&name.name),
            c[0]
        ));
    }

    /// 評価済みの値（一時変数か、それを読む式）を `base.name` に入れる（分解・for の代入先と、
    /// `x = p.a = v`）。
    pub(super) fn set_field(&mut self, (base, name): (&Expr, &Ident), value: &str) {
        let b = self.expr(base);
        self.line(&format!("({b})->{} = {value};", field_name(&name.name)));
    }

    /// 型注釈だけの `base.name: T`。Python は受け手を評価する（入れない）。
    pub(super) fn annotate_field(&mut self, base: &Expr) {
        if !self.is_simple(base, true) {
            let b = self.expr(base);
            self.line(&format!("(void)({b});"));
        }
    }

    /// `base.name op= value`。受け手、読み出し、値、書き込みの順に評価する（container.rs の `aug_item`
    /// と同じ）。`imp` は文の演算、`target` は代入先の式（フィールドの型を見る）。
    pub(super) fn aug_field(
        &mut self,
        target: &Expr,
        imp: &OpImpl,
        (base, name): (&Expr, &Ident),
        value: &Expr,
    ) {
        let has_call = self.calls_user(base)
            || self.calls_user(value)
            || matches!(imp, OpImpl::ClassBinary { .. });
        let obj = self.reusable(base, has_call);
        let field = format!("({obj})->{}", field_name(&name.name));
        let ty = self.ty(target);
        if super::container::is_in_place(imp) {
            // フィールドのリスト・集合のハンドルを読み、その場で変えてから書き戻す（Python と同じく書き戻す）。
            let cur = self.temp();
            self.line(&format!("{} {cur} = {field};", self.cpp(ty)));
            self.in_place(imp, &cur, value);
            self.line(&format!("{field} = {cur};"));
            return;
        }
        // 値が単純なら、読み出しをその場で使う。そうでなければ、読み出しを先にコピーしておく。
        let cur = if self.is_simple(value, !has_call) {
            field.clone()
        } else {
            let t = self.temp();
            self.line(&format!("{} {t} = {field};", self.cpp(ty)));
            t
        };
        let v = self.expr(value);
        let code = self.binary_op(imp, ty, self.ty(value), cur, v);
        self.line(&format!("{field} = {code};"));
    }

    /// 二項演算子の C++ の式（expr.rs の `binary_code`）。左がクラスの `+`・`-`・`*` は、そのメソッドの呼び出し。
    /// x と y は評価済みか単純な、値を読む式。
    pub(super) fn binary_op(
        &self,
        imp: &OpImpl,
        ta: &Type,
        tb: &Type,
        x: String,
        y: String,
    ) -> String {
        match imp {
            OpImpl::ClassBinary { func } => format!("{}({x}, {y})", self.function_name(*func)),
            _ => super::expr::binary_code(imp, ta, tb, x, y),
        }
    }

    /// 型 t に、利用者の特殊メソッド（`__init__` 以外）を持つクラスがあるか（`calls_user` が使う）。
    pub(super) fn has_specials(&self, t: &Type) -> bool {
        match t {
            Type::Class(c) => !self.checked.classes[*c].specials.is_empty(),
            Type::Tuple(items) => items.iter().any(|t| self.has_specials(t)),
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => {
                self.has_specials(t)
            }
            Type::Dict(k, v) => self.has_specials(k) || self.has_specials(v),
            Type::Func(ps, r) => ps.iter().any(|t| self.has_specials(t)) || self.has_specials(r),
            Type::Var(_) | Type::Int | Type::Float | Type::Bool | Type::Str | Type::None => false,
        }
    }
}
