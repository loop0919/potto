//! 構文木。以降のすべての段階がこの形を使う。

use crate::source::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Ident {
    pub id: NodeId,
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub id: NodeId,
    pub span: Span,
    pub kind: StmtKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    Expr(Expr),
    /// `a = b = 0` は targets が2つ。
    Assign {
        targets: Vec<Expr>,
        value: Expr,
    },
    AnnAssign {
        target: Expr,
        ann: TypeExpr,
        value: Option<Expr>,
    },
    AugAssign {
        target: Expr,
        op: BinOp,
        value: Expr,
    },
    /// if と elif を順に。
    If {
        branches: Vec<(Expr, Block)>,
        orelse: Option<Block>,
    },
    While {
        cond: Expr,
        body: Block,
    },
    For {
        target: Expr,
        iter: Expr,
        body: Block,
    },
    Break,
    Continue,
    Pass,
    /// `del a[i], d[k]`。
    Del(Vec<Expr>),
    Return(Option<Expr>),
    Def(FuncDef),
    Global(Vec<Ident>),
    Nonlocal(Vec<Ident>),
    /// `import a.b` と `from a.b import c` は "a.b"。
    Import {
        modules: Vec<Ident>,
    },
    Assert {
        test: Expr,
        msg: Option<Expr>,
    },
    Input(Vec<InputDecl>),
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FuncDef {
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: Block,
    pub decorators: Vec<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: Ident,
    pub ann: Option<TypeExpr>,
    pub default: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputDecl {
    pub names: Vec<Ident>,
    pub ty: InputType,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputType {
    Int,
    Int1,
    Float,
    Str,
    Array(Box<InputType>, Box<Expr>),
    Tuple(Vec<InputType>),
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeExpr {
    Name(Ident),
    Generic(Ident, Vec<TypeExpr>),
    Error(Span),
}

impl TypeExpr {
    /// 診断に使う型注釈の文字列（`tuple[int, int]` の形）。構文のエラーを含めば None。
    pub fn text(&self) -> Option<String> {
        match self {
            TypeExpr::Name(n) => Some(n.name.clone()),
            TypeExpr::Generic(n, args) => {
                let args: Option<Vec<String>> = args.iter().map(TypeExpr::text).collect();
                Some(format!("{}[{}]", n.name, args?.join(", ")))
            }
            TypeExpr::Error(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub id: NodeId,
    pub span: Span,
    pub kind: ExprKind,
}

impl Expr {
    /// いつも真になる while の条件か：`True` と、0 でない整数のリテラル（負も可）。
    pub fn is_always_true(&self) -> bool {
        match &self.kind {
            ExprKind::Bool(b) => *b,
            ExprKind::Int(v) => *v != 0,
            ExprKind::Unary(UnaryOp::Neg, x) => matches!(x.kind, ExprKind::Int(v) if v != 0),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Int(u128),
    Float(f64),
    Str(String),
    Bool(bool),
    None,
    FString(Vec<FStringPart>),
    Name(String),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Compare(Box<Expr>, Vec<(CmpOp, Expr)>),
    IfExpr {
        branches: Vec<(Expr, Expr)>,
        orelse: Box<Expr>,
    },
    Lambda {
        params: Vec<Ident>,
        body: Box<Expr>,
    },
    Call {
        func: Box<Expr>,
        args: Vec<Arg>,
    },
    Attribute(Box<Expr>, Ident),
    Subscript(Box<Expr>, Box<Expr>),
    /// Subscript の添字の中だけに現れる。
    Slice {
        lo: Option<Box<Expr>>,
        hi: Option<Box<Expr>>,
        step: Option<Box<Expr>>,
    },
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Set(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    ListComp {
        elt: Box<Expr>,
        gens: Vec<Comprehension>,
    },
    SetComp {
        elt: Box<Expr>,
        gens: Vec<Comprehension>,
    },
    DictComp {
        key: Box<Expr>,
        value: Box<Expr>,
        gens: Vec<Comprehension>,
    },
    GenExp {
        elt: Box<Expr>,
        gens: Vec<Comprehension>,
    },
    Starred(Box<Expr>),
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comprehension {
    pub target: Expr,
    pub iter: Expr,
    pub ifs: Vec<Expr>,
}

/// `Inclusive` は `=式`（終わりを含む range）。
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Positional(Expr),
    Keyword(Ident, Expr),
    Star(Expr),
    Inclusive(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum FStringPart {
    Lit(String),
    Expr { expr: Expr, spec: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    Not,
    Invert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    LShift,
    RShift,
    BitAnd,
    BitOr,
    BitXor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    In,
    NotIn,
    Is,
    IsNot,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::FloorDiv => "//",
            BinOp::Mod => "%",
            BinOp::Pow => "**",
            BinOp::LShift => "<<",
            BinOp::RShift => ">>",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
        }
    }
}

impl CmpOp {
    pub fn symbol(self) -> &'static str {
        match self {
            CmpOp::Lt => "<",
            CmpOp::Gt => ">",
            CmpOp::Le => "<=",
            CmpOp::Ge => ">=",
            CmpOp::Eq => "==",
            CmpOp::Ne => "!=",
            CmpOp::In => "in",
            CmpOp::NotIn => "not-in",
            CmpOp::Is => "is",
            CmpOp::IsNot => "is-not",
        }
    }
}

/// 文を1行ずつ、"\n" でつなぐ。
pub fn dump_module(m: &Module) -> String {
    m.body.iter().map(dump_stmt).collect::<Vec<_>>().join("\n")
}

fn dump_block(b: &Block) -> String {
    let items: Vec<String> = b.stmts.iter().map(dump_stmt).collect();
    format!("[{}]", items.join(" "))
}

fn dump_type(t: &TypeExpr) -> String {
    match t {
        TypeExpr::Name(n) => n.name.clone(),
        TypeExpr::Generic(n, args) => {
            let args: Vec<String> = args.iter().map(dump_type).collect();
            format!("{}[{}]", n.name, args.join(", "))
        }
        TypeExpr::Error(_) => "<error>".to_string(),
    }
}

fn dump_input_type(t: &InputType) -> String {
    match t {
        InputType::Int => "int".to_string(),
        InputType::Int1 => "int1".to_string(),
        InputType::Float => "float".to_string(),
        InputType::Str => "str".to_string(),
        InputType::Array(t, n) => format!("[{}; {}]", dump_input_type(t), dump_expr(n)),
        InputType::Tuple(ts) => {
            let ts: Vec<String> = ts.iter().map(dump_input_type).collect();
            format!("({})", ts.join(", "))
        }
        InputType::Error => "<error>".to_string(),
    }
}

fn dump_param(p: &Param) -> String {
    let mut out = p.name.name.clone();
    if let Some(a) = &p.ann {
        out.push(':');
        out.push_str(&dump_type(a));
    }
    if let Some(d) = &p.default {
        out.push('=');
        out.push_str(&dump_expr(d));
    }
    out
}

fn dump_names(names: &[Ident]) -> Vec<String> {
    names.iter().map(|n| n.name.clone()).collect()
}

fn dump_stmt(s: &Stmt) -> String {
    match &s.kind {
        StmtKind::Expr(e) => dump_expr(e),
        StmtKind::Assign { targets, value } => {
            let mut items = dump_exprs(targets);
            items.push(dump_expr(value));
            dump_list("assign", &items)
        }
        StmtKind::AnnAssign { target, ann, value } => {
            let mut items = vec![dump_expr(target), dump_type(ann)];
            items.extend(value.iter().map(dump_expr));
            dump_list("annassign", &items)
        }
        StmtKind::AugAssign { target, op, value } => dump_list(
            "augassign",
            &[op.symbol().to_string(), dump_expr(target), dump_expr(value)],
        ),
        StmtKind::If { branches, orelse } => {
            let mut items = Vec::new();
            for (i, (c, b)) in branches.iter().enumerate() {
                if i > 0 {
                    items.push("elif".to_string());
                }
                items.push(dump_expr(c));
                items.push(dump_block(b));
            }
            if let Some(b) = orelse {
                items.push("else".to_string());
                items.push(dump_block(b));
            }
            dump_list("if", &items)
        }
        StmtKind::While { cond, body } => dump_list("while", &[dump_expr(cond), dump_block(body)]),
        StmtKind::For { target, iter, body } => dump_list(
            "for",
            &[dump_expr(target), dump_expr(iter), dump_block(body)],
        ),
        StmtKind::Break => "(break)".to_string(),
        StmtKind::Continue => "(continue)".to_string(),
        StmtKind::Pass => "(pass)".to_string(),
        StmtKind::Del(targets) => {
            dump_list("del", &targets.iter().map(dump_expr).collect::<Vec<_>>())
        }
        StmtKind::Return(v) => dump_list("return", &v.iter().map(dump_expr).collect::<Vec<_>>()),
        StmtKind::Def(f) => {
            let mut items: Vec<String> = f
                .decorators
                .iter()
                .map(|d| format!("@{}", dump_expr(d)))
                .collect();
            items.push(f.name.name.clone());
            let params: Vec<String> = f.params.iter().map(dump_param).collect();
            items.push(format!("({})", params.join(" ")));
            if let Some(r) = &f.ret {
                items.push("->".to_string());
                items.push(dump_type(r));
            }
            items.push(dump_block(&f.body));
            dump_list("def", &items)
        }
        StmtKind::Global(names) => dump_list("global", &dump_names(names)),
        StmtKind::Nonlocal(names) => dump_list("nonlocal", &dump_names(names)),
        StmtKind::Import { modules } => dump_list("import", &dump_names(modules)),
        StmtKind::Assert { test, msg } => {
            let mut items = vec![dump_expr(test)];
            items.extend(msg.iter().map(dump_expr));
            dump_list("assert", &items)
        }
        StmtKind::Input(decls) => {
            let items: Vec<String> = decls
                .iter()
                .map(|d| {
                    format!(
                        "({}: {})",
                        dump_names(&d.names).join(" "),
                        dump_input_type(&d.ty)
                    )
                })
                .collect();
            dump_list("input", &items)
        }
        StmtKind::Error => "<error>".to_string(),
    }
}

fn dump_list(head: &str, items: &[String]) -> String {
    let mut out = format!("({head}");
    for i in items {
        out.push(' ');
        out.push_str(i);
    }
    out.push(')');
    out
}

fn dump_exprs(es: &[Expr]) -> Vec<String> {
    es.iter().map(dump_expr).collect()
}

fn dump_opt(e: &Option<Box<Expr>>) -> String {
    e.as_ref().map_or("_".to_string(), |e| dump_expr(e))
}

fn dump_comp(elt: String, gens: &[Comprehension], head: &str) -> String {
    let mut items = vec![elt];
    for g in gens {
        let mut parts = vec![dump_expr(&g.target), dump_expr(&g.iter)];
        for c in &g.ifs {
            parts.push(format!("(if {})", dump_expr(c)));
        }
        items.push(dump_list("for", &parts));
    }
    dump_list(head, &items)
}

pub fn dump_expr(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(v) => v.to_string(),
        ExprKind::Float(v) => format!("{v:?}"),
        ExprKind::Str(s) => format!("{s:?}"),
        ExprKind::Bool(true) => "True".to_string(),
        ExprKind::Bool(false) => "False".to_string(),
        ExprKind::None => "None".to_string(),
        ExprKind::FString(parts) => {
            let items: Vec<String> = parts
                .iter()
                .map(|p| match p {
                    FStringPart::Lit(s) => format!("{s:?}"),
                    FStringPart::Expr { expr, spec: None } => dump_expr(expr),
                    FStringPart::Expr {
                        expr,
                        spec: Some(s),
                    } => format!("(fmt {} {s:?})", dump_expr(expr)),
                })
                .collect();
            dump_list("fstr", &items)
        }
        ExprKind::Name(n) => n.clone(),
        ExprKind::Unary(op, x) => {
            let h = match op {
                UnaryOp::Neg => "neg",
                UnaryOp::Pos => "pos",
                UnaryOp::Not => "not",
                UnaryOp::Invert => "inv",
            };
            dump_list(h, &[dump_expr(x)])
        }
        ExprKind::Binary(op, a, b) => dump_list(op.symbol(), &[dump_expr(a), dump_expr(b)]),
        ExprKind::And(a, b) => dump_list("and", &[dump_expr(a), dump_expr(b)]),
        ExprKind::Or(a, b) => dump_list("or", &[dump_expr(a), dump_expr(b)]),
        ExprKind::Compare(first, rest) => {
            let mut items = vec![dump_expr(first)];
            for (op, x) in rest {
                items.push(op.symbol().to_string());
                items.push(dump_expr(x));
            }
            dump_list("cmp", &items)
        }
        ExprKind::IfExpr { branches, orelse } => {
            let mut items = Vec::new();
            for (i, (c, v)) in branches.iter().enumerate() {
                if i > 0 {
                    items.push("elif".to_string());
                }
                items.push(dump_expr(c));
                items.push(dump_expr(v));
            }
            items.push("else".to_string());
            items.push(dump_expr(orelse));
            dump_list("if", &items)
        }
        ExprKind::Lambda { params, body } => {
            let names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
            format!("(lambda ({}) {})", names.join(" "), dump_expr(body))
        }
        ExprKind::Call { func, args } => {
            let mut items = vec![dump_expr(func)];
            for a in args {
                items.push(match a {
                    Arg::Positional(x) => dump_expr(x),
                    Arg::Keyword(k, x) => format!("(kw {} {})", k.name, dump_expr(x)),
                    Arg::Star(x) => format!("(star {})", dump_expr(x)),
                    Arg::Inclusive(x) => format!("(incl {})", dump_expr(x)),
                });
            }
            dump_list("call", &items)
        }
        ExprKind::Attribute(a, n) => dump_list(".", &[dump_expr(a), n.name.clone()]),
        ExprKind::Subscript(a, i) => dump_list("index", &[dump_expr(a), dump_expr(i)]),
        ExprKind::Slice { lo, hi, step } => {
            dump_list("slice", &[dump_opt(lo), dump_opt(hi), dump_opt(step)])
        }
        ExprKind::Tuple(xs) => dump_list("tuple", &dump_exprs(xs)),
        ExprKind::List(xs) => dump_list("list", &dump_exprs(xs)),
        ExprKind::Set(xs) => dump_list("set", &dump_exprs(xs)),
        ExprKind::Dict(kvs) => {
            let items: Vec<String> = kvs
                .iter()
                .map(|(k, v)| format!("({} {})", dump_expr(k), dump_expr(v)))
                .collect();
            dump_list("dict", &items)
        }
        ExprKind::ListComp { elt, gens } => dump_comp(dump_expr(elt), gens, "listcomp"),
        ExprKind::SetComp { elt, gens } => dump_comp(dump_expr(elt), gens, "setcomp"),
        ExprKind::DictComp { key, value, gens } => {
            let kv = format!("({} {})", dump_expr(key), dump_expr(value));
            dump_comp(kv, gens, "dictcomp")
        }
        ExprKind::GenExp { elt, gens } => dump_comp(dump_expr(elt), gens, "genexp"),
        ExprKind::Starred(x) => dump_list("starred", &[dump_expr(x)]),
        ExprKind::Error => "<error>".to_string(),
    }
}
