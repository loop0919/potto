//! クラスの生成。使うクラス（`ClassInfo::used`）ごとに、フィールドを持つ構造体 `struct c_P { 型 a_x{}; ... };`
//! と、オブジェクトを作る関数 `k_P(引数...)`、特殊メソッドへのつなぎ（`pt_eq`・`pt_str`・`pt_repr` など）を
//! 書く。オブジェクトは `pt::Obj<c_P>`（参照カウントで共有するハンドル）で、代入と引数はハンドルのコピー（同じ
//! オブジェクトを指す）。
//!
//! - 作る関数は `auto self = pt::Obj<c_P>::make();` の後、`__init__` があればそれを呼び、`self` を返す。
//!   呼び出しの位置の引数は、def の呼び出しと同じく、書いた順に評価してから並べ替え、既定値で埋める。
//! - メソッドは関数 `f_P_m_番号(受け手, 引数...)`。受け手を先に、引数を左から評価する。
//! - フィールドの読み出しは `(受け手)->a_x`。代入は Python と同じく値、受け手の順に評価する。
//!   `x.f op= v` は受け手を1回だけ評価し、読み出し、v、書き込みの順（添字の `a[i] op= v` と同じ）。
//! - `__init__` のない dataclass の作る関数は、フィールドを順に引数にし、そのままフィールドに入れる。呼び出しの
//!   位置の引数は def の呼び出しと同じく並べ、クラスの直下の既定値で埋める。
//! - つなぎ（runtime/object.hpp が ADL で呼ぶ）：`pt_eq` は `__eq__`、なければ dataclass はフィールドを順に比べ、
//!   ほかは同じオブジェクトかどうか。`pt_hash` は辞書のキーや集合の要素にできるクラスだけで、`__hash__`、なければ
//!   オブジェクトの id。`pt_lt` は `__lt__` を書いたクラスだけ。`pt_repr` は `__repr__`、なければ dataclass の
//!   `P(x=…, y=…)`、ほかは Python の object.__repr__ と同じ形（`<__main__.P object at 0x…>`。表示できないので、
//!   実行時エラーの文言にだけ出る）。`pt_str` は `__str__`、なければ `pt_repr`。
//! - 左がクラスの `+`・`-`・`*` は、そのメソッドの呼び出し `f_P___add___番号(左, 右)`。
//!
//! 値の構造体（`ClassInfo::value`。判断13、sema/value_class.rs）は、ハンドルを使わず構造体そのもの
//! `struct c_P : pt::ValueObj { … };` を値として持ち、代入と引数でコピーする。共有とコピーの違いが見えない
//! クラスだけなので、出力は変わらない。
//! - フィールドを `受け手->a_x` のまま読めるように、`operator->` で自分を返す（`__init__` の中の書き込みのために、
//!   const でないものも書く）。
//! - 作る関数は `c_P self{};` に値を入れて返す。`__init__` の self は参照 `c_P&` で受け取り、ほかのメソッドは
//!   値で受け取る。
//! - つなぎは同じ名前で、同じオブジェクトかどうか（`same`・`id`）を使わない。dataclass の `pt_eq` はフィールドの
//!   比べだけで、`pt_repr` は repr の途中のオブジェクトを覚えない（値の構造体の生成する repr は利用者のコードを
//!   呼ばないので、repr の途中に戻らない。sema/value_class.rs）。`__eq__` のない、dataclass でないクラスの
//!   `pt_eq` と、`__hash__` のないクラスの `pt_hash` は書かない（値の構造体は、同じオブジェクトかどうかの比べと
//!   ハッシュに使わないので、呼ばれない）。
//! - 値の構造体だけに `pt_same` を書く。フィールドを順に `pt::detail::same_item` で比べる（利用者のコードは
//!   呼ばない）。長さの決まったタプルの repr が、repr の途中のタプルを中身で見分けるのに使う（runtime/print.hpp の
//!   `TupleReprGuard`。値の構造体を要素に持つタプルの repr でだけ呼ばれる）。

use super::Gen;
use super::expr::{ParamSlot, Use, param_slots};
use super::names::{class_struct, ctor_name, field_name, str_lit};
use crate::sema::checked::{ClassInfo, OpImpl};
use crate::sema::types::Type;
use crate::sema::value_class::classes_in;
use crate::syntax::ast::*;

impl<'a> Gen<'a> {
    /// 使うクラス。
    fn used_classes(&self) -> impl Iterator<Item = &'a ClassInfo> + use<'a> {
        self.checked.classes.iter().filter(|c| c.used)
    }

    /// 構造体の前方宣言と定義（フィールドの型がほかのクラスのハンドルでもよいように、先にすべて宣言する）。
    /// 値の構造体は、フィールドの型にそれが出てくる構造体より先に定義する（フィールドの型に自分が出てくる
    /// クラスは値の構造体にしないので、順は必ず決まる）。
    pub(super) fn class_structs(&self) -> String {
        let mut out = String::new();
        for c in self.used_classes() {
            out.push_str(&format!("struct {};\n", class_struct(&c.name)));
        }
        let mut order = Vec::new();
        let mut placed = vec![false; self.checked.classes.len()];
        for (i, c) in self.checked.classes.iter().enumerate() {
            if c.used {
                self.place_struct(i, &mut placed, &mut order);
            }
        }
        for i in order {
            let c = &self.checked.classes[i];
            let name = class_struct(&c.name);
            if c.value {
                out.push_str(&format!("struct {name} : pt::ValueObj {{\n"));
            } else {
                out.push_str(&format!("struct {name} {{\n"));
            }
            for (field, t) in &c.fields {
                out.push_str(&format!("  {} {}{{}};\n", self.cpp(t), field_name(field)));
            }
            if c.value {
                out.push_str(&format!(
                    "  const {name}* operator->() const {{ return this; }}\n  {name}* operator->() {{ return this; }}\n"
                ));
            }
            out.push_str("};\n");
        }
        out
    }

    /// 構造体 class を定義する順に置く。先に、フィールドの型に出てくる値の構造体を置く。
    fn place_struct(&self, class: usize, placed: &mut [bool], order: &mut Vec<usize>) {
        if placed[class] {
            return;
        }
        placed[class] = true;
        for (_, t) in &self.checked.classes[class].fields {
            let mut inner = Vec::new();
            classes_in(t, &mut inner);
            for c in inner {
                if self.checked.classes[c].value {
                    self.place_struct(c, placed, order);
                }
            }
        }
        order.push(class);
    }

    /// クラスの C++ の型（`pt::Obj<c_P>` か、値の構造体なら `c_P`）。
    fn handle(&self, class: usize) -> &str {
        &self.classes[class]
    }

    /// `Checked::functions` の func 番目の関数の k 番目の引数の C++ の型（names.rs の `param_type`）。値の構造体の
    /// `__init__` の self は参照で受け取る（作る関数の `self` にフィールドを入れる）。
    pub(super) fn param_of(&self, func: usize, k: usize, t: &Type) -> String {
        let init_self = k == 0
            && self.checked.functions[func].class.is_some_and(|c| {
                let c = &self.checked.classes[c];
                c.value && c.init == Some(func)
            });
        if init_self {
            format!("{}&", self.param(t))
        } else {
            self.param(t)
        }
    }

    /// 使うクラスのつなぎ（頭と本体）。ランタイムが ADL で呼ぶ（runtime/object.hpp）。
    /// - `pt_eq`：`__eq__` を呼ぶ。なければ、dataclass は同じオブジェクトか、フィールドを順に比べる（判断17。
    ///   `dataclass_eq`）。ほかは同じオブジェクトかどうか。コンテナの `==`・`in`・`count` は、同じオブジェクトなら
    ///   呼ばずに等しいとする（runtime/object.hpp）。
    /// - `pt_hash`：辞書のキーや集合の要素にできるクラス（`ClassRes::hashable`）だけ。`__hash__` の値か、
    ///   オブジェクトの id のハッシュ。
    /// - `pt_lt`：`__lt__` を書いたクラスだけ。
    /// - `pt_str`：`__str__` を呼ぶ。なければ `pt_repr`（Python の object.__str__ と同じ）。
    /// - `pt_repr`：`__repr__` を呼ぶ。なければ dataclass の `P(x=…)`、ほかは Python の object.__repr__ と同じ形
    ///   （`repr_hook`）。表示できないクラスの repr は、実行時エラーの文言（`a.index(x)`・`a.remove(x)` の x）に
    ///   だけ出る。
    /// - `pt_same`：値の構造体だけ。フィールドの中身が同一か（`value_same`。モジュールの説明）。
    ///
    /// 書いた特殊メソッドを生成しないのは、使うコードから届かず、生成するコードの型にだけ出てくるクラスである
    /// （そのオブジェクトは作られず、何も指さないハンドルだけが届く）。そのつなぎは、何も指さないハンドルを
    /// 使ったときと同じく止まる（値の構造体でも同じ）。
    ///
    /// 値の構造体のつなぎは、同じオブジェクトかどうかを使わない（モジュールの説明）。
    fn hooks(&self) -> Vec<(String, String)> {
        let unset = |params: &str| format!("{params}pt::fail(pt::msg::unset_object);");
        let mut out = Vec::new();
        for (i, c) in self.checked.classes.iter().enumerate() {
            if !c.used {
                continue;
            }
            let h = self.handle(i);
            let res = &self.checked.res.classes[i];
            let wrote = |name: &str| res.wrote(name);
            let call = |name: &str| {
                c.specials
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, f)| self.function_name(*f))
            };
            // 値の構造体は、同じオブジェクトかどうかで比べたり、ハッシュを求めたりしない（判断13）。
            let eq = match call("__eq__") {
                Some(f) => Some(format!("return {f}(a, b);")),
                None if wrote("__eq__") => Some(unset("(void)a; (void)b; ")),
                None if c.dataclass => Some(dataclass_eq(c)),
                None if c.value => None,
                None => Some("return a.same(b);".to_string()),
            };
            if let Some(eq) = eq {
                out.push((format!("bool pt_eq(const {h}& a, const {h}& b)"), eq));
            }
            // 型検査と同じ決まり（`ClassRes::hashable`）。
            if res.hashable() {
                let hash = match call("__hash__") {
                    Some(f) => Some(format!("return pt::hash(pt::i64{{{f}(x)}});")),
                    None if wrote("__hash__") => Some(unset("(void)x; ")),
                    None if c.value => None,
                    None => Some("return pt::hash(static_cast<pt::i64>(x.id()));".to_string()),
                };
                if let Some(hash) = hash {
                    out.push((format!("pt::u64 pt_hash(const {h}& x)"), hash));
                }
            }
            if wrote("__lt__") {
                let lt = match call("__lt__") {
                    Some(f) => format!("return {f}(a, b);"),
                    None => unset("(void)a; (void)b; "),
                };
                out.push((format!("bool pt_lt(const {h}& a, const {h}& b)"), lt));
            }
            let str_body = match call("__str__") {
                Some(f) => format!("return {f}(x);"),
                None if wrote("__str__") => unset("(void)x; "),
                None => "return pt_repr(x);".to_string(),
            };
            out.push((format!("pt::Str pt_str(const {h}& x)"), str_body));
            let repr = match call("__repr__") {
                Some(f) => format!("return {f}(x);"),
                None if wrote("__repr__") => unset("(void)x; "),
                None => {
                    let runs_user = c.fields.iter().any(|(_, t)| self.has_specials(t));
                    repr_hook(c, h, runs_user)
                }
            };
            out.push((format!("pt::Str pt_repr(const {h}& x)"), repr));
            if c.value {
                out.push((
                    format!("bool pt_same(const {h}& a, const {h}& b)"),
                    value_same(c),
                ));
            }
        }
        out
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

    /// 作る関数の頭。引数は `__init__` の self の後の引数か、`__init__` のない dataclass のフィールド。
    fn ctor_head(&self, class: usize) -> String {
        let c = &self.checked.classes[class];
        let types: Vec<&Type> = match c.init {
            Some(init) => self.checked.functions[init].params[1..].iter().collect(),
            None if c.dataclass => c.fields.iter().map(|(_, t)| t).collect(),
            None => Vec::new(),
        };
        let params: Vec<String> = types
            .iter()
            .enumerate()
            .map(|(k, t)| format!("{} p_{k}", self.param(t)))
            .collect();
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
            if c.value {
                out.push_str(&format!("  {} self{{}};\n", self.handle(class)));
            } else {
                out.push_str(&format!("  auto self = {}::make();\n", self.handle(class)));
            }
            if let Some(init) = c.init {
                let n = self.checked.functions[init].params.len() - 1;
                let mut args = vec!["self".to_string()];
                args.extend((0..n).map(|k| format!("p_{k}")));
                out.push_str(&format!(
                    "  {}({});\n",
                    self.function_name(init),
                    args.join(", ")
                ));
            } else if c.dataclass {
                for (k, (name, _)) in c.fields.iter().enumerate() {
                    out.push_str(&format!(
                        "  self->{} = std::move(p_{k});\n",
                        field_name(name)
                    ));
                }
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
                let ps = param_slots(&f.params[1..]);
                self.call_def(name, None, &ps, &func.params[1..], args)
            }
            None if c.dataclass => {
                let ps = self.field_slots(class);
                let types: Vec<Type> = c.fields.iter().map(|(_, t)| t.clone()).collect();
                self.call_def(name, None, &ps, &types, args)
            }
            None => format!("{name}()"),
        }
    }

    /// `__init__` のない dataclass の、フィールドの名前と既定値（クラスの直下の、その名前の型注釈の最後の値。
    /// 型検査の `collect_class` と同じ）。
    fn field_slots(&self, class: usize) -> Vec<ParamSlot<'a>> {
        let res = &self.checked.res.classes[class];
        let body = self
            .module
            .body
            .iter()
            .find_map(|s| match &s.kind {
                StmtKind::Class(c) if s.id == res.stmt => Some(&c.body.stmts),
                _ => None,
            })
            .expect("使うクラスの class 文はモジュールの直下にある");
        res.fields
            .iter()
            .map(|f| {
                let default = body.iter().rev().find_map(|b| match &b.kind {
                    StmtKind::AnnAssign {
                        target,
                        value: Some(v),
                        ..
                    } if matches!(&target.kind, ExprKind::Name(n) if *n == f.name) => Some(v),
                    _ => None,
                });
                (f.name.as_str(), default)
            })
            .collect()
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
            &param_slots(&f.params[1..]),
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

    /// 型 t に、利用者の特殊メソッド（`__init__` 以外）を持つクラスがあるか（`calls_user` が使う）。dataclass の
    /// `==` と repr はフィールドの `==` と repr を呼ぶので、フィールドの型も見る。
    pub(super) fn has_specials(&self, t: &Type) -> bool {
        self.specials_in(t, &mut Vec::new())
    }

    /// `has_specials`。seen は、フィールドを見た dataclass（自分を含む dataclass で止まるように）。
    fn specials_in(&self, t: &Type, seen: &mut Vec<usize>) -> bool {
        match t {
            Type::Class(c) => {
                let info = &self.checked.classes[*c];
                if !info.specials.is_empty() {
                    return true;
                }
                if !info.dataclass || seen.contains(c) {
                    return false;
                }
                seen.push(*c);
                info.fields.iter().any(|(_, t)| self.specials_in(t, seen))
            }
            Type::Tuple(items) => items.iter().any(|t| self.specials_in(t, seen)),
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => {
                self.specials_in(t, seen)
            }
            Type::Dict(k, v) => self.specials_in(k, seen) || self.specials_in(v, seen),
            Type::Func(ps, r) => {
                ps.iter().any(|t| self.specials_in(t, seen)) || self.specials_in(r, seen)
            }
            Type::Var(_) | Type::Int | Type::Float | Type::Bool | Type::Str | Type::None => false,
        }
    }
}

/// `__eq__` のない dataclass の `pt_eq` の本体（引数は a と b）。Python 3.13 からの dataclass と同じく、同じ
/// オブジェクトなら等しく、そうでなければフィールドを順に、利用者のコードの `==` と同じく比べる（クラスは
/// `pt_eq`。同じオブジェクトの近道は、そのクラスの `pt_eq` が決める）。フィールドがなければ等しい。値の構造体は
/// フィールドを比べるだけ（同じオブジェクトがない）。
fn dataclass_eq(c: &ClassInfo) -> String {
    if c.fields.is_empty() {
        return "(void)a; (void)b; return true;".to_string();
    }
    let terms: Vec<String> = c
        .fields
        .iter()
        .map(|(name, t)| {
            let f = field_name(name);
            match t {
                Type::Class(_) => format!("pt_eq(a->{f}, b->{f})"),
                _ => format!("a->{f} == b->{f}"),
            }
        })
        .collect();
    if c.value {
        format!("return ({});", terms.join(" && "))
    } else {
        format!("return a.same(b) || ({});", terms.join(" && "))
    }
}

/// 値の構造体の `pt_same` の本体（引数は a と b）。フィールドを順に、中身が同一か（`pt::detail::same_item`）で
/// 比べる。フィールドがなければ同一。
fn value_same(c: &ClassInfo) -> String {
    if c.fields.is_empty() {
        return "(void)a; (void)b; return true;".to_string();
    }
    let terms: Vec<String> = c
        .fields
        .iter()
        .map(|(name, _)| {
            let f = field_name(name);
            format!("pt::detail::same_item(a.{f}, b.{f})")
        })
        .collect();
    format!("return {};", terms.join(" && "))
}

/// `__repr__` のないクラスの `pt_repr` の本体（引数は x）。dataclass は Python と同じく
/// `P(x=1, y='a')`（フィールドの値は repr）。自分を含む dataclass の repr の途中の同じオブジェクトは、Python の
/// reprlib.recursive_repr と同じく `...` にする（`pt::ReprGuard`）。ほかのクラスは Python の object.__repr__ と
/// 同じ形。値の構造体の生成する repr は、利用者の `__repr__` を呼ばず（sema/value_class.rs）、repr の途中に戻らない
/// ので、repr の途中かどうかを覚えない。値の構造体には id がないので、object.__repr__ の形からアドレスを除く
/// （`<__main__.P object>`。実行時エラーの文言にだけ出る）。
///
/// `h` はクラスの C++ の型。`runs_user` は、フィールドの repr が利用者のコードを動かしうるか（フィールドの型の
/// `has_specials`）。動かしうるハンドルの dataclass は、x のコピー `o` を持ってから読む（x はリストの要素や
/// ほかのオブジェクトのフィールドの参照でありうる。利用者のコードがそれを消しても、Python と同じく、repr している
/// オブジェクトは残り、後のフィールドもそのオブジェクトから読む）。
fn repr_hook(c: &ClassInfo, h: &str, runs_user: bool) -> String {
    if !c.dataclass && c.value {
        let text = format!("<__main__.{} object>", c.name);
        return format!("(void)x; return {};", str_lit(&text));
    }
    if !c.dataclass {
        return format!("return pt::object_repr({}, x.id());", str_lit(&c.name));
    }
    if c.fields.is_empty() {
        return format!("(void)x; return {};", str_lit(&format!("{}()", c.name)));
    }
    let keep = runs_user && !c.value;
    let o = if keep { "o" } else { "x" };
    let mut body = if c.value {
        format!("pt::Str s = {}; ", str_lit(&format!("{}(", c.name)))
    } else {
        let copy = if keep {
            format!("const {h} o = x; ")
        } else {
            String::new()
        };
        format!(
            "{copy}pt::ReprGuard guard({o}.id()); if (guard.busy()) return {}; pt::Str s = {}; ",
            str_lit("..."),
            str_lit(&format!("{}(", c.name))
        )
    };
    for (k, (name, _)) in c.fields.iter().enumerate() {
        let sep = if k == 0 { "" } else { ", " };
        body.push_str(&format!(
            "s += {}; s += pt::repr({o}->{}); ",
            str_lit(&format!("{sep}{name}=")),
            field_name(name)
        ));
    }
    body.push_str("s += ')'; return s;");
    body
}
