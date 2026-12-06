//! クラスの名前解決（設計者の判断2〜5、15、16）。
//!
//! モジュール直下の class 文は、書けない形（継承、クラス変数、書けないデコレータと特殊メソッドなど）を
//! 確かめ、メソッドの本体をモジュール直下の def と同じく後でたどる（`class_stmt`）。メソッドは名前として
//! 見えない（メソッドの中の `find(x)` はモジュールの `find` を指す。Python と同じ）。モジュール直下に
//! ないクラスは、まだ書けない。
//!
//! すべての本体をたどった後で、`__init__` で代入するフィールドを集め、メソッドの最初の引数（self）への
//! 代入、`__init__` の外でのフィールドの作成、`__init__` の文の並び（判断4。`InitFlow`）を確かめる
//! （`class_checks`）。self は名前ではなく、最初の引数の変数（`Resolution::refs`）で見分ける。

use std::collections::HashSet;

use super::{ClassRes, FieldRes, Owner, Ref, Resolution, Resolver, Temp, VarId, target_names};
use crate::diag::Diagnostic;
use crate::msg;
use crate::source::Span;
use crate::syntax::ast::*;

/// 書ける特殊メソッドと、self を含めた引数の数（`__init__` は数を決めない）。
const SPECIALS: &[(&str, Option<usize>)] = &[
    ("__init__", None),
    ("__eq__", Some(2)),
    ("__hash__", Some(1)),
    ("__lt__", Some(2)),
    ("__str__", Some(1)),
    ("__repr__", Some(1)),
    ("__add__", Some(2)),
    ("__sub__", Some(2)),
    ("__mul__", Some(2)),
];

/// すべての本体をたどった後で確かめるクラス（`class_checks`）。
pub(super) struct PendingClass<'a> {
    /// `Resolution::classes` の番号。
    index: usize,
    /// self の検査をするメソッド（書けないデコレータがなく、引数があり、同じ名前の2つ目でないもの）。
    methods: Vec<&'a FuncDef>,
    /// 最初の `__init__`（self の検査をするものなら）。
    init: Option<&'a FuncDef>,
    /// `__init__` の文の並びを確かめるか（@dataclass を付けていない）。
    check_init: bool,
    /// `__init__` の前から値が入っているとみなすフィールド（クラス変数として診断を出した、値のある型注釈）。
    preset: HashSet<String>,
    /// クラス変数として診断を出した名前。`self.x` に代入しても field_outside_init を出さない。
    quiet: HashSet<String>,
}

impl<'a> Resolver<'a> {
    /// class 文。モジュール直下でなければ、まだ書けない（名前は以降何も言わない名前にする）。
    pub(super) fn class_stmt(&mut self, s: &'a Stmt, c: &'a ClassDef) {
        let name = &c.name.name;
        if self.cx.owner != Owner::Module || self.cx.scopes.len() > 1 {
            self.error(msg::unsupported("ここでの class"), c.name.span);
            if self.cx.owner != Owner::Module || !self.class_names.contains_key(name) {
                self.cx.poison.insert(name.clone());
            }
            return;
        }
        let index = self.res.classes.len();
        self.res.refs.insert(c.name.id, Ref::Class(s.id));
        let decorated = self.class_decorators(c);
        self.class_bases(c);
        self.private_names(c);
        let has_init = c
            .body
            .stmts
            .iter()
            .any(|b| matches!(&b.kind, StmtKind::Def(f) if f.name.name == "__init__"));
        let mut class = ClassRes {
            stmt: s.id,
            name: name.clone(),
            dataclass: false,
            fields: Vec::new(),
            methods: Vec::new(),
            outside_fields: Vec::new(),
        };
        let mut pending = PendingClass {
            index,
            methods: Vec::new(),
            init: None,
            check_init: !decorated,
            preset: HashSet::new(),
            quiet: HashSet::new(),
        };
        for b in &c.body.stmts {
            match &b.kind {
                StmtKind::Def(f) => self.method(b, f, &mut class, &mut pending),
                StmtKind::AnnAssign { target, value, .. } => {
                    let ExprKind::Name(field) = &target.kind else {
                        self.error(msg::unsupported("クラスの直下のこの文"), b.span);
                        continue;
                    };
                    if let Some(v) = value {
                        // dataclass の既定値。モジュールのコードとして読む。
                        self.expr(v);
                        if has_init && !decorated {
                            let d = Diagnostic::error(msg::unsupported("クラス変数"), target.span)
                                .help(msg::field_in_init_help(field));
                            self.diags.push(d);
                            pending.preset.insert(field.clone());
                        }
                    }
                    if !class.fields.iter().any(|f| &f.name == field) {
                        class.fields.push(FieldRes {
                            name: field.clone(),
                            ann: Some(b.id),
                            span: target.span,
                        });
                    }
                }
                StmtKind::Assign { targets, .. } if targets.iter().all(names_only) => {
                    let mut names = Vec::new();
                    for t in targets {
                        target_names(t, &mut names);
                    }
                    pending.quiet.extend(names.into_iter().map(|(n, _)| n));
                    self.error(msg::unsupported("クラス変数"), targets[0].span);
                }
                StmtKind::Expr(Expr {
                    kind: ExprKind::Str(_),
                    ..
                })
                | StmtKind::Pass
                | StmtKind::Error => {}
                StmtKind::Class(inner) => {
                    self.error(msg::unsupported("ここでの class"), inner.name.span)
                }
                _ => self.error(msg::unsupported("クラスの直下のこの文"), b.span),
            }
        }
        class.dataclass = decorated || (!has_init && !class.fields.is_empty());
        self.res.classes.push(class);
        self.pending_classes.push(pending);
    }

    /// クラスのデコレータ。@dataclass（`dataclass` か `dataclasses.dataclass`、引数のない呼び出しも）を
    /// 付けたなら true。書けないデコレータは、最初の1つに診断を出す。デコレータの式は名前解決しない。
    fn class_decorators(&mut self, c: &ClassDef) -> bool {
        let mut decorated = false;
        let mut reported = false;
        for d in &c.decorators {
            let (target, args) = match &d.kind {
                ExprKind::Call { func, args } => (&**func, args.as_slice()),
                _ => (d, &[][..]),
            };
            let what = if !is_dataclass(target) {
                Some("デコレータ")
            } else if !args.is_empty() {
                Some("引数のある @dataclass")
            } else {
                None
            };
            decorated |= is_dataclass(target);
            if let (Some(what), false) = (what, reported) {
                self.error(msg::unsupported(what), d.span);
                reported = true;
            }
        }
        decorated
    }

    /// クラスの本体（メソッドの中の入れ子の def・無名関数・内包表記も）の、`__x` の形の名前（`__` で
    /// 始まり `__` で終わらない）。Python はクラスの中でこの名前を `_A__x` に変える（名前、属性、
    /// メソッド、引数、名前つき引数）ので、まだ書けない。名前ごとに1つ、最初の位置に出す。
    fn private_names(&mut self, c: &ClassDef) {
        let mut found: Vec<(String, Span)> = Vec::new();
        private_in_stmts(&c.body.stmts, &mut |name, at| {
            if is_private(name) {
                found.push((name.to_string(), at));
            }
        });
        found.sort_by_key(|(_, at)| at.start);
        let mut seen = HashSet::new();
        for (name, at) in found {
            if seen.insert(name) {
                self.error(msg::unsupported("__ で始まる名前"), at);
            }
        }
    }

    /// 基底は `object` だけを書ける（`class A(object)`）。基底の式は名前解決しない。
    fn class_bases(&mut self, c: &ClassDef) {
        let other = c
            .bases
            .iter()
            .flatten()
            .find(|b| !matches!(&b.kind, ExprKind::Name(n) if n == "object"));
        if let Some(b) = other {
            self.error(msg::unsupported("継承"), b.span);
        }
    }

    /// クラスの直下の def。形を確かめ、既定値をモジュールのコードとして読み、本体は後でたどる。
    fn method(
        &mut self,
        s: &'a Stmt,
        f: &'a FuncDef,
        class: &mut ClassRes,
        pending: &mut PendingClass<'a>,
    ) {
        let name = &f.name.name;
        let first = !class.methods.iter().any(|(n, _)| n == name);
        if !first {
            self.error(msg::redefined_func(name), f.name.span);
        }
        if first && name == "__init__" && !pending.check_init {
            self.error(msg::unsupported("__init__ のある @dataclass"), f.name.span);
        }
        let checked = self.method_shape(f);
        for p in &f.params {
            if let Some(d) = &p.default {
                self.expr(d);
            }
        }
        self.pending_defs.push((s.id, f));
        self.res.method_class.insert(s.id, pending.index);
        class.methods.push((name.clone(), s.id));
        if checked && first {
            pending.methods.push(f);
            if name == "__init__" {
                pending.init = Some(f);
            }
        }
    }

    /// メソッドのデコレータ、名前、引数の数を確かめる。self の検査をするメソッド（書けないデコレータが
    /// なく、引数がある）なら true。書けないデコレータのあるメソッドは、ほかを確かめない。
    fn method_shape(&mut self, f: &FuncDef) -> bool {
        if let Some(d) = f.decorators.first() {
            let what = match &d.kind {
                ExprKind::Name(n)
                    if matches!(n.as_str(), "staticmethod" | "classmethod" | "property") =>
                {
                    format!("@{n}")
                }
                _ => "デコレータ".to_string(),
            };
            self.error(msg::unsupported(&what), d.span);
            return false;
        }
        let name = &f.name.name;
        let special = SPECIALS.iter().find(|(n, _)| n == name);
        if special.is_none() && is_dunder(name) {
            self.error(msg::unsupported(name), f.name.span);
            return !f.params.is_empty();
        }
        if f.params.is_empty() {
            self.error(msg::method_without_self(name), f.name.span);
            return false;
        }
        if let Some(&(_, Some(n))) = special
            && f.params.len() != n
        {
            self.error(msg::special_arity(name, n), f.name.span);
        }
        true
    }

    /// すべての本体をたどった後で、クラスごとに `__init__` のフィールドを集め、self の使い方を確かめる。
    pub(super) fn class_checks(&mut self) {
        for p in std::mem::take(&mut self.pending_classes) {
            let fields = init_fields(&self.res, &p);
            self.res.classes[p.index].fields = fields;
            let (diags, outside) = check_class(&self.res, &p);
            self.diags.extend(diags);
            self.res.classes[p.index].outside_fields = outside;
        }
    }
}

/// `@dataclass` の名前（`dataclass` か `dataclasses.dataclass`）か。
fn is_dataclass(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Name(n) => n == "dataclass",
        ExprKind::Attribute(base, attr) => {
            attr.name == "dataclass"
                && matches!(&base.kind, ExprKind::Name(m) if m == "dataclasses")
        }
        _ => false,
    }
}

/// `__名前__` の形の名前か。
fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// Python がクラスの中で名前を変える `__x` の形（`__` で始まり、`__` で終わらない）か。
fn is_private(name: &str) -> bool {
    name.starts_with("__") && !name.ends_with("__")
}

/// 文の並びの中の名前（名前の式、属性の名前、無名関数の引数、名前つき引数、def の名前と引数、
/// global・nonlocal・`input:` の名前）を f に渡す。if・while・for の本体と def の中（デコレータ、既定値、
/// 本体）にも入る。class の中と、import のモジュールの名前と、型注釈は見ない。
fn private_in_stmts(ss: &[Stmt], f: &mut dyn FnMut(&str, Span)) {
    each_stmt_expr_in(ss, &mut |e| private_in_expr(e, f));
    let mut stmts = Vec::new();
    flat_stmts(ss, &mut stmts);
    for s in stmts {
        match &s.kind {
            StmtKind::Def(d) => {
                f(&d.name.name, d.name.span);
                for e in &d.decorators {
                    private_in_expr(e, f);
                }
                for p in &d.params {
                    f(&p.name.name, p.name.span);
                    if let Some(e) = &p.default {
                        private_in_expr(e, f);
                    }
                }
                private_in_stmts(&d.body.stmts, f);
            }
            StmtKind::Global(names) | StmtKind::Nonlocal(names) => {
                for n in names {
                    f(&n.name, n.span);
                }
            }
            StmtKind::Input(decls) => {
                for n in decls.iter().flat_map(|d| &d.names) {
                    f(&n.name, n.span);
                }
            }
            _ => {}
        }
    }
}

/// 式の中の名前（名前の式、属性の名前、無名関数の引数、名前つき引数）を f に渡す。
fn private_in_expr(e: &Expr, f: &mut dyn FnMut(&str, Span)) {
    each_expr(e, &mut |x| match &x.kind {
        ExprKind::Name(n) => f(n, x.span),
        ExprKind::Attribute(_, a) => f(&a.name, a.span),
        ExprKind::Lambda { params, .. } => {
            for p in params {
                f(&p.name, p.span);
            }
        }
        ExprKind::Call { args, .. } => {
            for a in args {
                if let Arg::Keyword(k, _) = a {
                    f(&k.name, k.span);
                }
            }
        }
        _ => {}
    });
}

/// 代入先が名前だけ（名前のタプル・リストと `*` も）か。
fn names_only(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Name(_) => true,
        ExprKind::Tuple(xs) | ExprKind::List(xs) => xs.iter().all(names_only),
        ExprKind::Starred(x) => names_only(x),
        _ => false,
    }
}

/// メソッドの最初の引数の変数。
fn receiver(res: &Resolution, f: &FuncDef) -> Option<Temp> {
    match res.refs.get(&f.params.first()?.name.id) {
        Some(&Ref::Var(VarId(t))) => Some(t),
        _ => None,
    }
}

/// e が変数 t を指す名前か。
fn is_var(res: &Resolution, e: &Expr, t: Temp) -> bool {
    matches!(e.kind, ExprKind::Name(_)) && res.refs.get(&e.id) == Some(&Ref::Var(VarId(t)))
}

/// e が `self.x`（self は変数 t）なら x。
fn self_attr<'e>(res: &Resolution, e: &'e Expr, t: Temp) -> Option<&'e Ident> {
    match &e.kind {
        ExprKind::Attribute(base, x) if is_var(res, base, t) => Some(x),
        _ => None,
    }
}

/// 文の並びの文を、if・while・for の本体の中も、出現順に out に足す。def と class の中には入らない。
fn flat_stmts<'s>(ss: &'s [Stmt], out: &mut Vec<&'s Stmt>) {
    for s in ss {
        out.push(s);
        match &s.kind {
            StmtKind::If { branches, orelse } => {
                for (_, b) in branches {
                    flat_stmts(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    flat_stmts(&b.stmts, out);
                }
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
                flat_stmts(&body.stmts, out)
            }
            _ => {}
        }
    }
}

/// メソッドの本体の中の入れ子の def（深いものも）の文。
fn nested_def_stmts(f: &FuncDef) -> Vec<&Stmt> {
    let mut out = Vec::new();
    each_def_in(&f.body.stmts, &mut |_, d| {
        flat_stmts(&d.body.stmts, &mut out)
    });
    out
}

/// 文が値を入れる代入先（`=` と `+=` などの左辺、値のある型注釈、for の変数）を、タプル・リスト・`*` の
/// 中まで分けて f に渡す。
fn assigned_leaves(s: &Stmt, f: &mut dyn FnMut(&Expr)) {
    fn leaves(e: &Expr, f: &mut dyn FnMut(&Expr)) {
        match &e.kind {
            ExprKind::Tuple(xs) | ExprKind::List(xs) => xs.iter().for_each(|x| leaves(x, f)),
            ExprKind::Starred(x) => leaves(x, f),
            _ => f(e),
        }
    }
    match &s.kind {
        StmtKind::Assign { targets, .. } => targets.iter().for_each(|t| leaves(t, f)),
        StmtKind::AugAssign { target, .. }
        | StmtKind::For { target, .. }
        | StmtKind::AnnAssign {
            target,
            value: Some(_),
            ..
        } => leaves(target, f),
        _ => {}
    }
}

/// クラスの直下の注釈のフィールドに、`__init__` の本体（if・while・for の中も。入れ子の def は除く）で
/// 初めて代入するフィールドを、代入した順に足す。
fn init_fields(res: &Resolution, p: &PendingClass) -> Vec<FieldRes> {
    let mut fields = res.classes[p.index].fields.clone();
    let Some((init, t)) = p.init.and_then(|f| Some((f, receiver(res, f)?))) else {
        return fields;
    };
    let mut stmts = Vec::new();
    flat_stmts(&init.body.stmts, &mut stmts);
    for s in stmts {
        assigned_leaves(s, &mut |e| {
            if let Some(x) = self_attr(res, e, t)
                && !fields.iter().any(|f| f.name == x.name)
            {
                fields.push(FieldRes {
                    name: x.name.clone(),
                    ann: None,
                    span: x.span,
                });
            }
        });
    }
    fields
}

/// メソッドと同じ名前のフィールド、self への代入、`__init__` の外で作るフィールド、`__init__` の文の
/// 並び（`InitFlow`）を確かめる。返すのは、診断と、field_outside_init を出した名前。
fn check_class(res: &Resolution, p: &PendingClass) -> (Vec<Diagnostic>, Vec<String>) {
    let class = &res.classes[p.index];
    let fields: Vec<&str> = class.fields.iter().map(|f| f.name.as_str()).collect();
    let methods: HashSet<&str> = class.methods.iter().map(|(n, _)| n.as_str()).collect();
    let mut diags = Vec::new();
    for f in &class.fields {
        if methods.contains(f.name.as_str()) {
            diags.push(Diagnostic::error(msg::field_method_clash(&f.name), f.span));
        }
    }
    // 診断を出した、フィールドでない名前（名前ごとに1つ）。
    let mut outside = HashSet::new();
    let mut outside_fields = Vec::new();
    for &f in &p.methods {
        let Some(t) = receiver(res, f) else { continue };
        let mut own = Vec::new();
        flat_stmts(&f.body.stmts, &mut own);
        let nested = nested_def_stmts(f);
        // self への代入。入れ子の def で nonlocal と書いて書き換えるものも、同じ変数を指す。
        for s in own.iter().chain(&nested) {
            assigned_leaves(s, &mut |e| {
                if is_var(res, e, t) {
                    diags.push(Diagnostic::error(msg::unsupported("self への代入"), e.span));
                }
            });
            if let StmtKind::Input(decls) = &s.kind {
                for n in decls.iter().flat_map(|d| &d.names) {
                    if res.refs.get(&n.id) == Some(&Ref::Var(VarId(t))) {
                        diags.push(Diagnostic::error(msg::unsupported("self への代入"), n.span));
                    }
                }
            }
        }
        // `__init__` の外で作るフィールド。`__init__` では、その中の入れ子の def だけを見る。
        let is_init = p.init.is_some_and(|i| std::ptr::eq(i, f));
        let outer: &[&Stmt] = if is_init { &[] } else { &own };
        for s in outer.iter().chain(&nested) {
            assigned_leaves(s, &mut |e| {
                if let Some(x) = self_attr(res, e, t)
                    && !fields.contains(&x.name.as_str())
                    && !p.quiet.contains(&x.name)
                    && outside.insert(x.name.clone())
                {
                    let m = if methods.contains(x.name.as_str()) {
                        msg::field_method_clash(&x.name)
                    } else {
                        outside_fields.push(x.name.clone());
                        msg::field_outside_init(&x.name)
                    };
                    diags.push(Diagnostic::error(m, e.span));
                }
            });
        }
    }
    if p.check_init
        && let Some(init) = p.init
        && let Some(t) = receiver(res, init)
    {
        let mut flow = InitFlow {
            res,
            recv: t,
            fields: &fields,
            methods: &methods,
            diags: Vec::new(),
            read_reported: HashSet::new(),
            unset_reported: HashSet::new(),
            self_reported: false,
        };
        let set: Vec<bool> = fields.iter().map(|f| p.preset.contains(*f)).collect();
        if let Some(end) = flow.block(&init.body.stmts, set) {
            flow.unset_at(&end, init.name.span);
        }
        diags.append(&mut flow.diags);
    }
    (diags, outside_fields)
}

/// `__init__` の検査（判断4）。型を使わず、文の並びをたどって、値の入ったフィールドの集まり（`fields`
/// の番号ごとに入ったか）を持つ。
/// - if の後は、最後まで進むすべての枝（else がなければ空の枝も）の共通部分。return・break・continue で
///   抜ける枝は数えない。
/// - for・while の本体で入れたものは、ループの後には数えない（本体の中では、入れた後に読んでよい）。
/// - 代入文は右辺を見てから左辺を見る。`self.x += v` は読んでから入れる。
/// - 値の入っていない `self.x` を読めば field_before_set（フィールドごとに1つ）。
/// - return と本体の終わりで、値の入っていないフィールドがあれば field_unset（フィールドごとに1つ）。
/// - すべてのフィールドに値が入る前に、self を `self.x` の読み書き以外で使えば self_before_fields（最初の
///   1つ）。メソッドの呼び出し（`self.f`）、self そのもの、入れ子の def・無名関数の中の self。
///   内包表記とジェネレータ式は、その場で読むとみなし、外と同じに確かめる（`comp`）。
struct InitFlow<'r> {
    res: &'r Resolution,
    /// self の変数。
    recv: Temp,
    fields: &'r [&'r str],
    methods: &'r HashSet<&'r str>,
    diags: Vec<Diagnostic>,
    read_reported: HashSet<usize>,
    unset_reported: HashSet<usize>,
    self_reported: bool,
}

impl InitFlow<'_> {
    fn is_self(&self, e: &Expr) -> bool {
        is_var(self.res, e, self.recv)
    }

    fn field(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|f| *f == name)
    }

    fn error(&mut self, message: String, at: Span) {
        self.diags.push(Diagnostic::error(message, at));
    }

    /// 文の並び。最後まで進めば、終わりで値の入っているフィールド。return・break・continue で必ず
    /// 抜けるなら None。
    fn block(&mut self, ss: &[Stmt], mut set: Vec<bool>) -> Option<Vec<bool>> {
        for s in ss {
            set = self.stmt(s, set)?;
        }
        Some(set)
    }

    fn stmt(&mut self, s: &Stmt, mut set: Vec<bool>) -> Option<Vec<bool>> {
        match &s.kind {
            StmtKind::Expr(e) => self.expr(e, &set),
            StmtKind::Assign { targets, value } => {
                self.expr(value, &set);
                for t in targets {
                    self.target(t, &mut set);
                }
            }
            // 値のない型注釈（`self.x: int`）は値を入れない。
            StmtKind::AnnAssign { target, value, .. } => {
                if let Some(v) = value {
                    self.expr(v, &set);
                    self.target(target, &mut set);
                }
            }
            StmtKind::AugAssign { target, value, .. } => {
                if !matches!(target.kind, ExprKind::Name(_)) {
                    self.expr(target, &set);
                }
                self.expr(value, &set);
                self.mark(target, &mut set);
            }
            StmtKind::If { branches, orelse } => {
                let mut ends = Vec::new();
                for (cond, body) in branches {
                    self.expr(cond, &set);
                    ends.extend(self.block(&body.stmts, set.clone()));
                }
                match orelse {
                    Some(b) => ends.extend(self.block(&b.stmts, set.clone())),
                    None => ends.push(set.clone()),
                }
                set = ends
                    .into_iter()
                    .reduce(|a, b| a.iter().zip(&b).map(|(x, y)| *x && *y).collect())?;
            }
            StmtKind::While { cond, body } => {
                self.expr(cond, &set);
                self.block(&body.stmts, set.clone());
            }
            StmtKind::For { target, iter, body } => {
                self.expr(iter, &set);
                let mut inner = set.clone();
                self.target(target, &mut inner);
                self.block(&body.stmts, inner);
            }
            StmtKind::Return(value) => {
                // `return None` は Python と同じく書ける。
                if let Some(v) = value
                    && !matches!(v.kind, ExprKind::None)
                {
                    self.error(msg::init_return_value(), v.span);
                }
                self.unset_at(&set, s.span);
                return None;
            }
            StmtKind::Break | StmtKind::Continue => return None,
            StmtKind::Def(f) => {
                for p in &f.params {
                    if let Some(d) = &p.default {
                        self.expr(d, &set);
                    }
                }
                if let Some(at) = self.self_in_def(f) {
                    self.self_use(at, &set);
                }
            }
            StmtKind::Assert { test, msg: m } => {
                self.expr(test, &set);
                if let Some(m) = m {
                    self.expr(m, &set);
                }
            }
            StmtKind::Del(targets) => {
                for t in targets {
                    if !matches!(t.kind, ExprKind::Name(_)) {
                        self.expr(t, &set);
                    }
                }
            }
            StmtKind::Input(decls) => {
                for d in decls {
                    self.input_type(&d.ty, &set);
                }
            }
            // def の中の class は名前解決が断った。
            StmtKind::Class(_)
            | StmtKind::Global(_)
            | StmtKind::Nonlocal(_)
            | StmtKind::Import { .. }
            | StmtKind::Pass
            | StmtKind::Error => {}
        }
        Some(set)
    }

    /// 代入先。`self.x` は x に値を入れる。名前でない代入先の中（`a[i]` の a と i）は読む。
    fn target(&mut self, t: &Expr, set: &mut [bool]) {
        match &t.kind {
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                for x in xs {
                    self.target(x, set);
                }
            }
            ExprKind::Starred(x) => self.target(x, set),
            ExprKind::Name(_) => {}
            _ if self_attr(self.res, t, self.recv).is_some() => self.mark(t, set),
            _ => self.expr(t, set),
        }
    }

    /// t が `self.x` なら、x に値を入れる。
    fn mark(&self, t: &Expr, set: &mut [bool]) {
        if let Some(x) = self_attr(self.res, t, self.recv)
            && let Some(i) = self.field(&x.name)
        {
            set[i] = true;
        }
    }

    fn expr(&mut self, e: &Expr, set: &[bool]) {
        match &e.kind {
            ExprKind::Name(_) => {
                if self.is_self(e) {
                    self.self_use(e.span, set);
                }
            }
            ExprKind::Attribute(base, x) if self.is_self(base) => {
                if let Some(i) = self.field(&x.name) {
                    if !set[i] && self.read_reported.insert(i) {
                        self.error(msg::field_before_set(&x.name), e.span);
                    }
                } else if self.methods.contains(x.name.as_str()) {
                    self.self_use(e.span, set);
                }
                // フィールドでもメソッドでもない名前は、型推論が誤りにする。
            }
            ExprKind::Lambda { .. } => {
                if let Some(at) = self.first_self(e) {
                    self.self_use(at, set);
                }
            }
            ExprKind::ListComp { elt, gens }
            | ExprKind::SetComp { elt, gens }
            | ExprKind::GenExp { elt, gens } => self.comp(gens, &[&**elt], set),
            ExprKind::DictComp { key, value, gens } => self.comp(gens, &[&**key, &**value], set),
            _ => children(e, &mut |x| self.expr(x, set)),
        }
    }

    /// 内包表記とジェネレータ式。Python 3.12 からの内包表記と同じく、その場で読むとみなす（`[self.e for _ in a]`、
    /// `sum(self.a[i] for i in r)`）。`self.x` はほかの読み出しと同じく値の入ったフィールドかを確かめ、`self`
    /// そのものとメソッドだけを self を使ったことにする（value_class.rs の決まりと同じ）。後で回すジェネレータ式
    /// が、作った後に値を入れるフィールドを読むと誤りになるが、Python より狭いだけである。for の代入先は名前
    /// だけで（ほかは型推論が誤りにする）、読まない。
    fn comp(&mut self, gens: &[Comprehension], elts: &[&Expr], set: &[bool]) {
        for g in gens {
            self.expr(&g.iter, set);
            for c in &g.ifs {
                self.expr(c, set);
            }
        }
        for e in elts {
            self.expr(e, set);
        }
    }

    fn input_type(&mut self, t: &InputType, set: &[bool]) {
        match t {
            InputType::Array(elem, len) => {
                self.input_type(elem, set);
                self.expr(len, set);
            }
            InputType::Tuple(ts) => {
                for t in ts {
                    self.input_type(t, set);
                }
            }
            InputType::Int
            | InputType::Int1
            | InputType::Float
            | InputType::Str
            | InputType::Error => {}
        }
    }

    /// e の中で、いちばん前の self の位置。
    fn first_self(&self, e: &Expr) -> Option<Span> {
        let mut at: Option<Span> = None;
        each_expr(e, &mut |x| {
            if self.is_self(x) && at.is_none_or(|a| x.span.start < a.start) {
                at = Some(x.span);
            }
        });
        at
    }

    /// 入れ子の def の本体（その中の def の既定値と本体も）で、いちばん前の self の位置。
    fn self_in_def(&self, f: &FuncDef) -> Option<Span> {
        let mut at: Option<Span> = None;
        let mut note = |x: &Expr| {
            if self.is_self(x) && at.is_none_or(|a| x.span.start < a.start) {
                at = Some(x.span);
            }
        };
        each_expr_in(&f.body.stmts, &mut note);
        each_def_in(&f.body.stmts, &mut |_, d| {
            for p in &d.params {
                if let Some(v) = &p.default {
                    each_expr(v, &mut note);
                }
            }
            each_expr_in(&d.body.stmts, &mut note);
        });
        at
    }

    /// self を `self.x` の読み書き以外で使った。
    fn self_use(&mut self, at: Span, set: &[bool]) {
        if !self.self_reported && set.contains(&false) {
            self.self_reported = true;
            self.error(msg::self_before_fields(), at);
        }
    }

    /// return か本体の終わり（at）で、値の入っていないフィールド。
    fn unset_at(&mut self, set: &[bool], at: Span) {
        for (i, &done) in set.iter().enumerate() {
            if !done && self.unset_reported.insert(i) {
                let name = self.fields[i];
                self.error(msg::field_unset(name), at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{errs, run, show};
    use super::super::*;
    use crate::msg;
    use crate::syntax::parser::parse;

    /// 診断を `文言@行:列` で並べる。
    fn errs_at(src: &str) -> Vec<String> {
        let (file, _, _, ds) = run(src);
        ds.iter()
            .map(|d| {
                let (l, c) = file.line_col(d.primary_span().start as usize);
                format!("{}@{l}:{c}", d.message)
            })
            .collect()
    }

    fn ok(src: &str) {
        assert_eq!(errs(src), Vec::<String>::new(), "{src}");
    }

    #[test]
    fn class_records() {
        let src = "class P:\n  b: int\n  a: str = 'x'\n  def __init__(self, v):\n    if v:\n      self.c = 1\n    else:\n      self.c = 2\n    self.b, self.d = 3, 4\n    self.a = 'y'\n  def get(self):\n    return self.c\n@dataclass\nclass Q:\n  pass\nclass R:\n  x: int = 0\nclass S:\n  def f(self):\n    return 1\n";
        let (file, m, res, ds) = run(src);
        // a は __init__ のあるクラスの、値のある型注釈。
        assert_eq!(
            ds.iter().map(|d| d.message.clone()).collect::<Vec<_>>(),
            vec![msg::unsupported("クラス変数")]
        );
        assert_eq!(ds[0].help, Some(msg::field_in_init_help("a")));
        let StmtKind::Class(p) = &m.body[0].kind else {
            panic!()
        };
        let pos = |sp: Span| file.line_col(sp.start as usize);
        let fields: Vec<(&str, Option<NodeId>, (usize, usize))> = res.classes[0]
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.ann, pos(f.span)))
            .collect();
        assert_eq!(
            fields,
            vec![
                ("b", Some(p.body.stmts[0].id), (2, 3)),
                ("a", Some(p.body.stmts[1].id), (3, 3)),
                ("c", None, (6, 12)),
                ("d", None, (9, 18)),
            ]
        );
        let methods: Vec<(&str, NodeId)> = res.classes[0]
            .methods
            .iter()
            .map(|(n, id)| (n.as_str(), *id))
            .collect();
        assert_eq!(
            methods,
            vec![
                ("__init__", p.body.stmts[2].id),
                ("get", p.body.stmts[3].id)
            ]
        );
        let summary: Vec<(&str, NodeId, bool)> = res
            .classes
            .iter()
            .map(|c| (c.name.as_str(), c.stmt, c.dataclass))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("P", m.body[0].id, false),
                ("Q", m.body[1].id, true),
                ("R", m.body[2].id, true),
                ("S", m.body[3].id, false),
            ]
        );
        assert_eq!(res.method_class.len(), 3);
        assert_eq!(res.method_class[&p.body.stmts[3].id], 0);
        // メソッドは関数ではない。引数はメソッドの変数。
        assert!(res.funcs.is_empty());
        let get = Owner::Def(p.body.stmts[3].id);
        assert!(
            res.vars
                .iter()
                .any(|v| v.name == "self" && v.kind == VarKind::Param && v.owner == get)
        );
    }

    #[test]
    fn methods_are_not_names() {
        // メソッドの中の名前は、モジュールの名前を指す。メソッドの名前は見えない。
        let src = "def find(x):\n  return x\nclass A:\n  def find(self, x):\n    return find(x)\n";
        let s = show(src);
        assert!(s.contains("find@5:12=func"), "{s}");
        assert_eq!(
            errs("class A:\n  def f(self):\n    return g()\n  def g(self):\n    return 1\n"),
            vec!["g は定義されていません"]
        );
        // メソッドの中では、後で定義するクラスも使える。
        ok("class A:\n  def f(self):\n    return B()\nclass B:\n  pass\n");
        let s = show("class A:\n  def f(self):\n    return B()\nclass B:\n  pass\n");
        assert!(s.contains("B@3:12=class"), "{s}");
        // 基底とデコレータの式は解決しない。
        let s = show("@dataclass\nclass A(object):\n  x: int\n");
        assert!(!s.contains("dataclass@") && !s.contains("object@"), "{s}");
    }

    #[test]
    fn class_names() {
        assert_eq!(
            errs("def A():\n  pass\nclass A:\n  pass\n"),
            vec![msg::redefined_func("A")]
        );
        assert_eq!(
            errs("class A:\n  pass\ndef A():\n  pass\n"),
            vec![msg::redefined_class("A")]
        );
        assert_eq!(
            errs("class A:\n  pass\nclass A:\n  pass\n"),
            vec![msg::redefined_class("A")]
        );
        assert_eq!(
            errs("class A:\n  pass\nfor A in range(3):\n  pass\n"),
            vec![msg::redefined_class("A")]
        );
        assert_eq!(
            errs("class A:\n  pass\nA += 1\n"),
            vec![msg::redefined_class("A")]
        );
        assert_eq!(
            errs("class A:\n  pass\ndef f():\n  A = 1\n  return A\n"),
            vec![msg::redefined_class("A")]
        );
        assert_eq!(
            errs("class A:\n  pass\ndef f():\n  global A\n  A = 1\n"),
            vec![msg::redefined_class("A")]
        );
        assert_eq!(
            errs("class A:\n  pass\ndef f():\n  global A\n  def A():\n    pass\n"),
            vec![msg::redefined_class("A")]
        );
        // 入れ子の def は、同じ名前のクラスより近い。
        assert_eq!(
            errs("class A:\n  pass\ndef f():\n  def A():\n    pass\n  A = 1\n"),
            vec![msg::redefined_func("A")]
        );
        // def の本体からは、class 文より前でも使える。モジュールのコードでは使えない（無名関数の中も）。
        ok("def f():\n  return A()\nclass A:\n  pass\nf()\n");
        assert_eq!(
            errs_at("g = x => A()\nclass A:\n  pass\n"),
            vec![format!("{}@1:10", msg::used_before_def("A", 2))]
        );
        assert_eq!(
            errs("def f(a=A):\n  return a\nclass A:\n  pass\n"),
            vec![msg::used_before_def("A", 3)]
        );
        // 引数と内包表記の変数は、クラスの名前を隠す。
        ok("class A:\n  pass\ndef f(A):\n  return A\nt = [A for A in range(3)]\n");
        let s = show("class A:\n  pass\ndef f():\n  global A\n  return A()\n");
        assert!(
            s.contains("A@4:10=class") && s.contains("A@5:10=class"),
            "{s}"
        );
    }

    #[test]
    fn misplaced_classes() {
        // モジュールのブロックの中と、class の中。名前は前でも後でも何も言わない。
        assert_eq!(
            errs_at("x = A()\nif x:\n  class A:\n    pass\ny = A()\n"),
            vec![format!("{}@3:9", msg::unsupported("ここでの class"))]
        );
        assert_eq!(
            errs("class A:\n  class B:\n    pass\n"),
            vec![msg::unsupported("ここでの class")]
        );
        assert_eq!(
            errs("def f():\n  x = A()\n  class A:\n    pass\n  return A\n"),
            vec![msg::unsupported("ここでの class")]
        );
        // class A(metaclass=M) は構文解析が断り、class 文を残さない。名前解決は何も足さない。
        let file = SourceFile::new("t.pto", "class A(B, metaclass=M):\n  pass\n");
        let (m, pd) = parse(&file);
        let pd: Vec<String> = pd.into_iter().map(|d| d.message).collect();
        assert_eq!(pd, vec![msg::unsupported("継承")]);
        assert!(matches!(m.body[0].kind, StmtKind::Error));
        assert!(resolve(&m, &file).1.is_empty());
    }

    #[test]
    fn class_shapes() {
        ok("@dataclass()\nclass A:\n  x: int\n");
        ok("@dataclasses.dataclass\nclass A:\n  x: int\n");
        ok("class A:\n  '''doc'''\n  def f(self, k=0):\n    '''doc'''\n    return k\n");
        assert_eq!(
            errs_at("@cache\n@dataclass\nclass A:\n  pass\n"),
            vec![format!("{}@1:2", msg::unsupported("デコレータ"))]
        );
        assert_eq!(
            errs_at("class A(object, B):\n  pass\n"),
            vec![format!("{}@1:17", msg::unsupported("継承"))]
        );
        assert_eq!(
            errs_at("class A:\n  x, y = 1, 2\n  def f(self):\n    self.x = 3\n"),
            vec![format!("{}@2:3", msg::unsupported("クラス変数"))]
        );
        let this = msg::unsupported("クラスの直下のこの文");
        assert_eq!(
            errs_at("class A:\n  print(1)\n  a[0]: int\n  if True:\n    pass\n"),
            vec![
                format!("{this}@2:3"),
                format!("{this}@3:3"),
                format!("{this}@4:3")
            ]
        );
        assert_eq!(
            errs_at("@dataclass\nclass A:\n  x: int\n  def __init__(self):\n    self.y = 1\n"),
            vec![format!(
                "{}@4:7",
                msg::unsupported("__init__ のある @dataclass")
            )]
        );
        // 値のある型注釈は、__init__ のあるクラスではクラス変数。__init__ では値が入っているとみなす。
        assert_eq!(
            errs_at("class A:\n  n: int = 0\n  def __init__(self):\n    print(self.n)\n"),
            vec![format!("{}@2:3", msg::unsupported("クラス変数"))]
        );
        // 値のない型注釈は、__init__ で値を入れるフィールド。
        assert_eq!(
            errs_at("class A:\n  n: int\n  def __init__(self):\n    pass\n"),
            vec![format!("{}@3:7", msg::field_unset("n"))]
        );
    }

    #[test]
    fn method_shapes() {
        assert_eq!(
            errs_at("class A:\n  @property\n  def f(self):\n    return 1\n"),
            vec![format!("{}@2:4", msg::unsupported("@property"))]
        );
        // 書けないデコレータのメソッドは、ほかを確かめない（self への代入も）。
        assert_eq!(
            errs("class A:\n  @classmethod\n  def f(cls):\n    cls = 1\n"),
            vec![msg::unsupported("@classmethod")]
        );
        assert_eq!(
            errs("class A:\n  @functools.cache\n  def __gt__():\n    return 1\n"),
            vec![msg::unsupported("デコレータ")]
        );
        assert_eq!(
            errs(
                "class A:\n  def __eq__(self, o, p):\n    return True\n  def __hash__(self, o):\n    return 0\n"
            ),
            vec![
                msg::special_arity("__eq__", 2),
                msg::special_arity("__hash__", 1)
            ]
        );
        ok(
            "class A:\n  def __init__(self, a, b=1):\n    self.a = a\n  def __eq__(self, o):\n    return True\n  def __hash__(self):\n    return 0\n  def __lt__(self, o):\n    return True\n  def __str__(self):\n    return ''\n  def __repr__(self):\n    return ''\n  def __add__(self, o):\n    return self\n  def __sub__(self, o):\n    return self\n  def __mul__(self, o):\n    return self\n",
        );
        assert_eq!(
            errs_at("class A:\n  def f(self):\n    pass\n  def f(self):\n    pass\n"),
            vec![format!("{}@4:7", msg::redefined_func("f"))]
        );
        assert_eq!(
            errs("class A:\n  def __init__():\n    pass\n"),
            vec![msg::method_without_self("__init__")]
        );
    }

    #[test]
    fn private_names() {
        // Python がクラスの中で名前を変える `__x`（`__` で終わらないもの）は書けない。名前ごとに1つ、
        // 最初の位置に出す。
        let private = |at: &str| format!("{}@{at}", msg::unsupported("__ で始まる名前"));
        // メソッドの名前（呼び出しも同じ名前）。
        assert_eq!(
            errs_at(
                "class A:\n  def __private(self):\n    return 0\n  def g(self):\n    return self.__private()\n"
            ),
            vec![private("2:7")]
        );
        // __init__ の self.__n。
        assert_eq!(
            errs_at("class A:\n  def __init__(self):\n    self.__n = 1\n    print(self.__n)\n"),
            vec![private("3:10")]
        );
        // メソッドの中の名前（モジュールの __k があっても）。
        assert_eq!(
            errs_at("__k = 5\nclass A:\n  def f(self):\n    return __k\n"),
            vec![private("4:12")]
        );
        // 引数と、呼び出しの名前つき引数。
        assert_eq!(
            errs_at(
                "def g(a, b=0):\n  return a\nclass A:\n  def f(self, __a):\n    return g(__a, __b=1)\n"
            ),
            vec![private("4:15"), private("5:19")]
        );
        // 入れ子の def、無名関数、内包表記、global の名前と、クラスの直下のフィールド。
        assert_eq!(
            errs_at(
                "__h = 0\nclass A:\n  __f: int\n  def f(self):\n    def __g():\n      global __h\n    k = __x => __x\n    return [__y for __y in range(3)]\n"
            ),
            vec![
                private("3:3"),
                private("5:9"),
                private("6:14"),
                private("7:9"),
                private("8:13"),
            ]
        );
        // `__` で終わる名前と `_x` は書ける。クラスの外は変わらない。
        ok(
            "class A:\n  def __init__(self):\n    self.__x__ = 1\n    self._a = 2\n    __ = 3\n    ___ = 4\n  def __eq__(self, o):\n    return True\n",
        );
        ok("__k = 1\ndef f(__a):\n  return __a + __k\nprint(f(__a=2))\n");
    }

    #[test]
    fn self_and_fields() {
        // self は名前でなく、最初の引数の変数で見分ける。
        assert_eq!(
            errs_at("class A:\n  def f(this):\n    this.y = 1\n    this += 1\n"),
            vec![
                format!("{}@3:5", msg::field_outside_init("y")),
                format!("{}@4:5", msg::unsupported("self への代入"))
            ]
        );
        assert_eq!(
            errs("class A:\n  def f(self, xs):\n    for self in xs:\n      pass\n"),
            vec![msg::unsupported("self への代入")]
        );
        // nonlocal で書き換える。nonlocal のない入れ子の def の self は別の変数。
        assert_eq!(
            errs(
                "class A:\n  def f(self):\n    def g():\n      nonlocal self\n      self = 2\n    g()\n"
            ),
            vec![msg::unsupported("self への代入")]
        );
        ok(
            "class A:\n  def f(self):\n    def g(self):\n      self = 2\n      return self\n    return g(1)\n",
        );
        // __init__ の中の入れ子の def でフィールドを作る。名前ごとに1つ。
        assert_eq!(
            errs(
                "class A:\n  def __init__(self):\n    self.x = 0\n    self.z = 3\n    def g():\n      self.x = 1\n      self.z = 2\n    def h():\n      self.w = 1\n      self.w = 2\n"
            ),
            vec![msg::field_outside_init("w")]
        );
        // メソッドの名前に代入する。
        assert_eq!(
            errs("class A:\n  def f(self):\n    self.g = 1\n  def g(self):\n    pass\n"),
            vec![msg::field_method_clash("g")]
        );
        // クラス変数として診断を出した名前は、重ねない。
        assert_eq!(
            errs("class A:\n  k = 0\n  def f(self):\n    self.k += 1\n"),
            vec![msg::unsupported("クラス変数")]
        );
    }

    #[test]
    fn init_flow() {
        // if の枝が return で抜ければ、その枝は if の後に数えない。return で値の入っていないフィールド。
        assert_eq!(
            errs_at(
                "class A:\n  def __init__(self, c):\n    if c:\n      self.x = 1\n    else:\n      return\n    print(self.x)\n"
            ),
            vec![format!("{}@6:7", msg::field_unset("x"))]
        );
        // フィールドごとに1つ。本体の終わりは __init__ の名前。
        assert_eq!(
            errs_at(
                "class A:\n  def __init__(self, c):\n    if c:\n      return\n    if c:\n      self.x = 1\n    print(self.x + self.x)\n"
            ),
            vec![
                format!("{}@4:7", msg::field_unset("x")),
                format!("{}@7:11", msg::field_before_set("x")),
            ]
        );
        assert_eq!(
            errs_at("class A:\n  def __init__(self, c):\n    if c:\n      self.x = 1\n"),
            vec![format!("{}@2:7", msg::field_unset("x"))]
        );
        // ループの本体では、入れた後に読める。continue と break の枝は数えない。
        ok(
            "class A:\n  def __init__(self, n):\n    self.k = 0\n    for i in range(n):\n      if i == 1:\n        continue\n      else:\n        self.t = i\n      self.k += self.t\n    self.t = 0\n",
        );
        assert_eq!(
            errs(
                "class A:\n  def __init__(self, n):\n    while n > 0:\n      self.t = n\n      n -= 1\n    print(self.t)\n    self.t = 0\n"
            ),
            vec![msg::field_before_set("t")]
        );
        // self.x += v は読み。
        assert_eq!(
            errs_at("class A:\n  def __init__(self):\n    self.x += 1\n"),
            vec![format!("{}@3:5", msg::field_before_set("x"))]
        );
        // return None は書ける。値を返せば init_return_value（位置は値）。
        ok("class A:\n  def __init__(self):\n    self.x = 1\n    return None\n");
        assert_eq!(
            errs_at("class A:\n  def __init__(self):\n    self.x = 1\n    return self\n"),
            vec![format!("{}@4:12", msg::init_return_value())]
        );
    }

    #[test]
    fn self_before_fields() {
        let before = |at: &str| vec![format!("{}@{at}", msg::self_before_fields())];
        // self を渡す。最初の1つだけ。
        assert_eq!(
            errs_at(
                "def show(p):\n  return 0\nclass A:\n  def __init__(self):\n    show(self)\n    show(self)\n    self.x = 1\n"
            ),
            before("5:10")
        );
        // 入れ子の def と無名関数。すべてのフィールドに値を入れた後なら使える。
        assert_eq!(
            errs_at(
                "class A:\n  def __init__(self):\n    def g():\n      return self.x\n    self.x = 1\n"
            ),
            before("4:14")
        );
        assert_eq!(
            errs_at("class A:\n  def __init__(self):\n    f = y => self.x + y\n    self.x = 1\n"),
            before("3:14")
        );
        ok(
            "class A:\n  def __init__(self):\n    self.x = 1\n    def g():\n      return self.x\n    f = y => g() + self.x + y\n    print(f(1))\n",
        );
        // 内包表記とジェネレータ式は、その場で読む（Python 3.12 からの内包表記と同じ）。値の入ったフィールドの
        // self.x は、どの部分でも読める。
        ok(
            "class A:\n  def __init__(self, n):\n    self.n = n\n    self.g = [[] for _ in range(self.n)]\n    self.k = 0\n",
        );
        ok(
            "class A:\n  def __init__(self, n, e):\n    self.n = n\n    self.e = e\n    self.d = [self.e for _ in range(2 * self.n)]\n    self.k = {i: [self.n] for i in range(self.n) for j in range(self.n) if i < self.n}\n",
        );
        ok(
            "class A:\n  def __init__(self, a):\n    self.a = a\n    self.t = sum(self.a[i] for i in range(len(a)))\n",
        );
        // 値の入っていないフィールドを読めば、ほかの読み出しと同じく field_before_set（self を使ったことにはしない）。
        assert_eq!(
            errs_at(
                "class A:\n  def __init__(self, n):\n    self.g = [self.k for _ in range(n)]\n    self.k = 0\n"
            ),
            vec![format!("{}@3:15", msg::field_before_set("k"))]
        );
        assert_eq!(
            errs_at(
                "class A:\n  def __init__(self, n):\n    self.n = n\n    self.g = [i for i in range(n) if i < self.k]\n    self.k = 0\n"
            ),
            vec![format!("{}@4:42", msg::field_before_set("k"))]
        );
        // self そのものとメソッドは、self を使ったことにする。
        assert_eq!(
            errs_at(
                "class A:\n  def __init__(self, n):\n    self.n = n\n    self.g = [self for _ in range(3)]\n    self.k = 0\n"
            ),
            before("4:15")
        );
        assert_eq!(
            errs_at(
                "class A:\n  def __init__(self, n):\n    self.n = n\n    self.g = [self.f() for _ in range(3)]\n    self.k = 0\n  def f(self):\n    return 1\n"
            ),
            before("4:15")
        );
        // メソッドの呼び出しは、すべてのフィールドに値を入れた後なら書ける。
        ok(
            "class A:\n  def __init__(self):\n    self.x = 1\n    self.g()\n    print(self)\n  def g(self):\n    pass\n",
        );
        // フィールドがなければ、いつでも使える。
        ok("class A:\n  def __init__(self):\n    print(self)\n");
    }
}
