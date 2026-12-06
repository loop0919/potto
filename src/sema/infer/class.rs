//! クラスの型（判断5〜11、15、16）。
//!
//! - クラスの型は `Type::Class(番号)`（`Resolution::classes` の番号）。同じクラスどうしだけが合う。
//!   クラスの名前は、呼んで作ることと型注釈（`p: P`、`list[P]`）にだけ使える。`f = P` は
//!   `unsupported("クラスを値として使うこと")`、`P.x` は `unsupported("クラスの属性")`。
//! - フィールドの型は、クラスとフィールドごとに1つの型変数（`ClassType::fields`）。クラスの直下の型注釈、
//!   `__init__` の `self.x: T = v` の注釈、すべてのフィールドへの代入と単一化する。
//! - メソッドは、モジュール直下の def と同じく `DefInfo` を持ち、本体は class 文の位置で1回だけ検査する。
//!   最初の引数の型は `Type::Class(番号)`、`__init__` の戻り値は None。名前解決が断ったメソッド（書けない
//!   デコレータ、self の引数がない、同じ名前の2つ目）は型を付けず、その名前の呼び出しと読み書きは、診断を
//!   重ねずに毒にする。
//! - `受け手.x`（`Rule::Attr`）と `受け手.x = v`（`Rule::SetAttr`）は、受け手の型が決まるまで待つ（既定の
//!   型は入れない）。受け手がクラスなら、フィールドの型を返すか、値と単一化する。メソッドの呼び出しは
//!   method.rs の `Rule::Method` が、受け手がクラスなら `class_method` に渡す。
//! - 使うもの（判断8。`used_code`）：モジュール直下のコードから、def を指す名前（`Ref::Func`）と、
//!   呼び出すクラスの名前（`Ref::Class`）と型注釈のクラスを幅優先でたどる。使うクラスは `__init__`・`__eq__`・`__hash__`・
//!   `__lt__`・`__str__`・`__repr__` を使い、使うコードに `.名前` があれば、その名前のメソッドを使う。
//!   `+`・`-`・`*`（`+=` などを含む）があれば `__add__`・`__sub__`・`__mul__` を使う。使わないクラスと
//!   メソッドは生成せず、型が決まらなくても何も言わない。
//! - 特殊メソッド（判断5）：`__eq__` と `__lt__` の other はそのクラスで戻り値は bool、`__hash__` は int、
//!   `__str__` と `__repr__` は str（`special_types`）。
//! - 比べ（判断6・7。expr.rs の `stage_rule`）：同じクラスどうしの `==`・`!=`（`__eq__`、なければ同じオブジェクト
//!   か）と `is`・`is not`。`<` と `>` は `__lt__` を書いたクラスだけ（`orderable`。並べ替え・sorted・min・max
//!   も）。`<=` と `>=` は、クラスとクラスを含むタプル・リストに使えない。
//! - 辞書のキーと集合の要素（container.rs の `hash_ok`）：`__hash__` を書いたクラスか、dataclass でなく `__eq__` も
//!   書いていないクラス（同じオブジェクトかどうかで引く）。
//! - 左がクラスの `+`・`-`・`*`（判断9。`class_binary`）は、そのメソッドを呼ぶ。右は other の型と単一化する。
//!   使う演算のメソッドの other の型が最後まで決まらなければ、そのクラスにする（`special_other_round`）。
//! - dataclass（判断2・3・17。`__init__` を書いていないもの）を作る呼び出しは、フィールドを順に引数にする
//!   （`dataclass_args`）。名前つき引数はフィールドの名前。クラスの直下の既定値は def の既定値と同じく型注釈と
//!   同じ型の定数だけで、呼び出しの位置で埋める。既定値のないフィールドは、既定値のあるフィールドより前に書く。
//!   `==` は同じオブジェクトか、フィールドを順に比べる（生成の `pt_eq`）。
//! - 表示（`check_print_places`）：表示の位置（`print` の引数と `*x` の要素、`str(x)`、f 文字列の `{x}`）のクラスは
//!   `__str__` か `__repr__` を書いたものか dataclass。リストやタプルや辞書や集合の中と dataclass のフィールドは
//!   repr で表示するので、`__repr__` を書いたものか dataclass。

use std::collections::{HashMap, HashSet, VecDeque};

use super::expr::{Allow, CallArgs};
use super::func::{Callee, DefInfo, DefaultValue, keyword_span};
use super::method::MethodArgs;
use super::none::NoneTaint;
use super::{Impl, Infer, Outcome, Rule, has_var};
use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::checked::{Body, ClassInfo, Function, OpImpl};
use crate::sema::resolve::{Ref, Resolution, VarId};
use crate::sema::types::{Type, TypeStore};
use crate::source::Span;
use crate::syntax::ast::*;

/// クラスを使えば、いつも使う特殊メソッド（判断8）。
const ALWAYS_USED: &[&str] = &[
    "__init__", "__eq__", "__hash__", "__lt__", "__str__", "__repr__",
];

/// 型推論の、クラスごとの情報。
pub(super) struct ClassType {
    /// フィールドの名前と型と、作った位置（`ClassRes::fields` の順）。
    pub(super) fields: Vec<(String, Type, Span)>,
    /// フィールドごとの既定値（`__init__` を書いていない dataclass の、クラスの直下の値。ほかは None）。
    defaults: Vec<Option<DefaultValue>>,
    /// 型を付けたメソッドの名前と def 文の id（書いた順。同じ名前の最初の def だけ）。
    pub(super) methods: Vec<(String, NodeId)>,
    /// 名前解決が断ったメソッドの名前（書けないデコレータ、self の引数がない）。
    bad_methods: HashSet<String>,
    /// `__init__` の外で作るフィールドとして、名前解決が診断を出した名前（`ClassRes::outside_fields`）。
    /// この名前の読み書きと呼び出しには、診断を重ねない。
    outside_fields: HashSet<String>,
}

impl ClassType {
    fn field(&self, name: &str) -> Option<&Type> {
        self.fields
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, t, _)| t)
    }

    pub(super) fn method(&self, name: &str) -> Option<NodeId> {
        self.methods
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, id)| *id)
    }
}

/// 使うコードの中で見つけたもの（`used_code`）。
#[derive(Default)]
struct Found {
    /// 指す def とメソッド（たどる順）。
    defs: VecDeque<NodeId>,
    /// 名前で指すクラス。
    classes: Vec<usize>,
    /// `.名前` の名前と、演算子の特殊メソッドの名前（`__add__` など）。
    names: HashSet<String>,
}

impl<'a> Infer<'a> {
    /// クラスの名前（`TypeStore` の表示と型注釈に使う）と、class 文の id → 番号の表を作る。番号は
    /// `Resolution::classes` の番号。名前解決が受け付けたクラスは、モジュール直下の class 文だけ。
    pub(super) fn class_names(&mut self, module: &Module) {
        self.store.class_names = self.res.classes.iter().map(|c| c.name.clone()).collect();
        self.classes = self.res.classes.iter().map(|_| None).collect();
        for s in &module.body {
            if let StmtKind::Class(_) = s.kind
                && let Some(i) = self.res.classes.iter().position(|c| c.stmt == s.id)
            {
                self.class_of_stmt.insert(s.id, i);
                // 同じ名前の2つ目は、名前解決が診断を出した。
                self.class_by_name
                    .entry(self.res.classes[i].name.clone())
                    .or_insert(i);
            }
        }
    }

    /// 型注釈の名前 n がクラスなら、その型。
    pub(super) fn class_ann(&self, name: &str) -> Option<Type> {
        self.class_by_name.get(name).map(|&c| Type::Class(c))
    }

    /// 名前 e がクラスを指すか。
    pub(super) fn is_class_name(&self, e: &Expr) -> bool {
        matches!(e.kind, ExprKind::Name(_))
            && matches!(self.res.refs.get(&e.id), Some(Ref::Class(_)))
    }

    /// モジュール直下の class 文。名前解決が受け付けたクラスなら、クラスの表を作り、メソッドの `DefInfo` を
    /// 作る。返すのは、型を付けたメソッドの def 文の id（文の順）。
    pub(super) fn collect_class(&mut self, s: &'a Stmt, c: &'a ClassDef) -> Vec<NodeId> {
        let Some(&index) = self.class_of_stmt.get(&s.id) else {
            return Vec::new();
        };
        let me = Type::Class(index);
        // 既定値を引数にするのは、`__init__` を書いていない dataclass だけ（`__init__ のある @dataclass` は、
        // 名前解決が断った）。
        let dataclass = self.res.classes[index].dataclass && !self.has_special(index, "__init__");
        let mut fields = Vec::new();
        let mut defaults = Vec::new();
        let mut after_default = false;
        for f in self.res.classes[index].fields.clone() {
            let t = self.store.fresh();
            let mut default = None;
            if f.ann.is_some() {
                // クラスの直下の型注釈（同じ名前を何度書いてもよい）と、最後に書いた値（Python と同じく、それが
                // 既定値になる）。既定値は def の既定値と同じく、型注釈と同じ型の定数だけ。最後でない値も確かめる
                // （Python はクラスを作るときにすべての値を評価する。定数なら評価しなくても同じ）。
                let mut last = None;
                for b in &c.body.stmts {
                    let StmtKind::AnnAssign { target, ann, value } = &b.kind else {
                        continue;
                    };
                    if !matches!(&target.kind, ExprKind::Name(n) if *n == f.name) {
                        continue;
                    }
                    let at = super::stmt::type_expr_span(ann);
                    let a = self.ann_type(ann);
                    match &a {
                        Some(a) => {
                            if let Err(err) = self.store.unify(&t, a, at) {
                                let origin = self.store.origin(&t);
                                self.mismatch(&err.left, &err.right, at, origin);
                            }
                        }
                        None => self.mark_poison(&t),
                    }
                    if let (true, Some(v)) = (dataclass, value) {
                        last = Some(self.default_value(v, a.map(|a| (a, at)).as_ref()));
                    }
                }
                if dataclass {
                    match last {
                        Some(d) => {
                            default = Some(d);
                            after_default = true;
                        }
                        None if after_default => {
                            self.error(msg::dataclass_default_order(&f.name), f.span);
                        }
                        None => {}
                    }
                }
            }
            fields.push((f.name, t, f.span));
            defaults.push(default);
        }
        let mut methods = Vec::new();
        let mut bad_methods = HashSet::new();
        let mut seen = HashSet::new();
        let mut order = Vec::new();
        for b in &c.body.stmts {
            let StmtKind::Def(f) = &b.kind else { continue };
            let name = &f.name.name;
            // 同じ名前の2つ目は、名前解決が redefined_func を出した。
            if !seen.insert(name.clone()) {
                continue;
            }
            if !f.decorators.is_empty() || f.params.is_empty() {
                bad_methods.insert(name.clone());
                continue;
            }
            each_def_in(&f.body.stmts, &mut |s, f| {
                self.nested_defs.insert(s.id, f);
            });
            let (params, defaults, ret) = self.param_types(f);
            if let Err(err) = self.store.unify(&params[0], &me, f.params[0].name.span) {
                let origin = self.store.origin(&params[0]);
                self.mismatch(&err.left, &err.right, f.params[0].name.span, origin);
            }
            if name == "__init__" {
                // `__init__` が値を返せば、名前解決が init_return_value を出した。
                let _ = self.store.unify(&ret, &Type::None, f.name.span);
            }
            self.special_types(&me, f, &params, &ret);
            self.defs.insert(
                b.id,
                DefInfo {
                    f,
                    params,
                    defaults,
                    ret,
                    slot: 0,
                    func: None,
                    class: Some(index),
                },
            );
            methods.push((name.clone(), b.id));
            order.push(b.id);
        }
        self.classes[index] = Some(ClassType {
            fields,
            defaults,
            methods,
            bad_methods,
            outside_fields: self.res.classes[index]
                .outside_fields
                .iter()
                .cloned()
                .collect(),
        });
        order
    }

    /// 特殊メソッドの other と戻り値の型（判断5）：`__eq__` と `__lt__` の other はそのクラス（me）で、戻り値は
    /// bool。`__hash__` は int、`__str__` と `__repr__` は str。型注釈（と既定値）と合わなければ型の不一致を、
    /// 型注釈か引数の名前の位置に出す。引数の数の誤りは、名前解決が出した。
    fn special_types(&mut self, me: &Type, f: &FuncDef, params: &[Type], ret: &Type) {
        let name = f.name.name.as_str();
        let want = match name {
            "__eq__" | "__lt__" => Type::Bool,
            "__hash__" => Type::Int,
            "__str__" | "__repr__" => Type::Str,
            _ => return,
        };
        if matches!(name, "__eq__" | "__lt__")
            && let (Some(p), Some(t)) = (f.params.get(1), params.get(1))
        {
            let at = p
                .ann
                .as_ref()
                .map_or(p.name.span, super::stmt::type_expr_span);
            self.expect_type(t, me, at);
        }
        let at = f
            .ret
            .as_ref()
            .map_or(f.name.span, super::stmt::type_expr_span);
        self.expect_type(ret, &want, at);
    }

    /// t を want と単一化する。合わなければ型の不一致を at に出す。
    fn expect_type(&mut self, t: &Type, want: &Type, at: Span) {
        if let Err(err) = self.store.unify(want, t, at) {
            self.mismatch(&err.left, &err.right, at, None);
        }
    }

    /// クラスの表。名前解決が受け付けたクラスにはある（`collect_class`）。
    pub(super) fn class(&self, c: usize) -> &ClassType {
        self.classes[c]
            .as_ref()
            .expect("名前解決が受け付けたクラスには表がある")
    }

    /// クラス c に特殊メソッド name を書いたか。名前解決が断ったもの（書けないデコレータなど）も、診断を
    /// 重ねないように、書いたとする。型注釈はクラスの表を作る途中でも読むので、表を作る順によらない
    /// 名前解決の表を見る。
    pub(super) fn has_special(&self, c: usize, name: &str) -> bool {
        self.res.classes[c].wrote(name)
    }

    /// クラス c のオブジェクトを辞書のキーや集合の要素にできるか（`ClassRes::hashable`。生成も同じ決まりを読む）。
    pub(super) fn class_hashable(&self, c: usize) -> bool {
        self.res.classes[c].hashable()
    }

    /// 使う def・入れ子の def・メソッド（判断8）。使うクラスを `used_classes` に入れる。
    pub(super) fn used_code(&mut self, module: &Module) -> HashSet<NodeId> {
        let mut found = Found::default();
        self.scan(&module.body, &mut found);
        let mut used = HashSet::new();
        loop {
            while let Some(def) = found.defs.pop_front() {
                let f = match self.defs.get(&def) {
                    Some(info) => info.f,
                    None => match self.nested_defs.get(&def) {
                        Some(f) => *f,
                        None => continue,
                    },
                };
                if used.insert(def) {
                    for p in &f.params {
                        if let Some(a) = &p.ann {
                            self.ann_classes(a, &mut found.classes);
                        }
                    }
                    if let Some(a) = &f.ret {
                        self.ann_classes(a, &mut found.classes);
                    }
                    self.scan(&f.body.stmts, &mut found);
                }
            }
            let mut more = false;
            while let Some(c) = found.classes.pop() {
                if !self.used_classes.insert(c) {
                    continue;
                }
                // フィールドの型注釈のクラスも使う（フィールドの型は、まだ注釈だけで決まっている）。
                if let Some(class) = &self.classes[c] {
                    for (_, t, _) in &class.fields {
                        classes_in(&self.store.zonk(t), &mut found.classes);
                    }
                }
            }
            for &c in &self.used_classes {
                let Some(class) = &self.classes[c] else {
                    continue;
                };
                for (name, id) in &class.methods {
                    let wanted = ALWAYS_USED.contains(&name.as_str()) || found.names.contains(name);
                    if wanted && !used.contains(id) {
                        found.defs.push_back(*id);
                        more = true;
                    }
                }
            }
            if !more {
                return used;
            }
        }
    }

    /// 文の並び（def と class の中には入らない）の、def とクラスを指す名前、型注釈のクラス、`.名前`、
    /// `+`・`-`・`*`（`+=` などを含む）を found に足す。
    fn scan(&self, ss: &[Stmt], found: &mut Found) {
        each_expr_in(ss, &mut |e| match &e.kind {
            ExprKind::Name(_) => {
                if let Some(Ref::Func(d)) = self.res.refs.get(&e.id) {
                    found.defs.push_back(*d);
                }
            }
            // クラスの名前は、呼んで作るときだけ使う（値として使う名前と `P.x` には診断を出した）。
            ExprKind::Call { func, .. } => {
                if let Some(Ref::Class(s)) = self.res.refs.get(&func.id)
                    && let Some(&c) = self.class_of_stmt.get(s)
                {
                    found.classes.push(c);
                }
            }
            ExprKind::Attribute(_, a) => {
                found.names.insert(a.name.clone());
            }
            ExprKind::Binary(op, ..) => {
                if let Some(name) = op_method(*op) {
                    found.names.insert(name.to_string());
                }
            }
            _ => {}
        });
        each_stmt_in(ss, &mut |s| match &s.kind {
            StmtKind::AugAssign { op, .. } => {
                if let Some(name) = op_method(*op) {
                    found.names.insert(name.to_string());
                }
            }
            StmtKind::AnnAssign { ann, .. } => self.ann_classes(ann, &mut found.classes),
            _ => {}
        });
    }

    /// 型注釈の中のクラスを out に足す。
    fn ann_classes(&self, t: &TypeExpr, out: &mut Vec<usize>) {
        match t {
            TypeExpr::Name(n) => out.extend(self.class_by_name.get(&n.name).copied()),
            TypeExpr::Generic(_, args) => args.iter().for_each(|a| self.ann_classes(a, out)),
            TypeExpr::Error(_) => {}
        }
    }

    /// class 文。dataclass のフィールドの既定値とメソッドの既定値の式の型を記録し、メソッドの本体を検査する
    /// （func.rs の `def_stmt`）。
    pub(super) fn class_stmt(&mut self, s: &Stmt, c: &ClassDef) {
        let Some(&index) = self.class_of_stmt.get(&s.id) else {
            // 名前解決が断った class 文（ここでの class）。
            return;
        };
        let has_defaults = self.class(index).defaults.iter().any(Option::is_some);
        for b in &c.body.stmts {
            match &b.kind {
                StmtKind::AnnAssign { value: Some(v), .. } if has_defaults => self.default_expr(v),
                StmtKind::Def(f) => self.def_stmt(b.id, f),
                _ => {}
            }
        }
    }

    // ---- 作る呼び出し ----

    /// クラスの名前の呼び出し `P(...)`。`__init__` があれば、その self の後の引数に当てる。`__init__` のない
    /// dataclass は、フィールドを順に引数にする（`dataclass_args`）。
    pub(super) fn construct(&mut self, e: &Expr, stmt: NodeId, args: &[Arg]) -> Type {
        let Some(&c) = self.class_of_stmt.get(&stmt) else {
            return self.poison();
        };
        let name = self.res.classes[c].name.clone();
        if self.class(c).bad_methods.contains("__init__") {
            // 名前解決が `__init__` を断った。
            return self.poison();
        }
        if self.res.classes[c].dataclass && self.class(c).method("__init__").is_none() {
            if !self.dataclass_args(c, e.span, args) {
                return self.poison();
            }
            self.put_op(e.id, OpImpl::Construct { class: c });
            return Type::Class(c);
        }
        // 引数には、関数の値を置ける（value.rs）。
        for a in args {
            if let Arg::Positional(x) | Arg::Keyword(_, x) = a {
                self.allow_func(x);
            }
        }
        match self.class(c).method("__init__") {
            Some(init) => {
                let info = &self.defs[&init];
                let f = info.f;
                let params = info.params[1..].to_vec();
                let defaults = info.defaults[1..].to_vec();
                let names: Vec<&str> = f.params[1..].iter().map(|p| p.name.name.as_str()).collect();
                let Some(CallArgs { pos, kw, bad }) =
                    self.call_args(&name, args, &names, Allow::Plain)
                else {
                    return self.bad_call(&params);
                };
                if bad {
                    return self.bad_call(&params);
                }
                let callee = Callee {
                    name: &name,
                    names: &names,
                    params: &params,
                    defaults: &defaults,
                };
                let kw_span = |k: &str| keyword_span(args, k);
                if !self.place_args(&callee, pos, kw, e.span, &kw_span) {
                    return self.bad_call(&params);
                }
            }
            None => {
                let Some(CallArgs { pos, bad, .. }) =
                    self.call_args(&name, args, &[], Allow::Plain)
                else {
                    return self.poison();
                };
                if bad {
                    return self.poison();
                }
                if !pos.is_empty() {
                    self.error(msg::arg_count(&name, 0, pos.len()), e.span);
                    for (t, _) in &pos {
                        self.mark_poison(t);
                    }
                    return self.poison();
                }
            }
        }
        self.put_op(e.id, OpImpl::Construct { class: c });
        Type::Class(c)
    }

    /// `__init__` のない dataclass c を作る呼び出しの引数を、def の呼び出しと同じ規則（位置、フィールドの名前の
    /// 名前つき引数、既定値の順）でフィールドに当てる。誤りがあれば診断を出して false。フィールドには関数の
    /// 値を入れられないので、引数に関数の値は置けない。
    fn dataclass_args(&mut self, c: usize, span: Span, args: &[Arg]) -> bool {
        let name = self.res.classes[c].name.clone();
        let class = self.class(c);
        let field_names: Vec<String> = class.fields.iter().map(|f| f.0.clone()).collect();
        let params: Vec<Type> = class.fields.iter().map(|f| f.1.clone()).collect();
        let defaults = class.defaults.clone();
        let names: Vec<&str> = field_names.iter().map(String::as_str).collect();
        let Some(CallArgs { pos, kw, bad }) = self.call_args(&name, args, &names, Allow::Plain)
        else {
            self.bad_call(&params);
            return false;
        };
        if bad {
            self.bad_call(&params);
            return false;
        }
        let callee = Callee {
            name: &name,
            names: &names,
            params: &params,
            defaults: &defaults,
        };
        let kw_span = |k: &str| keyword_span(args, k);
        if !self.place_args(&callee, pos, kw, span, &kw_span) {
            self.bad_call(&params);
            return false;
        }
        true
    }

    // ---- フィールドとメソッド ----

    /// `e`（`base.x` か、それを根元に持つもの）の受け手を検査できるか。できなければ診断を出して（名前解決が
    /// 誤りを出した名前には出さない）false。`what` は、組み込み関数と def の名前の属性に出す unsupported の文言。
    fn field_base_ok(&mut self, e: &Expr, base: &Expr, what: &str) -> bool {
        if self.root_unresolved(e) {
            return false;
        }
        let what = if self.root_module(e) {
            "このメソッド"
        } else if self.is_class_name(base) {
            "クラスの属性"
        } else if matches!(base.kind, ExprKind::Name(_))
            && matches!(
                self.res.refs.get(&base.id),
                Some(Ref::Builtin(_) | Ref::Func(_))
            )
        {
            what
        } else {
            return true;
        };
        self.error(msg::unsupported(what), e.span);
        false
    }

    /// フィールドの読み出し `base.attr`（`Rule::Attr`）。
    pub(super) fn field_read(&mut self, e: &Expr, base: &Expr, attr: &Ident) -> Type {
        if !self.field_base_ok(e, base, "メソッドを値として使うこと") {
            return self.poison();
        }
        let recv = self.expr(base);
        let rule = Rule::Attr(attr.name.clone());
        self.rule(e.id, e.span, rule, vec![(recv, base.span)])
    }

    /// フィールドへの代入 `base.attr = 値`（`Rule::SetAttr`）。t は値の型、at は値の位置。結果は
    /// フィールドの型で、代入先の式の型として記録する。受け手は値の後にたどる（Python と同じ順）。
    pub(super) fn set_field(
        &mut self,
        target: &Expr,
        base: &Expr,
        attr: &Ident,
        t: &Type,
        at: Span,
    ) {
        let ft = if self.field_base_ok(target, base, "このメソッド") {
            let recv = self.expr(base);
            let rule = Rule::SetAttr(attr.name.clone());
            self.rule(
                target.id,
                target.span,
                rule,
                vec![(recv, base.span), (t.clone(), at)],
            )
        } else {
            self.mark_poison(t);
            self.poison()
        };
        self.record(target.id, target.span, ft);
    }

    /// `base.attr op= 値`。フィールドの型と値で `Rule::AugAssign` を当てはめ、結果をフィールドの型と
    /// 単一化する（container.rs の `aug_item` と同じ）。
    pub(super) fn aug_field(&mut self, s: &Stmt, target: &Expr, op: BinOp, value: &Expr) {
        // 受け手を1回だけたどる（生成も同じ）。
        let ft = self.expr(target);
        let rt = self.expr(value);
        let args = vec![(ft.clone(), target.span), (rt, value.span)];
        let result = self.rule(s.id, s.span, Rule::AugAssign(op), args);
        if self.is_poisoned(&ft) || self.is_poisoned(&result) {
            return;
        }
        if let Err(err) = self.store.unify(&ft, &result, s.span) {
            let origin = self.store.origin(&ft);
            self.mismatch(&err.left, &err.right, s.span, origin);
        }
    }

    /// `Rule::Attr`。args は受け手1つ。
    pub(super) fn attr_rule(&mut self, name: &str, args: &[(Type, Span)], span: Span) -> Outcome {
        match self.store.resolve(&args[0].0) {
            Type::Var(_) => Outcome::Wait,
            Type::Class(c) => {
                let class = self.class(c);
                if let Some(t) = class.field(name) {
                    Outcome::Done(t.clone(), Impl::None)
                } else if class.bad_methods.contains(name) || class.outside_fields.contains(name) {
                    Outcome::Silent
                } else if class.method(name).is_some() {
                    self.unsupported_outcome("メソッドを値として使うこと", span)
                } else {
                    self.no_attribute(c, name, span)
                }
            }
            _ => self.unsupported_outcome("メソッドを値として使うこと", span),
        }
    }

    /// `Rule::SetAttr`。args は受け手と値。フィールドの型と値の型を単一化し、フィールドの型を返す。
    pub(super) fn set_attr_rule(
        &mut self,
        name: &str,
        args: &[(Type, Span)],
        span: Span,
    ) -> Outcome {
        match self.store.resolve(&args[0].0) {
            Type::Var(_) => Outcome::Wait,
            Type::Class(c) => {
                let class = self.class(c);
                if let Some(t) = class.field(name).cloned() {
                    let (v, at) = &args[1];
                    match self.store.unify(&t, v, *at) {
                        Ok(()) => Outcome::Done(t, Impl::None),
                        Err(err) => {
                            if self.note_none_clash(&err, NoneTaint::Field(c, name.to_string())) {
                                return Outcome::Silent;
                            }
                            let origin = self.store.origin(&t);
                            let d = self.mismatch_diag(&err.left, &err.right, *at, origin);
                            Outcome::Fail(d)
                        }
                    }
                } else if class.bad_methods.contains(name) || class.outside_fields.contains(name) {
                    Outcome::Silent
                } else if class.method(name).is_some() {
                    let d = Diagnostic::error(msg::field_method_clash(name), span);
                    Outcome::Fail(d)
                } else {
                    self.no_attribute(c, name, span)
                }
            }
            _ => self.unsupported_outcome("このメソッド", span),
        }
    }

    fn unsupported_outcome(&self, what: &str, span: Span) -> Outcome {
        Outcome::Fail(Diagnostic::error(msg::unsupported(what), span))
    }

    fn no_attribute(&self, c: usize, name: &str, span: Span) -> Outcome {
        let ty = self.display(&Type::Class(c));
        Outcome::Fail(Diagnostic::error(msg::no_attribute(&ty, name), span))
    }

    /// 受け手がクラス c のメソッドの呼び出し（method.rs の `method_rule`）。`ids` は位置引数と名前つき
    /// 引数の式の id（`call` の位置引数と名前つき引数の順）。
    pub(super) fn class_method(&mut self, c: usize, call: &MethodArgs, ids: &[NodeId]) -> Outcome {
        let name = call.name;
        if name == "__init__" {
            return self.unsupported_outcome("__init__ の呼び出し", call.span);
        }
        let class = self.class(c);
        let Some(id) = class.method(name) else {
            if class.bad_methods.contains(name) || class.outside_fields.contains(name) {
                return Outcome::Silent;
            }
            if class.field(name).is_some() {
                let ty = self.display(&Type::Class(c));
                let d = Diagnostic::error(msg::method_unavailable(&ty, name), call.span);
                return Outcome::Fail(d);
            }
            return self.no_attribute(c, name, call.span);
        };
        let info = &self.defs[&id];
        let (f, func, ret) = (info.f, info.func, info.ret.clone());
        let params = info.params[1..].to_vec();
        let defaults = info.defaults[1..].to_vec();
        let names: Vec<&str> = f.params[1..].iter().map(|p| p.name.name.as_str()).collect();
        let qualified = format!("{}.{name}", self.res.classes[c].name);
        // 誤りのある呼び出しからは、メソッドの引数の型を決めない（本体に unresolved を重ねない）。
        let fail = |inf: &mut Self, d: Diagnostic| {
            inf.bad_call(&params);
            Outcome::Fail(d)
        };
        // 名前で書いた引数 `extend`・`join` の繰り返しの値とジェネレータ式は、組み込みのメソッドのために
        // 置けるとしていた（method.rs の `value_method_call`）。利用者のメソッドには渡せない。
        if matches!(name, "extend" | "join")
            && let Some(first) = ids.first()
        {
            self.consumed.remove(first);
            if self.gen_places.contains_key(first) {
                let at = call.pos.first().map_or(call.span, |(_, at)| *at);
                let d = Diagnostic::error(msg::unsupported("ここでのジェネレータ式"), at);
                return fail(self, d);
            }
        }
        // 引数には、関数の値を置ける（def の呼び出しと同じ）。
        self.func_ok.extend(ids.iter().copied());
        if let Some((k, _)) = call.kw.iter().find(|(k, _)| !names.contains(k)) {
            let d = Diagnostic::error(msg::unknown_kw(&qualified, k), call.span);
            return fail(self, d);
        }
        let pos = call.pos.to_vec();
        let kw = call
            .kw
            .iter()
            .map(|(k, (t, at))| (k.to_string(), t.clone(), *at))
            .collect();
        let callee = Callee {
            name: &qualified,
            names: &names,
            params: &params,
            defaults: &defaults,
        };
        if !self.place_args(&callee, pos, kw, call.span, &|_| None) {
            self.bad_call(&params);
            return Outcome::Silent;
        }
        match func {
            Some(func) => Outcome::Done(ret, Impl::Op(OpImpl::MethodCall { func })),
            // 使うコードから、使わないクラスのメソッドを呼んだ。使わないコードで作ったオブジェクトの
            // 型が、使うコードに届いたときだけ起きる（そのオブジェクトは作られない）。生成できない。
            None if self.slots[self.cur].report_unresolved => {
                Outcome::Fail(Diagnostic::error(msg::unresolved(), call.span))
            }
            None => Outcome::Done(ret, Impl::None),
        }
    }

    // ---- 比べと演算（判断6・7・9） ----

    /// 左がクラス c の `+`・`-`・`*`（`Rule::Binary` と `Rule::AugAssign`。args は左と右）。メソッド name が
    /// あれば、右を other と単一化し、戻り値の型にする。右の型が決まっていなくても当てはめる。メソッドが
    /// なければ op_types（右が決まるまで待つ）。左右を入れ替えた形（`1 + v`）は、ほかの規則が断る。
    pub(super) fn class_binary(
        &mut self,
        c: usize,
        (op, name): (BinOp, &str),
        args: &[(Type, Span)],
        span: Span,
    ) -> Outcome {
        let (r, at) = (&args[1].0, args[1].1);
        let class = self.class(c);
        let Some(id) = class.method(name) else {
            if class.bad_methods.contains(name) {
                return Outcome::Silent;
            }
            let r = self.store.resolve(r);
            if matches!(r, Type::Var(_)) {
                return Outcome::Wait;
            }
            return self.fail_op(op.symbol(), &Type::Class(c), Some(&r), span);
        };
        let info = &self.defs[&id];
        let (func, ret, params) = (info.func, info.ret.clone(), info.params.clone());
        if params.len() != 2 {
            // 引数の数の誤りは、名前解決が出した。
            self.bad_call(&params[1..]);
            return Outcome::Silent;
        }
        if let Err(err) = self.store.unify(&params[1], r, at) {
            let origin = self.store.origin(&params[1]);
            return Outcome::Fail(self.mismatch_diag(&err.left, &err.right, at, origin));
        }
        match func {
            Some(func) => Outcome::Done(ret, Impl::Op(OpImpl::ClassBinary { func })),
            // 使うコードから届かないクラスのメソッド（`class_method` と同じ）。
            None if self.slots[self.cur].report_unresolved => {
                Outcome::Fail(Diagnostic::error(msg::unresolved(), span))
            }
            None => Outcome::Done(ret, Impl::None),
        }
    }

    /// 使う演算のメソッド（`__add__`・`__sub__`・`__mul__`）の other の型が、既定の型を入れる回のすべてで
    /// 決まらなければ、そのクラスの型にする（判断9。そのメソッドは、そのクラスのオブジェクトを右にして
    /// 呼ばれていないので、出力は変わらない）。入れたら true。
    pub(super) fn special_other_round(&mut self) -> bool {
        let mut classes: Vec<usize> = self.used_classes.iter().copied().collect();
        classes.sort();
        let mut changed = false;
        for c in classes {
            let Some(class) = &self.classes[c] else {
                continue;
            };
            let ids: Vec<NodeId> = OP_METHODS.iter().filter_map(|n| class.method(n)).collect();
            for id in ids {
                let info = &self.defs[&id];
                let (Some(_), Some(other), Some(p)) =
                    (info.func, info.params.get(1).cloned(), info.f.params.get(1))
                else {
                    continue;
                };
                let at = p.name.span;
                if matches!(self.store.resolve(&other), Type::Var(_)) && !self.is_poisoned(&other) {
                    changed |= self.store.unify(&other, &Type::Class(c), at).is_ok();
                }
            }
        }
        changed
    }

    /// 型 t に、`__lt__` を書いていないクラスがあるか（並べられないときのヒント）。
    fn lacks_lt(&self, t: &Type) -> bool {
        let mut cs = Vec::new();
        classes_in(&self.store.zonk(t), &mut cs);
        cs.iter().any(|&c| !self.has_special(c, "__lt__"))
    }

    /// 並べられない型 ordered（`orderable` が断った）の診断 d に、`__lt__` を書いていないクラスがあれば、
    /// ヒント class_lt_help を付ける。
    pub(super) fn lt_help(&self, d: Diagnostic, ordered: &Type) -> Diagnostic {
        if self.lacks_lt(ordered) {
            d.help(msg::class_lt_help())
        } else {
            d
        }
    }

    /// 並べられない（`orderable` が断った）。op は診断に出す関数の名前、shown は診断に出す型、ordered は
    /// 並べようとした型。
    pub(super) fn fail_order(&self, op: &str, shown: &Type, ordered: &Type, span: Span) -> Outcome {
        let d = Diagnostic::error(msg::op_types(op, &self.display(shown), None), span);
        Outcome::Fail(self.lt_help(d, ordered))
    }

    /// 比べの1段の op_types の診断のヒント。`is` は is_help。大小の比べは、`<=`・`>=` でクラスを含むか、
    /// `__lt__` を書いていないクラスを含めば class_lt_help。
    pub(super) fn cmp_help(&self, op: CmpOp, l: &Type, r: &Type) -> Option<String> {
        let has_class = |t: &Type| contains_class(&self.store.zonk(t));
        match op {
            CmpOp::Is | CmpOp::IsNot => Some(msg::is_help()),
            CmpOp::Le | CmpOp::Ge if has_class(l) || has_class(r) => Some(msg::class_lt_help()),
            CmpOp::Lt | CmpOp::Gt | CmpOp::Le | CmpOp::Ge
                if self.lacks_lt(l) || self.lacks_lt(r) =>
            {
                Some(msg::class_lt_help())
            }
            _ => None,
        }
    }

    /// 辞書のキーや集合の要素にできない型 t の診断。辞書のキーや集合の要素にできないクラスを含めば、ヒント
    /// class_hash_help を付ける。
    pub(super) fn unhashable_diag(&self, t: &Type, at: Span) -> Diagnostic {
        let z = self.store.zonk(t);
        let d = Diagnostic::error(msg::unhashable(&self.display(&z)), at);
        let mut cs = Vec::new();
        classes_in(&z, &mut cs);
        if cs.iter().any(|&c| !self.class_hashable(c)) {
            d.help(msg::class_hash_help())
        } else {
            d
        }
    }

    // ---- 表示 ----

    /// 表示する値（`print` の引数と `*x` の要素、`str(x)`、f 文字列の書式のない `{x}`、`assert` の文言）を
    /// 覚える。型が決まった後に `check_print_places` が確かめる。
    pub(super) fn note_print(&mut self, t: &Type, span: Span) {
        self.print_places.push((t.clone(), span));
    }

    /// 表示する値の型に、表示できないクラスがあれば not_printable を出す（1つの位置に1つ）。ヒントは、そのクラスが
    /// 表示の位置にあれば printable_help、リストやタプルの中か dataclass のフィールドにあれば repr_help。
    /// 型がすべて決まった後、unresolved の前に呼ぶ。
    pub(super) fn check_print_places(&mut self) {
        for (t, span) in std::mem::take(&mut self.print_places) {
            if self.is_poisoned(&t) {
                continue;
            }
            let z = self.store.zonk(&t);
            if let Some((c, shown)) = self.unprintable(&z, true, &mut HashSet::new()) {
                let help = if shown {
                    msg::printable_help()
                } else {
                    msg::repr_help()
                };
                let ty = self.display(&Type::Class(c));
                self.diags
                    .push(Diagnostic::error(msg::not_printable(&ty), span).help(help));
                self.mark_poison(&t);
            }
        }
    }

    /// 型 t の値を表示できなければ、表示できないクラスと、それが表示の位置（str で表示する）にあるか。
    /// shown は t が表示の位置にあるか（そうでなければ repr で表示する）。
    /// - 表示の位置のクラスは `__str__` で、なければ repr で表示する。
    /// - repr は `__repr__`、なければ dataclass の `P(x=…)`（フィールドを repr で表示する）。どちらもなければ
    ///   表示できない。
    ///
    /// seen は、フィールドを調べた dataclass（自分を含む dataclass で止まるように）。
    fn unprintable(
        &self,
        t: &Type,
        shown: bool,
        seen: &mut HashSet<usize>,
    ) -> Option<(usize, bool)> {
        // repr で表示する、中の値の型。
        let inner: Vec<Type> = match t {
            &Type::Class(c) => {
                if (shown && self.has_special(c, "__str__")) || self.has_special(c, "__repr__") {
                    return None;
                }
                if !self.res.classes[c].dataclass {
                    return Some((c, shown));
                }
                if !seen.insert(c) {
                    return None;
                }
                let fields = self.classes[c].as_ref().map_or(&[][..], |k| &k.fields[..]);
                fields.iter().map(|f| self.store.zonk(&f.1)).collect()
            }
            Type::Tuple(items) => items.clone(),
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) => vec![(**t).clone()],
            Type::Dict(k, v) => vec![(**k).clone(), (**v).clone()],
            _ => return None,
        };
        inner.iter().find_map(|t| self.unprintable(t, false, seen))
    }

    // ---- 終わり ----

    /// 使うクラスのフィールドで、型が決まらないもの（の位置）。`report_unresolved` が使う。
    pub(super) fn open_fields(&self) -> Vec<(Type, Span)> {
        let mut out = Vec::new();
        for &c in &self.used_classes {
            if let Some(class) = &self.classes[c] {
                out.extend(class.fields.iter().map(|(_, t, at)| (t.clone(), *at)));
            }
        }
        out.sort_by_key(|(_, at)| (at.start, at.end));
        out
    }
}

/// `Checked::classes` を作る。使うクラスは、使うコードで名前を書いたクラス（`named`）と、生成するコードの型
/// （`generated`：モジュールの変数、モジュール直下のコード、使う関数）に出てくるクラスと、それらのフィールドの
/// 型に出てくるクラス。使うクラスのフィールドの型が決まらなければ、そのフィールドの位置を返す。
pub(super) fn class_infos(
    res: &Resolution,
    store: &TypeStore,
    tables: &[Option<ClassType>],
    named: &HashSet<usize>,
    defs: &HashMap<NodeId, DefInfo>,
    generated: (&[(VarId, Type)], &Body, &[Function]),
) -> Result<Vec<ClassInfo>, Span> {
    let (globals, main, functions) = generated;
    let mut used: Vec<usize> = named.iter().copied().collect();
    used.sort();
    for (_, t) in globals {
        classes_in(t, &mut used);
    }
    let mut bodies = vec![main];
    for f in functions {
        bodies.push(&f.body);
        f.params.iter().for_each(|t| classes_in(t, &mut used));
        classes_in(&f.ret, &mut used);
    }
    for b in bodies {
        for t in b.expr_types.values().chain(b.var_types.values()) {
            classes_in(t, &mut used);
        }
        for (ps, r) in b.nested.values() {
            ps.iter().for_each(|t| classes_in(t, &mut used));
            classes_in(r, &mut used);
        }
    }
    // フィールドの型に出てくるクラスも使う（`used` は伸びる）。
    let mut fields: HashMap<usize, Vec<(String, Type)>> = HashMap::new();
    let mut i = 0;
    while i < used.len() {
        let c = used[i];
        i += 1;
        let Some(table) = &tables[c] else {
            continue;
        };
        let mut zonked = Vec::new();
        for (name, t, at) in &table.fields {
            let z = store.zonk(t);
            if has_var(&z) {
                return Err(*at);
            }
            classes_in(&z, &mut used);
            zonked.push((name.clone(), z));
        }
        fields.insert(c, zonked);
    }
    let func_of = |id: &NodeId| defs.get(id).and_then(|info| info.func);
    let mut out = Vec::new();
    for (c, class) in res.classes.iter().enumerate() {
        let is_used = used.contains(&c) && tables[c].is_some();
        let mut info = ClassInfo {
            stmt: class.stmt,
            name: class.name.clone(),
            used: is_used,
            dataclass: class.dataclass,
            value: false,
            fields: fields.remove(&c).filter(|_| is_used).unwrap_or_default(),
            init: None,
            specials: Vec::new(),
        };
        if let Some(table) = tables[c].as_ref().filter(|_| is_used) {
            for (name, id) in &table.methods {
                let Some(func) = func_of(id) else { continue };
                if name == "__init__" {
                    info.init = Some(func);
                } else if name.starts_with("__") && name.ends_with("__") {
                    info.specials.push((name.clone(), func));
                }
            }
        }
        out.push(info);
    }
    Ok(out)
}

/// 演算子の特殊メソッドの名前。
const OP_METHODS: &[&str] = &["__add__", "__sub__", "__mul__"];

/// 演算子が使う特殊メソッドの名前（判断8・9）。
pub(super) fn op_method(op: BinOp) -> Option<&'static str> {
    match op {
        BinOp::Add => Some("__add__"),
        BinOp::Sub => Some("__sub__"),
        BinOp::Mul => Some("__mul__"),
        _ => None,
    }
}

/// 文の並びの文を f に渡す（if・while・for の本体の中も。def と class の中には入らない）。
fn each_stmt_in(ss: &[Stmt], f: &mut dyn FnMut(&Stmt)) {
    for s in ss {
        f(s);
        match &s.kind {
            StmtKind::If { branches, orelse } => {
                for (_, b) in branches {
                    each_stmt_in(&b.stmts, f);
                }
                if let Some(b) = orelse {
                    each_stmt_in(&b.stmts, f);
                }
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
                each_stmt_in(&body.stmts, f)
            }
            _ => {}
        }
    }
}

/// 型の中にクラスがあるか（タプル・リスト・辞書・集合・可変長タプルの中も。関数の値と繰り返しの値の中は
/// 見ない。それらはほかの検査が断る）。
pub(super) fn contains_class(t: &Type) -> bool {
    match t {
        Type::Class(_) => true,
        Type::Tuple(items) => items.iter().any(contains_class),
        Type::List(t) | Type::Set(t) | Type::VarTuple(t) => contains_class(t),
        Type::Dict(k, v) => contains_class(k) || contains_class(v),
        _ => false,
    }
}

/// 型の中のクラスをすべて out に足す（関数の値と繰り返しの値の中も）。
pub(super) fn classes_in(t: &Type, out: &mut Vec<usize>) {
    match t {
        Type::Class(c) => {
            if !out.contains(c) {
                out.push(*c);
            }
        }
        Type::Tuple(items) => items.iter().for_each(|i| classes_in(i, out)),
        Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => classes_in(t, out),
        Type::Dict(k, v) => {
            classes_in(k, out);
            classes_in(v, out);
        }
        Type::Func(ps, r) => {
            ps.iter().for_each(|p| classes_in(p, out));
            classes_in(r, out);
        }
        Type::Var(_) | Type::Int | Type::Float | Type::Bool | Type::Str | Type::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{errs, has_types, run};
    use crate::msg;
    use crate::sema::checked::Checked;
    use crate::sema::types::TypeStore;

    const P: &str = "class P:\n  def __init__(self, x):\n    self.x = x\n    self.ys = []\n  def add(self, y):\n    self.ys.append(y)\n    return len(self.ys)\n";

    fn checked(src: &str) -> Checked {
        let (_, _, c, ds) = run(src);
        let msgs: Vec<&str> = ds.iter().map(|d| d.message.as_str()).collect();
        assert!(ds.is_empty(), "診断が出た: {msgs:?}");
        c.expect("診断がないのに Checked がない")
    }

    /// 使うクラスのフィールドの型を、`P.x: int` の形で改行でつなぐ。
    fn fields(src: &str) -> String {
        let c = checked(src);
        let mut store = TypeStore::new();
        store.class_names = c.classes.iter().map(|k| k.name.clone()).collect();
        c.classes
            .iter()
            .filter(|k| k.used)
            .flat_map(|k| {
                k.fields
                    .iter()
                    .map(|(n, t)| format!("{}.{n}: {}", k.name, store.display(t)))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ---- 計画のテスト ----

    #[test]
    fn classes_fields_and_methods() {
        has_types(
            &format!("{P}p = P(1)\nn = p.add(2.5)\n"),
            &["p: P", "n: int"],
        );
        assert_eq!(
            fields(&format!("{P}p = P(1)\np.add(2.5)\n")),
            "P.x: int\nP.ys: list[float]"
        );
        assert_eq!(
            errs(&format!("{P}P(1)\nP(\"a\")\n")),
            vec!["型が合いません：int と str"]
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\np.z = 3\n")),
            vec!["P に z というフィールドやメソッドはありません"]
        );
        assert_eq!(
            errs(&format!("{P}P()\n")),
            vec!["P の引数の数が合いません（1 個のところに 0 個）"]
        );
        assert_eq!(
            errs(&format!("{P}P(1).add(1, 2)\n")),
            vec!["P.add の引数の数が合いません（1 個のところに 2 個）"]
        );
        assert_eq!(
            errs(&format!("{P}f = P\n")),
            vec![msg::unsupported("クラスを値として使うこと")]
        );
        assert_eq!(
            errs(&format!("{P}P.add\n")),
            vec![msg::unsupported("クラスの属性")]
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\ng = p.add\n")),
            vec![msg::unsupported("メソッドを値として使うこと")]
        );
        // 使わないメソッドは、引数の型が決まらなくてもよい（判断8）
        assert_eq!(
            errs(
                "class Q:\n  def __init__(self):\n    self.v = 0\n  def same(self, a, b):\n    return a == b\nq = Q()\nprint(q.v)\n"
            ),
            Vec::<String>::new()
        );
        // 使わないクラスは、フィールドの型が決まらなくてもよい
        assert_eq!(
            errs("class Q:\n  def __init__(self, a):\n    self.a = a\nprint(1)\n"),
            Vec::<String>::new()
        );
        // 組み込みの型と同じ名前のメソッドは、使うものになる（判断8）
        assert_eq!(
            errs(
                "class Q:\n  def __init__(self):\n    self.v = 0\n  def append(self, a):\n    return a\nq = Q()\nb = [1]\nb.append(2)\n"
            ),
            vec!["型が決まりません"]
        );
        assert_eq!(
            errs("class Q:\n  def __init__(self, f):\n    self.f = f\nQ(abs)\n")[0],
            msg::func_escape()
        );
    }

    // ---- そのほか ----

    #[test]
    fn misplaced_class_is_reported_once() {
        assert_eq!(
            errs("def f():\n  class A:\n    pass\n"),
            vec![msg::unsupported("ここでの class")]
        );
    }

    #[test]
    fn construct_without_init() {
        let e = "class E:\n  def one(self):\n    return 1\n";
        has_types(&format!("{e}x = E()\nn = x.one()\n"), &["x: E", "n: int"]);
        assert_eq!(
            errs(&format!("{e}E(1)\n")),
            vec!["E の引数の数が合いません（0 個のところに 1 個）"]
        );
        has_types("@dataclass\nclass D:\n  x: int = 5\nd = D()\n", &["d: D"]);
    }

    #[test]
    fn init_keywords_and_defaults() {
        let q = "class Q:\n  def __init__(self, a, b=2):\n    self.a = a\n    self.b = b\n  def f(self, k=1.5):\n    return self.a * k\n";
        has_types(
            &format!("{q}x = Q(b=3, a=1)\ny = x.f()\nz = x.f(k=2.0)\n"),
            &["x: Q", "y: float", "z: float"],
        );
        assert_eq!(
            errs(&format!("{q}Q(1, c=2)\n")),
            vec!["Q に c という引数はありません"]
        );
        assert_eq!(
            errs(&format!("{q}Q(1).f(c=2)\n")),
            vec!["Q.f に c という引数はありません"]
        );
    }

    #[test]
    fn methods_by_name() {
        assert_eq!(
            errs(&format!("{P}p = P(1)\np.x()\n")),
            vec![msg::method_unavailable("P", "x")]
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\np.__init__(2)\n")),
            vec![msg::unsupported("__init__ の呼び出し")]
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\np.zz()\n")),
            vec![msg::no_attribute("P", "zz")]
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\nprint(p.zz)\n")),
            vec![msg::no_attribute("P", "zz")]
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\np.add = 1\n")),
            vec![msg::field_method_clash("add")]
        );
        assert_eq!(
            errs(&format!("{P}P.add(P(1), 2)\n")),
            vec![msg::unsupported("クラスの属性")]
        );
        // 組み込みの extend のために置けるとした繰り返しの値とジェネレータ式は、利用者のメソッドには渡せない。
        let e = "class E:\n  def __init__(self):\n    self.v = [0]\n  def extend(self, xs):\n    for x in xs:\n      self.v.append(x)\ne = E()\n";
        assert_eq!(
            errs(&format!("{e}e.extend(x for x in [1])\n")),
            vec![msg::unsupported("ここでのジェネレータ式")]
        );
        assert_eq!(
            errs(&format!("{e}e.extend(range(3))\n")),
            vec![msg::iter_value("range")]
        );
        assert_eq!(
            errs(&format!("{e}e.extend([1, 2])\n")),
            Vec::<String>::new()
        );
        // メソッドにも無名関数を渡せる。
        assert_eq!(
            errs(
                "class R:\n  def __init__(self):\n    self.v = 1\n  def ap(self, f):\n    return f(self.v)\nprint(R().ap(v => v + 1))\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn non_class_attributes_keep_plan2_wording() {
        assert_eq!(
            errs("a = [1]\nb = a.x\n"),
            vec![msg::unsupported("メソッドを値として使うこと")]
        );
        assert_eq!(
            errs("a = [1]\na.x = 1\n"),
            vec![msg::unsupported("このメソッド")]
        );
        assert_eq!(
            errs("f = str.lower\n"),
            vec![msg::unsupported("メソッドを値として使うこと")]
        );
    }

    #[test]
    fn field_assignments() {
        assert_eq!(
            fields(&format!("{P}p = P(1)\np.x += 2\np.add(1)\n")),
            "P.x: int\nP.ys: list[int]"
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\np.x += \"a\"\n")),
            vec!["+ は int と str の組み合わせに使えません"]
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\np.x = \"a\"\n")),
            vec!["型が合いません：int と str"]
        );
        let a = "class A:\n  def __init__(self):\n    self.v: list[float] = []\n";
        assert_eq!(fields(&format!("{a}A()\n")), "A.v: list[float]");
        assert_eq!(
            errs(&format!("{a}A().v = [\"s\"]\n")),
            vec!["型が合いません：list[float] と list[str]"]
        );
        let b = "class B:\n  n: int\n  def __init__(self):\n    self.n = 0\n";
        assert_eq!(fields(&format!("{b}B()\n")), "B.n: int");
    }

    #[test]
    fn class_annotations() {
        has_types(
            &format!("{P}def first(ps: list[P]) -> P:\n  return ps[0]\nq = first([P(1)])\n"),
            &["q: P"],
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\ndef f(q: P):\n  return q.x\nf(1)\n")),
            vec!["型が合いません：P と int"]
        );
        // 型注釈だけで使うクラスも、フィールドの型が決まること。
        assert_eq!(
            errs("class C:\n  x: list\nps: list[C] = []\nprint(len(ps))\n"),
            vec!["型が決まりません"]
        );
    }

    #[test]
    fn printing_and_comparing_objects() {
        let shown = |t: &str| msg::not_printable(t);
        assert_eq!(errs(&format!("{P}print(P(1))\n")), vec![shown("P")]);
        assert_eq!(errs(&format!("{P}print([P(1)])\n")), vec![shown("P")]);
        assert_eq!(errs(&format!("{P}s = str(P(1))\n")), vec![shown("P")]);
        assert_eq!(errs(&format!("{P}s = f\"{{P(1)}}\"\n")), vec![shown("P")]);
        assert_eq!(errs(&format!("{P}print(*[P(1)])\n")), vec![shown("P")]);
        assert_eq!(
            errs(&format!("{P}print(list(map(str, [P(1)])))\n")),
            vec![shown("P")]
        );
        let (_, _, _, ds) = run(&format!("{P}print(P(1))\n"));
        assert_eq!(ds[0].help.as_deref(), Some(msg::printable_help().as_str()));
        let (_, _, _, ds) = run(&format!("{P}print([P(1)])\n"));
        assert_eq!(ds[0].help.as_deref(), Some(msg::repr_help().as_str()));
        // __eq__ も __hash__ もないクラスは、同じオブジェクトかどうかで比べ、引く。
        assert_eq!(
            errs(&format!(
                "{P}s = {{P(1)}}\nb = P(1) == P(1)\nc = P(1) != P(1)\n"
            )),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(&format!("{P}p = P(1)\nb = p in [p]\n")),
            Vec::<String>::new()
        );
        // __lt__ のないクラスは並べられない。
        assert_eq!(
            errs(&format!("{P}b = P(1) < P(2)\n")),
            vec![msg::op_types("<", "P", Some("P"))]
        );
        assert_eq!(
            errs(&format!("{P}b = sorted([P(1)])\n")),
            vec![msg::op_types("sorted", "list[P]", None)]
        );
    }

    // ---- 比べと特殊メソッド（Task 5） ----

    const K: &str = "class K:\n  def __init__(self, v):\n    self.v = v\n  def __lt__(self, o):\n    return self.v < o.v\n";

    /// src の最初の診断のヒント。
    fn help(src: &str) -> Option<String> {
        let (_, _, _, ds) = run(src);
        ds.first().and_then(|d| d.help.clone())
    }

    #[test]
    fn comparisons_and_special_methods() {
        assert_eq!(
            errs(&format!("{K}print(K(1) < K(2), K(1) > K(2))\n")),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(&format!("{K}print(K(1) <= K(2))\n")),
            vec!["<= は K と K の組み合わせに使えません"]
        );
        assert_eq!(
            errs(&format!(
                "{K}a = [K(2)]\na.sort()\nprint(min(a).v, max(a).v)\n"
            )),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(&format!("{K}print((K(1), 1) < (K(2), 2))\n")),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(&format!("{K}print((K(1), 1) <= (K(2), 2))\n")),
            vec!["<= は tuple[K, int] と tuple[K, int] の組み合わせに使えません"]
        );
        assert_eq!(
            errs(&format!("{K}print(K(1) is K(1), 1 is 1)\n")),
            vec!["is は int と int の組み合わせに使えません"]
        );
        assert_eq!(errs(&format!("{K}d = {{K(1): 1}}\n")), Vec::<String>::new()); // 同じオブジェクトかどうかで引く
        assert_eq!(
            errs(
                "class E:\n  def __init__(self):\n    self.v = 0\n  def __eq__(self, o):\n    return self.v == o.v\ns = {E()}\n"
            ),
            vec!["E は辞書のキーや集合の要素にできません"]
        );
        assert_eq!(
            errs(
                "class E:\n  def __init__(self):\n    self.v = 0\n  def __hash__(self):\n    return \"a\"\n"
            ),
            vec!["型が合いません：int と str"]
        );
        assert_eq!(
            errs(
                "class V:\n  def __init__(self, x):\n    self.x = x\n  def __mul__(self, k):\n    return V(self.x * k)\nprint((V(2) * 3).x)\nprint((3 * V(2)).x)\n"
            ),
            vec!["* は int と V の組み合わせに使えません"]
        );
    }

    /// 辞書のキーや集合の要素にできるかは、クラスの表を作る順によらない（型注釈は表を作る途中でも読む）。
    #[test]
    fn hashability_ignores_class_order() {
        let e = "class E:\n  def __init__(self):\n    self.v = 0\n  def __eq__(self, o):\n    return True\n";
        let bad = vec!["E は辞書のキーや集合の要素にできません"];
        // 自分のメソッドの型注釈（集合を作らないので、型注釈のほかに断る所がない）。
        assert_eq!(
            errs(&format!(
                "{e}  def make(self) -> set[E]:\n    while True:\n      pass\nprint(E() in E().make())\n"
            )),
            bad
        );
        // クラスより前の def と、前のクラスのメソッドの型注釈（使わない def とメソッドの型注釈も確かめる）。
        assert_eq!(
            errs(&format!(
                "def f(s: set[E]) -> int:\n  return len(s)\n{e}print(E().v)\n"
            )),
            bad
        );
        assert_eq!(
            errs(&format!(
                "class A:\n  def __init__(self):\n    self.n = 0\n  def g(self, d: dict[E, int]) -> int:\n    return len(d)\n{e}print(A().n, E().v)\n"
            )),
            bad
        );
        // __hash__ を書いたクラスと、__eq__ を書いていないクラスは、後ろにあってもキーにできる。
        let h = "class H:\n  def __init__(self):\n    self.v = 0\n  def __eq__(self, o):\n    return True\n  def __hash__(self):\n    return 0\n";
        let q = "class Q:\n  def __init__(self):\n    self.v = 0\n";
        assert_eq!(
            errs(&format!(
                "def f(s: set[H], t: set[Q]) -> int:\n  return len(s) + len(t)\n{h}{q}print(f(set(), set()))\n"
            )),
            Vec::<String>::new()
        );
    }

    #[test]
    fn comparison_hints() {
        let lt = Some(msg::class_lt_help());
        assert_eq!(help(&format!("{K}print(K(1) <= K(2))\n")), lt);
        assert_eq!(help(&format!("{K}print(K(1) >= K(2))\n")), lt);
        assert_eq!(help(&format!("{K}print([K(1)] >= [K(2)])\n")), lt);
        assert_eq!(help(&format!("{P}print(P(1) > P(2))\n")), lt);
        assert_eq!(help(&format!("{P}print((P(1), 1) < (P(2), 1))\n")), lt);
        assert_eq!(help(&format!("{P}a = [P(1)]\na.sort()\n")), lt);
        assert_eq!(help(&format!("{P}print(sorted([P(1)]))\n")), lt);
        assert_eq!(help(&format!("{P}print(min([P(1)]).x)\n")), lt);
        assert_eq!(help(&format!("{P}print(max(P(1), P(2)).x)\n")), lt);
        assert_eq!(help(&format!("{P}a = [P(1)]\na.sort(key=p => p)\n")), lt);
        assert_eq!(help(&format!("{P}print(min([1], key=v => P(v)))\n")), lt);
        // クラスに関わらない誤りには付けない。
        assert_eq!(help("print(sorted([{1}]))\n"), None);
        assert_eq!(help(&format!("{K}print(K(1) < 1)\n")), None);
        let is = Some(msg::is_help());
        assert_eq!(help(&format!("{K}print(K(1) is 1)\n")), is);
        assert_eq!(
            errs(&format!("{K}{P}print(K(1) is P(1), K(1) is not K(2))\n")),
            vec![msg::op_types("is", "K", Some("P"))]
        );
        let hash = Some(msg::class_hash_help());
        let e = "class E:\n  def __init__(self):\n    self.v = 0\n  def __eq__(self, o):\n    return True\n";
        assert_eq!(help(&format!("{e}d = {{(E(), 1): 2}}\n")), hash);
        assert_eq!(help(&format!("{e}s: set[E] = set()\n")), hash);
        assert_eq!(
            errs(&format!("{e}d = {{(E(), 1): 2}}\n")),
            vec![msg::unhashable("tuple[E, int]")]
        );
        // __eq__ と __hash__ があれば引ける。
        assert_eq!(
            errs(&format!(
                "{e}  def __hash__(self):\n    return 1\ns = {{E()}}\n"
            )),
            Vec::<String>::new()
        );
    }

    #[test]
    fn special_method_types() {
        // other はそのクラス、戻り値は bool・int・str（判断5）。
        let k = "class K:\n  def __init__(self):\n    self.v = 0\n";
        assert_eq!(
            errs(&format!(
                "{k}  def __eq__(self, o: int):\n    return True\n"
            )),
            vec!["型が合いません：K と int"]
        );
        assert_eq!(
            errs(&format!("{k}  def __lt__(self, o) -> int:\n    return 1\n")),
            vec!["型が合いません：bool と int"]
        );
        assert_eq!(
            errs(&format!("{k}  def __eq__(self, o):\n    return 1\n")),
            vec!["型が合いません：bool と int"]
        );
        assert_eq!(
            errs(&format!("{k}  def __str__(self):\n    return 1\n")),
            vec!["型が合いません：str と int"]
        );
        assert_eq!(
            errs(&format!("{k}  def __repr__(self):\n    return 1\n")),
            vec!["型が合いません：str と int"]
        );
        // __eq__ の other のフィールドは、そのクラスのフィールド。
        assert_eq!(
            errs(&format!(
                "{k}  def __eq__(self, o):\n    return self.v == o.w\nprint(K() == K())\n"
            )),
            vec![msg::no_attribute("K", "w")]
        );
        // 演算のメソッドの other と戻り値は、呼び出しで決まる。
        has_types(
            &format!(
                "{k}  def __add__(self, o):\n    return self.v + o\n  def __sub__(self, o):\n    return K()\na = K() + 1.5\nb = K() - K()\n"
            ),
            &["a: float", "b: K"],
        );
        assert_eq!(
            errs(&format!(
                "{k}  def __add__(self, o):\n    return K()\na = K() - K()\n"
            )),
            vec![msg::op_types("-", "K", Some("K"))]
        );
        // 使う演算のメソッドの other が決まらなければ、そのクラスにする（判断9）。
        assert_eq!(
            errs(&format!(
                "{k}  def __add__(self, o):\n    return self.v + o.v\nx = K()\nprint(1 + 2, x.v)\n"
            )),
            Vec::<String>::new()
        );
        // += は同じメソッドを呼んで入れ直す。
        has_types(
            &format!("{k}  def __mul__(self, n):\n    return K()\nx = K()\nx *= 3\n"),
            &["x: K"],
        );
        assert_eq!(
            errs(&format!(
                "{k}  def __mul__(self, n):\n    return 1\nx = K()\nx *= 3\n"
            )),
            vec!["x は K の変数なので、int は入れられません"]
        );
    }

    #[test]
    fn comparisons_in_checked() {
        use crate::sema::checked::{CmpImpl, OpImpl};
        let src = format!(
            "{K}  def __eq__(self, o):\n    return True\n  def __add__(self, o):\n    return o\na = K(1)\nb = a == a\nc = a > a\nd = a is a\ne = a + a\n"
        );
        let c = checked(&src);
        let ops: Vec<&OpImpl> = c.main.ops.values().collect();
        for want in [CmpImpl::Object, CmpImpl::Is] {
            assert!(
                ops.contains(&&OpImpl::Compare(vec![want])),
                "{want:?} がない：{ops:?}"
            );
        }
        let add = c.classes[0]
            .specials
            .iter()
            .find(|(n, _)| n == "__add__")
            .map(|(_, f)| *f)
            .expect("__add__ を使う");
        assert!(ops.contains(&&OpImpl::ClassBinary { func: add }));
    }

    // ---- dataclass と表示（Task 6） ----

    const S: &str = "@dataclass\nclass S:\n  total: int\n  size: int = 1\n";
    const R: &str =
        "class R:\n  def __init__(self):\n    self.v = 1\n  def __str__(self):\n    return \"r\"\n";

    #[test]
    fn dataclasses_and_printing() {
        has_types(
            &format!("{S}a = S(3)\nb = S(size=2, total=1)\nc = a == b\n"),
            &["a: S", "b: S", "c: bool"],
        );
        assert_eq!(
            errs(&format!("{S}S()\n")),
            vec!["S の引数の数が合いません（1 個のところに 0 個）"]
        ); // 計画1の def と同じ数え方
        assert_eq!(
            errs(&format!("{S}S(1, 2, 3)\n")),
            vec!["S の引数の数が合いません（2 個のところに 3 個）"]
        );
        assert_eq!(
            errs(&format!("{S}d = {{S(1): 0}}\n")),
            vec!["S は辞書のキーや集合の要素にできません"]
        );
        assert_eq!(
            errs("@dataclass\nclass T:\n  a: int = 0\n  b: int\n"),
            vec![msg::dataclass_default_order("b")]
        );
        assert_eq!(
            errs("@dataclass\nclass T:\n  a: list[int] = []\n"),
            vec![msg::default_not_const()]
        );
        assert_eq!(
            errs(&format!(
                "{S}print(S(1), [S(2)], (S(3), 1), f\"{{S(4)}}\")\n"
            )),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(&format!("{R}print(R(), str(R()), f\"{{R()}}\")\n")),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(&format!("{R}print([R()])\n")),
            vec!["R は表示できません"]
        );
        assert_eq!(
            errs("class N:\n  def __init__(self):\n    self.v = 1\nprint(N())\n"),
            vec!["N は表示できません"]
        );
        assert_eq!(
            errs(&format!("{R}@dataclass\nclass W:\n  r: R\nprint(W(R()))\n")),
            vec!["R は表示できません"]
        );
        assert_eq!(
            errs(&format!("{S}print(f\"{{S(1):>5}}\")\n")),
            vec![msg::bad_format_spec(">5", "S")]
        );
    }

    #[test]
    fn dataclass_construction() {
        assert_eq!(
            errs(&format!("{S}S(1, tot=2)\n")),
            vec!["S に tot という引数はありません"]
        );
        assert_eq!(
            errs(&format!("{S}S(\"a\")\n")),
            vec!["型が合いません：int と str"]
        );
        // 引数の中の作る呼び出しも検査する（型が決まりませんを重ねない）。
        let q = "class Q:\n  def __init__(self, v):\n    self.v = v\n";
        assert_eq!(
            errs(&format!("{q}{S}S(Q(1))\n")),
            vec!["型が合いません：int と Q"]
        );
        assert_eq!(
            errs(&format!(
                "{q}@dataclass\nclass D:\n  q: Q\nd = D(Q(1))\nprint(d.q.v)\n"
            )),
            Vec::<String>::new()
        );
        // 既定値は型注釈と同じ型の定数（def の既定値と同じ）。
        assert_eq!(
            errs("@dataclass\nclass T:\n  a: float = 1\n"),
            vec!["型が合いません：float と int"]
        );
        has_types(
            "@dataclass\nclass T:\n  a: tuple[int, str] = (1, \"x\")\n  b: bool = False\nt = T()\n",
            &["t: T"],
        );
        // @dataclass のないフィールドだけのクラスも dataclass（判断3）。
        assert_eq!(
            errs("class T:\n  a: int = 0\n  b: int\n  c: int\n"),
            vec![
                msg::dataclass_default_order("b"),
                msg::dataclass_default_order("c")
            ]
        );
        has_types(
            "class T:\n  a: int\n  b: str = \"\"\nt = T(1)\nu = T(b=\"x\", a=2)\n",
            &["t: T", "u: T"],
        );
        // フィールドのない dataclass。
        has_types(
            "@dataclass\nclass E:\n  pass\ne = E()\nb = e == E()\n",
            &["e: E", "b: bool"],
        );
        // 同じフィールドの型注釈は何度書いてもよいが、型はどれとも合うこと（既定値は最後に書いた値）。
        assert_eq!(
            errs("@dataclass\nclass T:\n  a: int = 1\n  a: str\n"),
            vec!["型が合いません：int と str"]
        );
        assert_eq!(
            errs("@dataclass\nclass T:\n  a: list[int] = []\n  a: list[int] = []\n  b: int = 0\n"),
            vec![msg::default_not_const(), msg::default_not_const()]
        );
        // 最後でない値も定数だけ（Python はクラスを作るときに評価するので、止まったり入力を読んだりしうる）。
        assert_eq!(
            errs("@dataclass\nclass T:\n  a: int = 1 // 0\n  a: int = 3\nprint(T())\n"),
            vec![msg::default_not_const()]
        );
        assert_eq!(
            errs("class T:\n  a: int = int(input())\n  a: int = 3\nprint(T())\n"),
            vec![msg::default_not_const()]
        );
        assert_eq!(
            errs("@dataclass\nclass T:\n  a: int = \"x\"\n  a: int = 3\n"),
            vec!["型が合いません：int と str"]
        );
    }

    #[test]
    fn dataclass_equality_and_hashing() {
        // __hash__ を書いた dataclass だけを、辞書のキーや集合の要素にできる。
        let h = "@dataclass\nclass H:\n  a: int\n  def __hash__(self):\n    return self.a\n";
        assert_eq!(
            errs(&format!("{h}d = {{H(1): 0}}\nprint(H(1) in d, {{H(2)}})\n")),
            Vec::<String>::new()
        );
        let (_, _, _, ds) = run(&format!("{S}s = {{S(1)}}\n"));
        assert_eq!(ds[0].help.as_deref(), Some(msg::class_hash_help().as_str()));
        // @dataclass のないフィールドだけのクラスも同じ（判断3）。
        assert_eq!(
            errs("class T:\n  a: int\ns = {T(1)}\n"),
            vec!["T は辞書のキーや集合の要素にできません"]
        );
        // __eq__ を書いた dataclass は、その __eq__ を使う。
        let c = checked(&format!(
            "{S}  def __eq__(self, o):\n    return True\nprint(S(1) == S(2), S(1) in [S(2)])\n"
        ));
        assert!(c.classes[0].specials.iter().any(|(n, _)| n == "__eq__"));
    }

    #[test]
    fn printing_rules() {
        let help = |src: &str| run(src).3.first().and_then(|d| d.help.clone());
        let e = "class E:\n  def __init__(self):\n    self.v = 1\n  def __repr__(self):\n    return \"e\"\n";
        let n = "class N:\n  def __init__(self):\n    self.v = 1\n";
        // __repr__ だけのクラスは、どこでも表示できる。
        assert_eq!(
            errs(&format!(
                "{e}print(E(), [E()], (E(), 1), {{1: E()}}, str(E()), f\"{{E()}}\")\n"
            )),
            Vec::<String>::new()
        );
        // print(*a) の要素は、表示の位置。
        assert_eq!(errs(&format!("{R}print(*[R()])\n")), Vec::<String>::new());
        assert_eq!(
            errs(&format!("{n}print(*[N()])\n")),
            vec![msg::not_printable("N")]
        );
        assert_eq!(
            help(&format!("{n}print(*[N()])\n")),
            Some(msg::printable_help())
        );
        // リストやタプルや辞書の中は repr。ヒントは repr_help。
        assert_eq!(help(&format!("{R}print([R()])\n")), Some(msg::repr_help()));
        assert_eq!(
            errs(&format!("{R}print({{1: (R(), 2)}})\n")),
            vec![msg::not_printable("R")]
        );
        // dataclass のフィールドも repr。__repr__ を書いた dataclass はフィールドを見ない。
        let w = format!("{R}@dataclass\nclass W:\n  r: R\n");
        assert_eq!(help(&format!("{w}print(W(R()))\n")), Some(msg::repr_help()));
        assert_eq!(
            errs(&format!(
                "{w}  def __repr__(self):\n    return \"w\"\nprint(W(R()), [W(R())])\n"
            )),
            Vec::<String>::new()
        );
        // __str__ だけを書いた dataclass は、表示の位置では __str__、リストの中ではフィールドを repr で表示する。
        let v =
            format!("{R}@dataclass\nclass V:\n  r: R\n  def __str__(self):\n    return \"v\"\n");
        assert_eq!(errs(&format!("{v}print(V(R()))\n")), Vec::<String>::new());
        assert_eq!(
            errs(&format!("{v}print([V(R())])\n")),
            vec![msg::not_printable("R")]
        );
        // 自分を含む dataclass も、検査は終わる。
        assert_eq!(
            errs("@dataclass\nclass L:\n  v: int\n  xs: list[L]\nprint(L(1, []))\n"),
            Vec::<String>::new()
        );
        // 1つの表示の位置には、診断を1つだけ出す。
        assert_eq!(
            errs(&format!("{n}{R}print((N(), [R()]))\n")),
            vec![msg::not_printable("N")]
        );
        // map(str, a) の要素は、表示の位置。
        assert_eq!(
            errs(&format!("{R}print(list(map(str, [R()])))\n")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn bad_methods_stay_quiet() {
        // self のないメソッドは名前解決が断る。呼び出しには診断を重ねない。
        let ds = errs(
            "class S:\n  def __init__(self):\n    self.v = 1\n  def m():\n    return 1\ns = S()\ns.m()\n",
        );
        assert_eq!(ds.len(), 1, "{ds:?}");
    }

    #[test]
    fn fields_outside_init_stay_quiet() {
        // __init__ の外で作るフィールドは、名前解決が field_outside_init を出す。そのフィールドの読み書きと
        // 呼び出しには、診断を重ねない（1つの誤りに診断は1つ）。
        let ds = errs(
            "class A:\n  def __init__(self):\n    self.x = 1\n  def g(self):\n    self.y = 2\n    self.y += 1\n    return self.y\na = A()\nprint(a.g(), a.y)\na.y = 5\na.y()\n",
        );
        assert_eq!(ds, vec![msg::field_outside_init("y")]);
        // ほかのクラスの同じ名前は、そのまま誤りにする。
        let ds = errs(
            "class A:\n  def __init__(self):\n    self.x = 1\n  def g(self):\n    self.y = 2\nclass B:\n  def __init__(self):\n    self.x = 1\nprint(B().y)\n",
        );
        assert_eq!(
            ds,
            vec![msg::field_outside_init("y"), msg::no_attribute("B", "y")]
        );
    }

    #[test]
    fn methods_in_checked() {
        let c = checked(&format!("{P}p = P(1)\nprint(p.add(2))\n"));
        let k = &c.classes[0];
        // P はフィールドに代入しないので、値の構造体にする（判断13。sema/value_class.rs）。
        assert!(k.used && !k.dataclass && k.value);
        assert_eq!(k.init, Some(0));
        assert_eq!(
            c.functions.iter().map(|f| f.class).collect::<Vec<_>>(),
            vec![Some(0), Some(0)]
        );
        // 使わないクラスは used が false で、フィールドを持たない。
        let c = checked(&format!("{P}print(1)\n"));
        assert!(!c.classes[0].used && c.classes[0].fields.is_empty());
        assert!(c.functions.is_empty());
    }
}
