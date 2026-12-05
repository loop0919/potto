//! 名前解決。名前の出現ごとに、それが指す変数・関数・組み込み・モジュールを決める。
//! 変数は for・while・if の枝ごとのブロックに属する（設計書「1. ブロックスコープ」）。
//!
//! 入れ子の def（def の中の def）の本体は、外側の関数の本体をたどり終えてから、def 文の位置で見えて
//! いたブロック（`Frame`）の中でたどる。ブロックは `Resolver::scopes` に残しておくので、def 文より後で
//! 外側の関数が作った変数も見える（Python と同じく、入れ子の def は呼んだときの値を読む）。そのかわり、
//! 外側のコードで入れ子の def を使う位置では、その def が読み書きする外側の関数の変数に、もう値が
//! 入っていること（`nested_checks`）。

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::diag::Diagnostic;
use crate::msg;
use crate::sema::builtins::{Builtin, KNOWN_MODULES, LibModule, builtin_by_name};
use crate::source::{SourceFile, Span};
use crate::syntax::ast::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VarId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VarKind {
    Global,
    Local,
    Param,
}

/// `Def` の NodeId は def 文の `Stmt.id`（入れ子の def も）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Owner {
    Module,
    Def(NodeId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct VarInfo {
    pub name: String,
    pub kind: VarKind,
    pub decl: Span,
    pub owner: Owner,
}

/// `Func` は def 文の id。モジュール直下の def と入れ子の def のどちらも指す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ref {
    Var(VarId),
    Func(NodeId),
    Builtin(Builtin),
    Module(LibModule),
}

#[derive(Clone, Debug, Default)]
pub struct Resolution {
    /// VarId の番号順。
    pub vars: Vec<VarInfo>,
    /// Name 式の id と、def の名前・Param・InputDecl・global・nonlocal・無名関数の引数の Ident の id。
    pub refs: HashMap<NodeId, Ref>,
    /// そこで変数を新しく作る代入先（Name 式・Ident）の id。
    pub declares: HashSet<NodeId>,
    /// if 文の id → if の前で作る変数。
    pub hoisted: HashMap<NodeId, Vec<VarId>>,
    /// モジュール直下の def 文の id（出現順）。
    pub funcs: Vec<NodeId>,
    /// 入れ子の def が値を入れる、外側の関数の変数（入れ子の def を呼ぶと変わりうる）。
    pub outer_writes: HashSet<VarId>,
    /// 文の id → その文の前で（値を入れずに）宣言する変数。入れ子の def が使う外側の関数の変数のうち、
    /// def 文より後で作るもの。文は、変数が属するブロックの最初の文。これらの変数は `declares` にも
    /// `hoisted` にも入らない（もとの代入は宣言なしの代入になる）。
    pub predeclared: HashMap<NodeId, Vec<VarId>>,
}

/// `src` は local_before_assign の行番号を求めるのに使う。
/// モジュール直下を上から順にたどり、def の本体は最後にたどる（def より下で作る
/// モジュールの変数も見えるように）。入れ子の def の本体は、外側の関数の本体の後にたどる。
/// 診断は位置の順に並べて返す。
pub fn resolve(module: &Module, src: &SourceFile) -> (Resolution, Vec<Diagnostic>) {
    let mut r = Resolver::new(src);
    r.collect_defs(&module.body);
    let mut names = Names::default();
    collect_names(&module.body, &mut names);
    r.module_assigned = names
        .assigned
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| !r.def_names.contains_key(name))
        .collect();
    let top = r.new_scope(ScopeKind::Top, module.body.first());
    r.cx.scopes.push(top);
    r.stmts(&module.body);
    r.module_block = r.block_locals();
    r.module_top = std::mem::take(&mut r.scopes[top].names);
    r.module_gone = std::mem::take(&mut r.cx.gone);
    r.module_poison = std::mem::take(&mut r.cx.poison);
    for n in std::mem::take(&mut r.module_globals) {
        r.global_ident(n);
    }
    for (id, f) in std::mem::take(&mut r.pending_defs) {
        r.def_body(id, f, Vec::new());
    }
    r.finish()
}

/// ブロックを出たために見えなくなった名前の、エラーに使う理由。
#[derive(Clone, Copy)]
enum Gone {
    /// `for`・`while`・`if` の中で、Span の位置で作られた。
    Block(&'static str, Span),
    /// if の一部の枝でしか作られていない。
    Partial,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    /// モジュールか関数の本体。
    Top,
    For,
    While,
    /// if の枝の1つ。
    Branch,
    /// 無名関数と内包表記。外へ出た名前を覚えない。
    Expr,
}

/// 変数の番号は、解決の途中では仮の番号である。if の枝で作った変数を1つにまとめると、
/// まとめられた側の番号は `alias` で代表を指す。`finish` で番号を詰め直す。
type Temp = u32;

struct Scope {
    kind: ScopeKind,
    names: HashMap<String, Temp>,
    /// このブロックで定義した入れ子の def（名前 → def 文の id と、名前の位置）。
    funcs: HashMap<String, (NodeId, Span)>,
    /// このブロックの直下で作った変数（中の if から外へ出たものも含む）。作った順。
    created: Vec<(String, Temp, Span)>,
    /// 内包表記のブロックで、どこかの for が値を入れる名前。値が入る前（`names` にない間）に
    /// 読むと誤り（`read`）。
    comp_targets: HashSet<String>,
    /// ブロックの最初の文の id（`Resolution::predeclared` の鍵）。無名関数と内包表記は None。
    first: Option<NodeId>,
}

/// 入れ子の def から見た外側の関数。`chain` は def 文の位置で見えていたブロック（外から内へ。
/// `Resolver::scopes` の番号）で、ほかは外側の関数をたどり終えたときのもの。
#[derive(Clone)]
struct Frame {
    chain: Vec<usize>,
    globals: HashSet<String>,
    gone: HashMap<String, Gone>,
    poison: HashSet<String>,
}

/// 外側の関数で見つけた名前（`outer_lookup`）。
enum Outer {
    Var(Temp),
    Func(NodeId),
    /// ブロックを出たために見えない。
    Gone(Gone),
    /// エラーをすでに出した名前。
    Poison,
    /// 外側の関数で global と書いた名前か、どの外側の関数にもない名前。モジュールで探す。
    Module,
}

/// 今たどっているコード（モジュール直下か、1つの def の本体）。
struct Cx<'a> {
    owner: Owner,
    /// 見えているブロック（外から内へ。`Resolver::scopes` の番号）。
    scopes: Vec<usize>,
    gone: HashMap<String, Gone>,
    /// エラーをすでに出した名前。以降の出現では何も言わない。
    poison: HashSet<String>,
    /// def の本体で代入される名前（関数の変数）と、最初に代入した位置。
    locals: HashMap<String, Span>,
    /// def の本体で global と書いた名前。
    globals: HashSet<String>,
    /// 無名関数の中で、後で代入する名前として診断を出した名前（名前ごとに1つ）。
    lambda_later: HashSet<String>,
    /// この関数の本体（深いブロックも）で定義する入れ子の def の名前と、最初の def の名前の位置。
    nested_names: HashMap<String, Span>,
    /// 外側の関数（外から内へ）。モジュール直下の def では空。
    outer: Vec<Frame>,
    /// 本体の後でたどる入れ子の def と、def 文の位置で見えていたブロック。
    pending: Vec<(NodeId, &'a FuncDef, Vec<usize>)>,
}

impl Cx<'_> {
    /// ブロックのない Cx。呼ぶ側が一番外のブロックを足す。
    fn new(owner: Owner) -> Self {
        Cx {
            owner,
            scopes: Vec::new(),
            gone: HashMap::new(),
            poison: HashSet::new(),
            locals: HashMap::new(),
            globals: HashSet::new(),
            lambda_later: HashSet::new(),
            nested_names: HashMap::new(),
            outer: Vec::new(),
            pending: Vec::new(),
        }
    }
}

struct TempVar {
    info: VarInfo,
    alias: Option<Temp>,
    /// 変数が属するブロックの最初の文の id（`Scope::first`）。
    block: Option<NodeId>,
}

/// 今のブロックから見える名前。
enum Visible {
    Var(Temp),
    /// 入れ子の def の名前か、`global f` と書いたモジュール直下の def の名前。
    Func(NodeId),
    /// `global x` と書いたが、モジュールに x がない（エラーは global 文で出した）。
    Missing,
}

struct Resolver<'a> {
    src: &'a SourceFile,
    /// refs と hoisted の VarId は、finish までは仮の番号。
    res: Resolution,
    diags: Vec<Diagnostic>,
    vars: Vec<TempVar>,
    /// すべてのブロック。閉じたブロックも残す（入れ子の def の本体を後でたどるため）。
    scopes: Vec<Scope>,
    /// 変数を作った代入先。if の外へ出すときに declares から外す。
    declared_by: HashMap<Temp, NodeId>,
    /// if の外へ出した変数 → その if 文。さらに外の if へ出すときに付け替える。
    hoisted_at: HashMap<Temp, NodeId>,
    def_names: HashMap<String, NodeId>,
    module_top: HashMap<String, Temp>,
    module_gone: HashMap<String, Gone>,
    module_poison: HashSet<String>,
    /// モジュールの for・while・if の中で作った変数（作った名前、仮の番号、ブロックの種類、場所）。
    module_block_made: Vec<(String, Temp, &'static str, Span)>,
    /// そのうちモジュール直下の変数にならなかったものの、名前 → ブロックの種類と最初に作った場所。
    /// def からは見えない（同じ名前のモジュール直下の変数があっても、それを指すことにしない）。
    module_block: HashMap<String, (&'static str, Span)>,
    pending_defs: Vec<(NodeId, &'a FuncDef)>,
    module_globals: Vec<&'a Ident>,
    /// モジュールのどこかで代入する名前（def の名前を除く）。
    module_assigned: HashSet<String>,
    /// たどっている無名関数の深さ。
    lambda_depth: usize,
    cx: Cx<'a>,
    /// 入れ子の def → それを直接含む関数（def 文の id）と、def の名前。
    nested: HashMap<NodeId, (NodeId, String)>,
    /// 関数（def 文の id）の本体が読み書きする、外側の関数の変数。
    uses: Vec<(NodeId, Temp)>,
    /// 関数（def 文の id）の本体が、入れ子の def を使う（呼び出しか値）。
    edges: Vec<(NodeId, NodeId)>,
    /// 入れ子の def が値を入れた、外側の関数の変数。
    outer_writes: Vec<Temp>,
    /// 入れ子の def を、それを直接含む関数の本体で使った位置と、そこで見えていた変数。
    outer_refs: Vec<(NodeId, Span, Vec<Temp>)>,
    /// 入れ子の def と、その def 文の位置で、外側の関数に見えていた変数。
    def_points: Vec<(NodeId, Vec<Temp>)>,
}

impl<'a> Resolver<'a> {
    fn new(src: &'a SourceFile) -> Resolver<'a> {
        Resolver {
            src,
            res: Resolution::default(),
            diags: Vec::new(),
            vars: Vec::new(),
            scopes: Vec::new(),
            declared_by: HashMap::new(),
            hoisted_at: HashMap::new(),
            def_names: HashMap::new(),
            module_top: HashMap::new(),
            module_gone: HashMap::new(),
            module_poison: HashSet::new(),
            module_block_made: Vec::new(),
            module_block: HashMap::new(),
            pending_defs: Vec::new(),
            module_globals: Vec::new(),
            module_assigned: HashSet::new(),
            lambda_depth: 0,
            cx: Cx::new(Owner::Module),
            nested: HashMap::new(),
            uses: Vec::new(),
            outer_writes: Vec::new(),
            edges: Vec::new(),
            outer_refs: Vec::new(),
            def_points: Vec::new(),
        }
    }

    fn error(&mut self, message: String, span: Span) {
        self.diags.push(Diagnostic::error(message, span));
    }

    fn collect_defs(&mut self, body: &[Stmt]) {
        for s in body {
            if let StmtKind::Def(f) = &s.kind {
                if self.def_names.contains_key(&f.name.name) {
                    self.error(msg::redefined_func(&f.name.name), f.name.span);
                } else {
                    self.def_names.insert(f.name.name.clone(), s.id);
                }
                self.res.funcs.push(s.id);
            }
        }
    }

    fn finish(mut self) -> (Resolution, Vec<Diagnostic>) {
        self.nested_checks();
        let mut new_id = vec![0u32; self.vars.len()];
        let mut vars = Vec::new();
        for (t, v) in self.vars.iter().enumerate() {
            if v.alias.is_none() {
                new_id[t] = vars.len() as u32;
                vars.push(v.info.clone());
            }
        }
        let canon: Vec<VarId> = (0..self.vars.len() as Temp)
            .map(|t| VarId(new_id[self.find(t) as usize]))
            .collect();
        for r in self.res.refs.values_mut() {
            if let Ref::Var(v) = r {
                *v = canon[v.0 as usize];
            }
        }
        for list in self
            .res
            .hoisted
            .values_mut()
            .chain(self.res.predeclared.values_mut())
        {
            for v in list.iter_mut() {
                *v = canon[v.0 as usize];
            }
        }
        self.res.outer_writes = std::mem::take(&mut self.outer_writes)
            .into_iter()
            .map(|t| canon[t as usize])
            .collect();
        self.res.vars = vars;
        self.diags.sort_by_key(|d| d.primary_span().start);
        (self.res, self.diags)
    }

    fn find(&self, mut t: Temp) -> Temp {
        while let Some(a) = self.vars[t as usize].alias {
            t = a;
        }
        t
    }

    // ---- 入れ子の def ----

    /// 入れ子の def が読み書きする外側の関数の変数（呼び出す入れ子の def が読み書きするものも）を
    /// 求めて、次の3つをする。
    /// - 入れ子の def を、それを直接含む関数の本体で使う位置で、その関数の変数のどれかがまだ見えて
    ///   いなければ（値が入っていなければ）、`nested_before_assign` を1つ出す。Python では、そこで
    ///   呼ぶと NameError になる。
    /// - def 文の位置で見えていなかった変数は、属するブロックの最初の文の前で宣言する
    ///   （`Resolution::predeclared`）。生成する C++ のラムダが、宣言の前の変数を取り込めないため。
    fn nested_checks(&mut self) {
        let mut req: HashMap<NodeId, BTreeSet<Temp>> = HashMap::new();
        for &(d, t) in &self.uses {
            req.entry(d).or_default().insert(self.find(t));
        }
        // 使う入れ子の def の変数のうち、自分の変数でないもの。再帰があるので、変わらなくなるまで。
        loop {
            let mut changed = false;
            for &(from, to) in &self.edges {
                let add: Vec<Temp> = req
                    .get(&to)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|&t| self.vars[t as usize].info.owner != Owner::Def(from))
                    .collect();
                let set = req.entry(from).or_default();
                for t in add {
                    changed |= set.insert(t);
                }
            }
            if !changed {
                break;
            }
        }
        // def を直接含む関数の変数のうち、seen にないもの（宣言の位置の順で最初のもの）。
        let missing = |r: &Self, d: NodeId, seen: &[Temp]| -> Vec<Temp> {
            let parent = Owner::Def(r.nested[&d].0);
            let seen: HashSet<Temp> = seen.iter().map(|&t| r.find(t)).collect();
            let mut out: Vec<Temp> = req
                .get(&d)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&t| r.vars[t as usize].info.owner == parent && !seen.contains(&t))
                .collect();
            out.sort_by_key(|&t| r.vars[t as usize].info.decl.start);
            out
        };
        for (d, span, seen) in std::mem::take(&mut self.outer_refs) {
            if let Some(&t) = missing(self, d, &seen).first() {
                let var = &self.vars[t as usize].info.name;
                let message = msg::nested_before_assign(var, &self.nested[&d].1);
                self.error(message, span);
            }
        }
        let mut late: Vec<Temp> = Vec::new();
        for (d, seen) in std::mem::take(&mut self.def_points) {
            for t in missing(self, d, &seen) {
                if !late.contains(&t) {
                    late.push(t);
                }
            }
        }
        late.sort_by_key(|&t| self.vars[t as usize].info.decl.start);
        for t in late {
            if let Some(node) = self.declared_by.remove(&t) {
                self.res.declares.remove(&node);
            }
            self.unhoist(t);
            if let Some(first) = self.vars[t as usize].block {
                self.res
                    .predeclared
                    .entry(first)
                    .or_default()
                    .push(VarId(t));
            }
        }
    }

    /// 今の関数のブロックで見えている変数。
    fn own_temps(&self) -> Vec<Temp> {
        self.cx
            .scopes
            .iter()
            .flat_map(|&i| self.scopes[i].names.values().copied())
            .collect()
    }

    /// 変数 t を読み書きした。外側の関数の変数なら、今の関数が使う変数として覚える。
    fn note_var(&mut self, t: Temp) {
        if let Owner::Def(cur) = self.cx.owner
            && let Owner::Def(o) = self.vars[t as usize].info.owner
            && o != cur
        {
            self.uses.push((cur, t));
        }
    }

    /// 変数 t に値を入れた。外側の関数の変数なら覚える（`Resolution::outer_writes`）。
    fn note_write(&mut self, t: Temp) {
        self.note_var(t);
        if let Owner::Def(cur) = self.cx.owner
            && let Owner::Def(o) = self.vars[t as usize].info.owner
            && o != cur
        {
            self.outer_writes.push(t);
        }
    }

    /// def d を使った（呼び出しか値）。d が入れ子の def なら覚える。
    fn note_func(&mut self, d: NodeId, span: Span) {
        let (Some(&(parent, _)), Owner::Def(cur)) = (self.nested.get(&d), self.cx.owner) else {
            return;
        };
        self.edges.push((cur, d));
        if parent == cur {
            let seen = self.own_temps();
            self.outer_refs.push((d, span, seen));
        }
    }

    // ---- ブロック ----

    fn new_scope(&mut self, kind: ScopeKind, first: Option<&Stmt>) -> usize {
        self.scopes.push(Scope {
            kind,
            names: HashMap::new(),
            funcs: HashMap::new(),
            created: Vec::new(),
            comp_targets: HashSet::new(),
            first: first.map(|s| s.id),
        });
        self.scopes.len() - 1
    }

    fn push(&mut self, kind: ScopeKind, first: Option<&Stmt>) {
        let i = self.new_scope(kind, first);
        self.cx.scopes.push(i);
    }

    /// 今のブロック。
    fn cur_scope(&mut self) -> &mut Scope {
        let i = *self.cx.scopes.last().expect("ブロックがない");
        &mut self.scopes[i]
    }

    /// ブロックを閉じ、直下で作った変数を返す。for・while・if の枝で作った名前と入れ子の def は、
    /// この後は使えない名前として覚える。
    fn pop(&mut self) -> Vec<(String, Temp, Span)> {
        let i = self.cx.scopes.pop().expect("ブロックの数が合わない");
        let scope = &self.scopes[i];
        let kind = match scope.kind {
            ScopeKind::For => "for",
            ScopeKind::While => "while",
            ScopeKind::Branch => "if",
            ScopeKind::Top | ScopeKind::Expr => return scope.created.clone(),
        };
        let created = scope.created.clone();
        let funcs: Vec<(String, Span)> = scope
            .funcs
            .iter()
            .map(|(name, &(_, span))| (name.clone(), span))
            .collect();
        for (name, t, span) in &created {
            self.cx.gone.insert(name.clone(), Gone::Block(kind, *span));
            if self.cx.owner == Owner::Module {
                self.module_block_made.push((name.clone(), *t, kind, *span));
            }
        }
        for (name, span) in funcs {
            self.cx.gone.insert(name, Gone::Block(kind, span));
        }
        created
    }

    /// モジュールのブロックの中で作り、if の外へ出してもモジュール直下に届かなかった変数の、
    /// 名前 → ブロックの種類と、いちばん前で作った場所。if の外へ出した変数は、同じ場所で
    /// 外のブロックにも記録されるので、後に記録した外のブロックを使う（内のブロックが先に閉じる）。
    fn block_locals(&mut self) -> HashMap<String, (&'static str, Span)> {
        let mut out: HashMap<String, (&'static str, Span)> = HashMap::new();
        for (name, t, kind, span) in std::mem::take(&mut self.module_block_made) {
            if self.vars[self.find(t) as usize].info.kind != VarKind::Local {
                continue;
            }
            match out.get(&name) {
                Some(&(_, first)) if first.start < span.start => {}
                _ => {
                    out.insert(name, (kind, span));
                }
            }
        }
        out
    }

    /// 今のブロックに変数を作り、node の参照にする。
    fn new_var(&mut self, name: &str, node: NodeId, span: Span, kind: VarKind) -> Temp {
        let t = self.vars.len() as Temp;
        let owner = self.cx.owner;
        let scope = self.cur_scope();
        scope.names.insert(name.to_string(), t);
        scope.created.push((name.to_string(), t, span));
        let block = scope.first;
        self.vars.push(TempVar {
            info: VarInfo {
                name: name.to_string(),
                kind,
                decl: span,
                owner,
            },
            alias: None,
            block,
        });
        self.res.refs.insert(node, Ref::Var(VarId(t)));
        t
    }

    /// 代入先 node で、今のブロックに変数を作る。
    fn declare(&mut self, name: &str, node: NodeId, span: Span) {
        let kind = self.block_kind();
        let t = self.new_var(name, node, span, kind);
        self.res.declares.insert(node);
        self.declared_by.insert(t, node);
    }

    /// 今のブロックで作る変数の種類。
    fn block_kind(&self) -> VarKind {
        if self.cx.owner == Owner::Module && self.cx.scopes.len() == 1 {
            VarKind::Global
        } else {
            VarKind::Local
        }
    }

    // ---- 名前の検索 ----

    /// 今の関数（またはモジュール）のブロックを内から外へ探す。def の中で global と
    /// 書いた名前は、無名関数と内包表記の引数より外ではモジュールの変数を指す。
    fn visible(&self, name: &str) -> Option<Visible> {
        let mut checked_global = false;
        for &i in self.cx.scopes.iter().rev() {
            let scope = &self.scopes[i];
            if scope.kind != ScopeKind::Expr && !checked_global {
                checked_global = true;
                if self.cx.globals.contains(name) {
                    return Some(match self.module_top.get(name) {
                        Some(&t) => Visible::Var(t),
                        None => match self.def_names.get(name) {
                            Some(&d) => Visible::Func(d),
                            None => Visible::Missing,
                        },
                    });
                }
            }
            if let Some(&t) = scope.names.get(name) {
                return Some(Visible::Var(t));
            }
            if let Some(&(d, _)) = scope.funcs.get(name) {
                return Some(Visible::Func(d));
            }
        }
        None
    }

    /// 外側の関数（入れ子の def から見て）を、内の関数から外へ探す。それぞれの関数では、def 文の
    /// 位置で見えていたブロックを内から外へ見て、なければ、ブロックを出た名前か、エラーを出した
    /// 名前かを見る。
    fn outer_lookup(&self, name: &str) -> Outer {
        for frame in self.cx.outer.iter().rev() {
            if frame.globals.contains(name) {
                return Outer::Module;
            }
            for &i in frame.chain.iter().rev() {
                let scope = &self.scopes[i];
                if let Some(&t) = scope.names.get(name) {
                    return Outer::Var(t);
                }
                if let Some(&(d, _)) = scope.funcs.get(name) {
                    return Outer::Func(d);
                }
            }
            if let Some(&g) = frame.gone.get(name) {
                return Outer::Gone(g);
            }
            if frame.poison.contains(name) {
                return Outer::Poison;
            }
        }
        Outer::Module
    }

    /// name が def の名前（モジュール直下の def、この関数の入れ子の def、外側の関数から見える入れ子の
    /// def）か。そこへの代入は、定義し直しのエラーにする。
    fn func_named(&self, name: &str) -> bool {
        self.def_names.contains_key(name)
            || self.cx.nested_names.contains_key(name)
            || matches!(self.outer_lookup(name), Outer::Func(_))
    }

    fn read(&mut self, name: &str, node: NodeId, span: Span) {
        if self.comp_target_pending(name) {
            return self.error(msg::comp_target_before(name), span);
        }
        let r = match self.visible(name) {
            Some(Visible::Var(t)) => {
                self.note_var(t);
                Some(Ref::Var(VarId(t)))
            }
            Some(Visible::Func(d)) => {
                self.note_func(d, span);
                Some(Ref::Func(d))
            }
            Some(Visible::Missing) => None,
            None => self.read_outside(name, span),
        };
        if let Some(r) = r {
            self.res.refs.insert(node, r);
        }
    }

    /// name が、外の内包表記の後の for で値が入る名前で、まだ値が入っていないか。内から外へ、
    /// 無名関数と内包表記のブロックだけを見る（その外のブロックは内包表記と関係ない）。途中のブロックに
    /// 同じ名前の変数（無名関数の引数、内側の内包表記の変数、前の for の変数）があれば、それを読む。
    /// Python では、内包表記の変数は内包表記全体の変数なので、値が入る前に読むと UnboundLocalError に
    /// なる。前の for の `in`、前の if、その中の無名関数と内側の内包表記の最初の `in` が、ここに来る。
    fn comp_target_pending(&self, name: &str) -> bool {
        for &i in self.cx.scopes.iter().rev() {
            let scope = &self.scopes[i];
            if scope.kind != ScopeKind::Expr || scope.names.contains_key(name) {
                return false;
            }
            if scope.comp_targets.contains(name) {
                return true;
            }
        }
        false
    }

    /// 今のブロックから見えない名前を読む。見つからなければエラーを出して None。
    fn read_outside(&mut self, name: &str, span: Span) -> Option<Ref> {
        if let Some(&g) = self.cx.gone.get(name) {
            self.report_gone(name, g, span);
            return None;
        }
        // 後で定義する入れ子の def（Python では UnboundLocalError）。
        if let Some(&at) = self.cx.nested_names.get(name) {
            self.report_local(name, at, span, false);
            return None;
        }
        // 無名関数の中で、後で（またはこの文で）代入する名前。Python では呼んだときの値を読むが、
        // 生成する C++ のラムダは、まだない変数を取り込めない。
        if self.lambda_depth > 0 && self.assigned_here(name) && !self.cx.poison.contains(name) {
            if self.cx.lambda_later.insert(name.to_string()) {
                let d =
                    Diagnostic::error(msg::lambda_later(name), span).help(msg::lambda_later_help());
                self.diags.push(d);
            }
            return None;
        }
        if let Some(&first) = self.cx.locals.get(name) {
            self.report_local(name, first, span, true);
            return None;
        }
        if self.cx.poison.contains(name) {
            return None;
        }
        match self.outer_lookup(name) {
            Outer::Var(t) => {
                self.note_var(t);
                return Some(Ref::Var(VarId(t)));
            }
            Outer::Func(d) => {
                self.note_func(d, span);
                return Some(Ref::Func(d));
            }
            Outer::Gone(g) => {
                self.report_gone(name, g, span);
                return None;
            }
            Outer::Poison => return None,
            Outer::Module => {}
        }
        if self.cx.owner != Owner::Module {
            if let Some(&t) = self.module_top.get(name) {
                // モジュールのブロックの中にも同じ名前の変数があれば、どちらを指すか紛らわしいので
                // エラーにする（ブロックの変数は def から見えない）。
                if let Some(&(kind, made)) = self.module_block.get(name) {
                    self.report_gone(name, Gone::Block(kind, made), span);
                    return None;
                }
                return Some(Ref::Var(VarId(t)));
            }
            if let Some(&g) = self.module_gone.get(name) {
                self.report_gone(name, g, span);
                return None;
            }
            if self.module_poison.contains(name) {
                return None;
            }
        }
        if let Some(&d) = self.def_names.get(name) {
            return Some(Ref::Func(d));
        }
        if let Some(b) = builtin_by_name(name) {
            return Some(Ref::Builtin(b));
        }
        if name == "sys" {
            return Some(Ref::Module(LibModule::Sys));
        }
        self.error(msg::undefined(name), span);
        None
    }

    /// name を今のコード（モジュール直下か def の本体）のどこかで代入するか。
    fn assigned_here(&self, name: &str) -> bool {
        match self.cx.owner {
            Owner::Module => self.module_assigned.contains(name),
            Owner::Def(_) => self.cx.locals.contains_key(name),
        }
    }

    fn report_gone(&mut self, name: &str, g: Gone, span: Span) {
        let d = match g {
            Gone::Block(kind, made) => Diagnostic::error(msg::out_of_block(name, kind), span)
                .label(made, msg::out_of_block_label()),
            Gone::Partial => {
                Diagnostic::error(msg::partial_branch(name), span).help(msg::partial_branch_help())
            }
        };
        self.diags.push(d);
    }

    /// 関数の変数（`first` の位置で代入する）を、値が入る前に使った。`help` なら、外の変数を書き換える
    /// 書き方を添える（外側の関数の変数なら nonlocal、そうでなければ global）。
    fn report_local(&mut self, name: &str, first: Span, span: Span, help: bool) {
        let (line, _) = self.src.line_col(first.start as usize);
        let mut d = Diagnostic::error(msg::local_before_assign(name, line), span);
        if help {
            d = d.help(match self.outer_lookup(name) {
                Outer::Var(_) => msg::local_before_assign_nonlocal_help(name),
                _ => msg::local_before_assign_help(name),
            });
        }
        self.diags.push(d);
    }

    /// 代入。外側に同じ名前の変数があればそれを書き換え、なければ今のブロックに作る。
    fn write(&mut self, name: &str, node: NodeId, span: Span) {
        match self.visible(name) {
            Some(Visible::Var(t)) => {
                self.note_write(t);
                self.res.refs.insert(node, Ref::Var(VarId(t)));
            }
            Some(Visible::Func(_)) => self.error(msg::redefined_func(name), span),
            Some(Visible::Missing) => {}
            None if self.func_named(name) => self.error(msg::redefined_func(name), span),
            None if self.cx.poison.contains(name) => {}
            None => self.declare(name, node, span),
        }
    }

    /// `x += v` の x。読んでから書くので、見えない変数ならエラーにする。
    /// エラーの後は変数を作り、同じ名前でエラーを重ねない。
    fn aug_write(&mut self, name: &str, node: NodeId, span: Span) {
        match self.visible(name) {
            Some(Visible::Var(t)) => {
                self.note_write(t);
                self.res.refs.insert(node, Ref::Var(VarId(t)));
                return;
            }
            Some(Visible::Func(_)) => return self.error(msg::redefined_func(name), span),
            Some(Visible::Missing) => return,
            None => {}
        }
        if self.func_named(name) {
            return self.error(msg::redefined_func(name), span);
        }
        if self.cx.poison.contains(name) {
            return;
        }
        if let Some(&g) = self.cx.gone.get(name) {
            self.report_gone(name, g, span);
        } else if let Some(&first) = self.cx.locals.get(name) {
            self.report_local(name, first, span, true);
        } else {
            self.error(msg::undefined(name), span);
        }
        self.declare(name, node, span);
    }

    /// `global x` の x。def の中では、モジュールのブロックの中で作った同じ名前の変数があれば、
    /// 読むときと同じく out_of_block にする。
    fn global_ident(&mut self, n: &Ident) {
        let block = match self.cx.owner {
            Owner::Module => None,
            Owner::Def(_) => self.module_block.get(&n.name).copied(),
        };
        if let Some((kind, made)) = block
            && !self.def_names.contains_key(&n.name)
        {
            self.report_gone(&n.name, Gone::Block(kind, made), n.span);
        } else if let Some(&t) = self.module_top.get(&n.name) {
            self.res.refs.insert(n.id, Ref::Var(VarId(t)));
        } else if let Some(&d) = self.def_names.get(&n.name) {
            self.res.refs.insert(n.id, Ref::Func(d));
        } else {
            self.error(msg::undefined(&n.name), n.span);
        }
    }

    /// 関数の本体の `nonlocal x`（本体のどこに書いたものも、本体をたどる前に）。x は、外側の関数の
    /// 変数で、def 文の位置から見えるもの。今の関数の一番外のブロックに、その変数として置く
    /// （新しい変数は作らない）。なければ nonlocal_unbound を出し、x は以降何も言わない名前にする。
    fn nonlocal_ident(&mut self, n: &Ident) {
        let own_param = self.cx.scopes.first().is_some_and(|&top| {
            self.scopes[top].names.get(&n.name).is_some_and(|&t| {
                self.vars[t as usize].info.owner == self.cx.owner
                    && self.vars[t as usize].info.kind == VarKind::Param
            })
        });
        let found = if own_param {
            Outer::Module
        } else {
            self.outer_lookup(&n.name)
        };
        let top = self.cx.scopes[0];
        match found {
            Outer::Var(t) => {
                self.scopes[top].names.insert(n.name.clone(), t);
                self.res.refs.insert(n.id, Ref::Var(VarId(t)));
                self.note_var(t);
                return;
            }
            Outer::Func(d) => {
                self.scopes[top].funcs.insert(n.name.clone(), (d, n.span));
                return;
            }
            Outer::Gone(g) => self.report_gone(&n.name, g, n.span),
            Outer::Poison => {}
            Outer::Module => self.error(msg::nonlocal_unbound(&n.name), n.span),
        }
        self.cx.poison.insert(n.name.clone());
    }

    // ---- 文 ----

    fn stmts(&mut self, ss: &'a [Stmt]) {
        for s in ss {
            self.stmt(s);
        }
    }

    fn stmt(&mut self, s: &'a Stmt) {
        match &s.kind {
            StmtKind::Expr(e) => self.expr(e),
            StmtKind::Assign { targets, value } => {
                self.expr(value);
                for t in targets {
                    self.target(t);
                }
            }
            StmtKind::AnnAssign { target, ann, value } => {
                if let Some(v) = value {
                    self.expr(v);
                }
                if value.is_none() {
                    self.bare_ann(s.span, target, ann);
                }
                self.target(target);
            }
            StmtKind::AugAssign { target, value, .. } => {
                match &target.kind {
                    ExprKind::Name(n) => self.aug_write(n, target.id, target.span),
                    _ => self.expr(target),
                }
                self.expr(value);
            }
            StmtKind::If { branches, orelse } => self.if_stmt(s.id, branches, orelse.as_ref()),
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.push(ScopeKind::While, body.stmts.first());
                self.stmts(&body.stmts);
                self.pop();
            }
            StmtKind::For { target, iter, body } => {
                self.expr(iter);
                self.push(ScopeKind::For, body.stmts.first());
                self.target(target);
                self.stmts(&body.stmts);
                self.pop();
            }
            StmtKind::Return(v) => {
                if self.cx.owner == Owner::Module {
                    self.error(msg::return_outside(), s.span);
                }
                if let Some(v) = v {
                    self.expr(v);
                }
            }
            StmtKind::Def(f) => self.def_stmt(s.id, f),
            StmtKind::Global(names) => {
                if self.cx.owner == Owner::Module {
                    self.module_globals.extend(names);
                } else {
                    for n in names {
                        self.global_ident(n);
                    }
                }
            }
            // def の本体の nonlocal は、本体をたどる前に解決した（`def_body`）。
            StmtKind::Nonlocal(names) => {
                if self.cx.owner == Owner::Module {
                    for n in names {
                        self.error(msg::nonlocal_unbound(&n.name), n.span);
                    }
                }
            }
            StmtKind::Import { modules } => {
                for m in modules {
                    let head = m.name.split('.').next().unwrap_or(&m.name);
                    if !KNOWN_MODULES.contains(&head) {
                        self.error(msg::unknown_module(head), m.span);
                    }
                }
            }
            StmtKind::Assert { test, msg: m } => {
                self.expr(test);
                if let Some(m) = m {
                    self.expr(m);
                }
            }
            StmtKind::Del(targets) => targets.iter().for_each(|t| self.expr(t)),
            StmtKind::Input(decls) => {
                for d in decls {
                    self.input_type(&d.ty);
                    for n in &d.names {
                        self.write(&n.name, n.id, n.span);
                    }
                }
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Error => {}
        }
    }

    /// 値のない型注釈 `x: T`。ループ（同じ関数かモジュールの for・while）の中では書けない。
    /// C++ ではそこで変数を宣言し直すので、くり返しのたびに値が消えてしまう（Python では残る）。
    /// 名前でない代入先（`a[i]: T`）は型推論が unsupported にするので、ここでは見ない。
    fn bare_ann(&mut self, span: Span, target: &Expr, ann: &TypeExpr) {
        let in_loop = self
            .cx
            .scopes
            .iter()
            .any(|&i| matches!(self.scopes[i].kind, ScopeKind::For | ScopeKind::While));
        if let (true, ExprKind::Name(name), Some(ann)) = (in_loop, &target.kind, ann.text()) {
            let d = Diagnostic::error(msg::bare_ann_in_loop(), span)
                .help(msg::bare_ann_in_loop_help(name, &ann));
            self.diags.push(d);
        }
    }

    fn input_type(&mut self, t: &'a InputType) {
        match t {
            InputType::Array(elem, len) => {
                self.input_type(elem);
                self.expr(len);
            }
            InputType::Tuple(ts) => {
                for t in ts {
                    self.input_type(t);
                }
            }
            InputType::Int
            | InputType::Int1
            | InputType::Float
            | InputType::Str
            | InputType::Error => {}
        }
    }

    /// 代入先。名前でない部分（`a[i]` の a と i など）は読む。
    fn target(&mut self, e: &'a Expr) {
        match &e.kind {
            ExprKind::Name(n) => self.write(n, e.id, e.span),
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                for x in xs {
                    self.target(x);
                }
            }
            ExprKind::Starred(x) => self.target(x),
            _ => self.expr(e),
        }
    }

    /// if の枝はそれぞれ1つのブロック。else があり、すべての枝の直下で作った名前は
    /// 1つの変数にまとめて if の外のブロックに置く。
    fn if_stmt(&mut self, id: NodeId, branches: &'a [(Expr, Block)], orelse: Option<&'a Block>) {
        let mut made = Vec::new();
        for (cond, body) in branches {
            self.expr(cond);
            made.push(self.branch(body));
        }
        if let Some(b) = orelse {
            made.push(self.branch(b));
        }
        let mut hoisted = Vec::new();
        let mut hoisted_names = HashSet::new();
        if orelse.is_some() {
            for (name, first, span) in &made[0] {
                let rest: Option<Vec<Temp>> = made[1..]
                    .iter()
                    .map(|b| b.iter().find(|(n, _, _)| n == name).map(|&(_, t, _)| t))
                    .collect();
                let Some(rest) = rest else { continue };
                let rep = self.find(*first);
                for t in std::iter::once(*first).chain(rest) {
                    let t = self.find(t);
                    self.unhoist(t);
                    if let Some(node) = self.declared_by.remove(&t) {
                        self.res.declares.remove(&node);
                    }
                    if t != rep {
                        self.vars[t as usize].alias = Some(rep);
                    }
                }
                let kind = self.block_kind();
                let scope = self.cur_scope();
                scope.names.insert(name.clone(), rep);
                scope.created.push((name.clone(), rep, *span));
                let block = scope.first;
                let var = &mut self.vars[rep as usize];
                var.info.kind = kind;
                var.block = block;
                self.hoisted_at.insert(rep, id);
                hoisted.push(VarId(rep));
                hoisted_names.insert(name.as_str());
            }
        }
        for (name, _, _) in made.iter().flatten() {
            if !hoisted_names.contains(name.as_str()) {
                self.cx.gone.insert(name.clone(), Gone::Partial);
            }
        }
        if !hoisted.is_empty() {
            self.res.hoisted.insert(id, hoisted);
        }
    }

    fn branch(&mut self, body: &'a Block) -> Vec<(String, Temp, Span)> {
        self.push(ScopeKind::Branch, body.stmts.first());
        self.stmts(&body.stmts);
        self.pop()
    }

    /// 中の if の前に置くはずだった変数を、その if から外す。
    fn unhoist(&mut self, t: Temp) {
        let Some(if_id) = self.hoisted_at.remove(&t) else {
            return;
        };
        if let Some(list) = self.res.hoisted.get_mut(&if_id) {
            list.retain(|v| v.0 != t);
            if list.is_empty() {
                self.res.hoisted.remove(&if_id);
            }
        }
    }

    /// def 文。モジュール直下の def は、名前と既定値をここで解決し、本体は後でたどる。モジュールの
    /// for・while・if の中の def は、まだ対応していない。関数の中の def は `nested_def`。
    fn def_stmt(&mut self, id: NodeId, f: &'a FuncDef) {
        if let Owner::Def(parent) = self.cx.owner {
            return self.nested_def(id, f, parent);
        }
        if self.cx.scopes.len() > 1 {
            self.error(msg::unsupported("入れ子の def"), f.name.span);
            self.cx.poison.insert(f.name.name.clone());
            return;
        }
        self.res.refs.insert(f.name.id, Ref::Func(id));
        for p in &f.params {
            if let Some(d) = &p.default {
                self.expr(d);
            }
        }
        self.pending_defs.push((id, f));
    }

    /// 関数 parent の本体の中の def。名前は今のブロックの入れ子の def にする（同じ関数のブロックで
    /// 見えている名前と同じなら、定義し直しのエラー）。既定値はここで解決し、本体は parent の本体の
    /// 後でたどる（`nested_bodies`）。
    fn nested_def(&mut self, id: NodeId, f: &'a FuncDef, parent: NodeId) {
        let name = &f.name.name;
        if self.visible(name).is_some() {
            self.error(msg::redefined_func(name), f.name.span);
        } else {
            self.res.refs.insert(f.name.id, Ref::Func(id));
            self.cur_scope()
                .funcs
                .insert(name.clone(), (id, f.name.span));
        }
        self.nested.insert(id, (parent, name.clone()));
        for p in &f.params {
            if let Some(d) = &p.default {
                self.expr(d);
            }
        }
        let seen = self.own_temps();
        self.def_points.push((id, seen));
        let chain = self.cx.scopes.clone();
        self.cx.pending.push((id, f, chain));
    }

    /// def の本体。`outer` は外側の関数（モジュール直下の def では空）。
    fn def_body(&mut self, id: NodeId, f: &'a FuncDef, outer: Vec<Frame>) {
        let mut names = Names::default();
        collect_names(&f.body.stmts, &mut names);
        let mut cx = Cx::new(Owner::Def(id));
        cx.outer = outer;
        for (name, span) in names.defs {
            cx.nested_names.entry(name).or_insert(span);
        }
        cx.globals = names.globals;
        self.cx = cx;
        let top = self.new_scope(ScopeKind::Top, f.body.stmts.first());
        self.cx.scopes.push(top);
        let nonlocals: HashSet<&str> = names.nonlocals.iter().map(|n| n.name.as_str()).collect();
        for (name, span) in names.assigned {
            if !self.cx.globals.contains(&name)
                && !nonlocals.contains(name.as_str())
                && !self.func_named(&name)
            {
                self.cx.locals.entry(name).or_insert(span);
            }
        }
        self.params(f.params.iter().map(|p| &p.name));
        for n in names.nonlocals {
            self.nonlocal_ident(n);
        }
        self.stmts(&f.body.stmts);
        self.nested_bodies();
    }

    /// 今の関数の本体をたどり終えた後、その中の入れ子の def の本体をたどる（def 文の順）。
    fn nested_bodies(&mut self) {
        let pending = std::mem::take(&mut self.cx.pending);
        for (id, f, chain) in pending {
            let mut outer = self.cx.outer.clone();
            outer.push(Frame {
                chain,
                globals: self.cx.globals.clone(),
                gone: self.cx.gone.clone(),
                poison: self.cx.poison.clone(),
            });
            let saved = std::mem::replace(&mut self.cx, Cx::new(Owner::Module));
            self.def_body(id, f, outer);
            self.cx = saved;
        }
    }

    /// 引数の変数を作る。同じ名前が2回あれば、2つ目からは変数を作らずに診断を出す
    /// （Python では文法エラー）。
    fn params(&mut self, names: impl Iterator<Item = &'a Ident>) {
        let mut seen = HashSet::new();
        for n in names {
            if !seen.insert(n.name.as_str()) {
                self.error(msg::syntax(&msg::detail_duplicate_param(&n.name)), n.span);
                continue;
            }
            self.new_var(&n.name, n.id, n.span, VarKind::Param);
        }
    }

    // ---- 式 ----

    fn expr(&mut self, e: &'a Expr) {
        match &e.kind {
            ExprKind::Name(n) => self.read(n, e.id, e.span),
            ExprKind::Unary(_, x) | ExprKind::Starred(x) => self.expr(x),
            ExprKind::Binary(_, a, b)
            | ExprKind::And(a, b)
            | ExprKind::Or(a, b)
            | ExprKind::Subscript(a, b) => {
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Compare(a, rest) => {
                self.expr(a);
                for (_, x) in rest {
                    self.expr(x);
                }
            }
            ExprKind::IfExpr { branches, orelse } => {
                for (c, v) in branches {
                    self.expr(c);
                    self.expr(v);
                }
                self.expr(orelse);
            }
            ExprKind::Lambda { params, body } => {
                self.push(ScopeKind::Expr, None);
                self.params(params.iter());
                self.lambda_depth += 1;
                self.expr(body);
                self.lambda_depth -= 1;
                self.pop();
            }
            ExprKind::Call { func, args } => {
                self.expr(func);
                for a in args {
                    match a {
                        Arg::Positional(x)
                        | Arg::Star(x)
                        | Arg::Inclusive(x)
                        | Arg::Keyword(_, x) => self.expr(x),
                    }
                }
            }
            ExprKind::Attribute(a, _) => self.expr(a),
            ExprKind::Slice { lo, hi, step } => {
                for x in [lo, hi, step].into_iter().flatten() {
                    self.expr(x);
                }
            }
            ExprKind::Tuple(xs) | ExprKind::List(xs) | ExprKind::Set(xs) => {
                for x in xs {
                    self.expr(x);
                }
            }
            ExprKind::Dict(kvs) => {
                for (k, v) in kvs {
                    self.expr(k);
                    self.expr(v);
                }
            }
            ExprKind::ListComp { elt, gens }
            | ExprKind::SetComp { elt, gens }
            | ExprKind::GenExp { elt, gens } => self.comp(gens, &[elt]),
            ExprKind::DictComp { key, value, gens } => self.comp(gens, &[key, value]),
            ExprKind::FString(parts) => {
                for p in parts {
                    if let FStringPart::Expr { expr, .. } = p {
                        self.expr(expr);
                    }
                }
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Error => {}
        }
    }

    /// 内包表記。最初の `in` の式は外で読み、`for` の対象は内包表記の中だけの新しい変数にする。
    /// どの for の対象の名前も、値が入るまで内包表記の中では読めない（`comp_target_pending`）。
    fn comp(&mut self, gens: &'a [Comprehension], elts: &[&'a Expr]) {
        let Some(first) = gens.first() else {
            for e in elts {
                self.expr(e);
            }
            return;
        };
        self.expr(&first.iter);
        self.push(ScopeKind::Expr, None);
        let mut names = Vec::new();
        for g in gens {
            target_names(&g.target, &mut names);
        }
        self.cur_scope().comp_targets = names.into_iter().map(|(n, _)| n).collect();
        for (i, g) in gens.iter().enumerate() {
            if i > 0 {
                self.expr(&g.iter);
            }
            self.comp_target(&g.target);
            for c in &g.ifs {
                self.expr(c);
            }
        }
        for e in elts {
            self.expr(e);
        }
        self.pop();
    }

    /// 内包表記の for の対象。名前と名前の組だけを書ける。ほかの代入先（`a[i]` など）は型検査が
    /// 誤りにする（1つの診断にするため、ここでは中の名前を読まない）。
    fn comp_target(&mut self, e: &'a Expr) {
        match &e.kind {
            ExprKind::Name(n) => self.declare(n, e.id, e.span),
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                for x in xs {
                    self.comp_target(x);
                }
            }
            ExprKind::Starred(x) => self.comp_target(x),
            _ => {}
        }
    }
}

/// 本体の中の名前（`collect_names`）。
#[derive(Default)]
struct Names<'a> {
    /// 代入される名前（位置つき、出現順）。
    assigned: Vec<(String, Span)>,
    /// global と書いた名前。
    globals: HashSet<String>,
    /// nonlocal と書いた名前（出現順）。
    nonlocals: Vec<&'a Ident>,
    /// def 文の名前と、その位置（出現順）。
    defs: Vec<(String, Span)>,
}

/// 本体で代入される名前、global・nonlocal と書いた名前、def 文の名前を集める。深いブロックの中も
/// 見る。def 文の中（入れ子の def の本体）は見ない。
fn collect_names<'a>(stmts: &'a [Stmt], out: &mut Names<'a>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Assign { targets, .. } => {
                for t in targets {
                    target_names(t, &mut out.assigned);
                }
            }
            StmtKind::AnnAssign { target, .. } | StmtKind::AugAssign { target, .. } => {
                target_names(target, &mut out.assigned)
            }
            StmtKind::For { target, body, .. } => {
                target_names(target, &mut out.assigned);
                collect_names(&body.stmts, out);
            }
            StmtKind::While { body, .. } => collect_names(&body.stmts, out),
            StmtKind::If { branches, orelse } => {
                for (_, b) in branches {
                    collect_names(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    collect_names(&b.stmts, out);
                }
            }
            StmtKind::Input(decls) => {
                for n in decls.iter().flat_map(|d| &d.names) {
                    out.assigned.push((n.name.clone(), n.span));
                }
            }
            StmtKind::Global(names) => {
                for n in names {
                    out.globals.insert(n.name.clone());
                }
            }
            StmtKind::Nonlocal(names) => out.nonlocals.extend(names),
            StmtKind::Def(f) => out.defs.push((f.name.name.clone(), f.name.span)),
            _ => {}
        }
    }
}

fn target_names(e: &Expr, out: &mut Vec<(String, Span)>) {
    match &e.kind {
        ExprKind::Name(n) => out.push((n.clone(), e.span)),
        ExprKind::Tuple(xs) | ExprKind::List(xs) => {
            for x in xs {
                target_names(x, out);
            }
        }
        ExprKind::Starred(x) => target_names(x, out),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::parser::parse;

    struct Occ {
        id: NodeId,
        name: String,
        span: Span,
        is_if: bool,
    }

    fn occ_ident(i: &Ident, out: &mut Vec<Occ>) {
        out.push(Occ {
            id: i.id,
            name: i.name.clone(),
            span: i.span,
            is_if: false,
        });
    }

    fn occ_stmts(ss: &[Stmt], out: &mut Vec<Occ>) {
        for s in ss {
            occ_stmt(s, out);
        }
    }

    fn occ_input_type(t: &InputType, out: &mut Vec<Occ>) {
        match t {
            InputType::Array(elem, len) => {
                occ_input_type(elem, out);
                occ_expr(len, out);
            }
            InputType::Tuple(ts) => ts.iter().for_each(|t| occ_input_type(t, out)),
            _ => {}
        }
    }

    /// 解決しないはずの Ident（キーワード引数・属性・import）も集め、refs に入らないことも確かめる。
    fn occ_stmt(s: &Stmt, out: &mut Vec<Occ>) {
        match &s.kind {
            StmtKind::Expr(e) => occ_expr(e, out),
            StmtKind::Assign { targets, value } => {
                targets.iter().for_each(|t| occ_expr(t, out));
                occ_expr(value, out);
            }
            StmtKind::AnnAssign { target, value, .. } => {
                occ_expr(target, out);
                value.iter().for_each(|v| occ_expr(v, out));
            }
            StmtKind::AugAssign { target, value, .. } => {
                occ_expr(target, out);
                occ_expr(value, out);
            }
            StmtKind::If { branches, orelse } => {
                out.push(Occ {
                    id: s.id,
                    name: "if".to_string(),
                    span: s.span,
                    is_if: true,
                });
                for (c, b) in branches {
                    occ_expr(c, out);
                    occ_stmts(&b.stmts, out);
                }
                if let Some(b) = orelse {
                    occ_stmts(&b.stmts, out);
                }
            }
            StmtKind::While { cond, body } => {
                occ_expr(cond, out);
                occ_stmts(&body.stmts, out);
            }
            StmtKind::For { target, iter, body } => {
                occ_expr(target, out);
                occ_expr(iter, out);
                occ_stmts(&body.stmts, out);
            }
            StmtKind::Return(v) => v.iter().for_each(|v| occ_expr(v, out)),
            StmtKind::Def(f) => {
                f.decorators.iter().for_each(|d| occ_expr(d, out));
                occ_ident(&f.name, out);
                for p in &f.params {
                    occ_ident(&p.name, out);
                    p.default.iter().for_each(|d| occ_expr(d, out));
                }
                occ_stmts(&f.body.stmts, out);
            }
            StmtKind::Global(ns) | StmtKind::Nonlocal(ns) => {
                ns.iter().for_each(|n| occ_ident(n, out))
            }
            StmtKind::Import { modules } => modules.iter().for_each(|n| occ_ident(n, out)),
            StmtKind::Assert { test, msg } => {
                occ_expr(test, out);
                msg.iter().for_each(|m| occ_expr(m, out));
            }
            StmtKind::Del(targets) => targets.iter().for_each(|t| occ_expr(t, out)),
            StmtKind::Input(decls) => {
                for d in decls {
                    d.names.iter().for_each(|n| occ_ident(n, out));
                    occ_input_type(&d.ty, out);
                }
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Error => {}
        }
    }

    fn occ_gens(gens: &[Comprehension], out: &mut Vec<Occ>) {
        for g in gens {
            occ_expr(&g.target, out);
            occ_expr(&g.iter, out);
            g.ifs.iter().for_each(|c| occ_expr(c, out));
        }
    }

    fn occ_expr(e: &Expr, out: &mut Vec<Occ>) {
        match &e.kind {
            ExprKind::Name(n) => out.push(Occ {
                id: e.id,
                name: n.clone(),
                span: e.span,
                is_if: false,
            }),
            ExprKind::Unary(_, x) | ExprKind::Starred(x) => occ_expr(x, out),
            ExprKind::Binary(_, a, b)
            | ExprKind::And(a, b)
            | ExprKind::Or(a, b)
            | ExprKind::Subscript(a, b) => {
                occ_expr(a, out);
                occ_expr(b, out);
            }
            ExprKind::Compare(a, rest) => {
                occ_expr(a, out);
                rest.iter().for_each(|(_, x)| occ_expr(x, out));
            }
            ExprKind::IfExpr { branches, orelse } => {
                for (c, v) in branches {
                    occ_expr(c, out);
                    occ_expr(v, out);
                }
                occ_expr(orelse, out);
            }
            ExprKind::Lambda { params, body } => {
                params.iter().for_each(|p| occ_ident(p, out));
                occ_expr(body, out);
            }
            ExprKind::Call { func, args } => {
                occ_expr(func, out);
                for a in args {
                    match a {
                        Arg::Positional(x) | Arg::Star(x) | Arg::Inclusive(x) => occ_expr(x, out),
                        Arg::Keyword(k, x) => {
                            occ_ident(k, out);
                            occ_expr(x, out);
                        }
                    }
                }
            }
            ExprKind::Attribute(a, n) => {
                occ_expr(a, out);
                occ_ident(n, out);
            }
            ExprKind::Slice { lo, hi, step } => {
                for x in [lo, hi, step].into_iter().flatten() {
                    occ_expr(x, out);
                }
            }
            ExprKind::Tuple(xs) | ExprKind::List(xs) | ExprKind::Set(xs) => {
                xs.iter().for_each(|x| occ_expr(x, out))
            }
            ExprKind::Dict(kvs) => {
                for (k, v) in kvs {
                    occ_expr(k, out);
                    occ_expr(v, out);
                }
            }
            ExprKind::ListComp { elt, gens }
            | ExprKind::SetComp { elt, gens }
            | ExprKind::GenExp { elt, gens } => {
                occ_expr(elt, out);
                occ_gens(gens, out);
            }
            ExprKind::DictComp { key, value, gens } => {
                occ_expr(key, out);
                occ_expr(value, out);
                occ_gens(gens, out);
            }
            ExprKind::FString(parts) => {
                for p in parts {
                    if let FStringPart::Expr { expr, .. } = p {
                        occ_expr(expr, out);
                    }
                }
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Error => {}
        }
    }

    fn var_label(res: &Resolution, v: VarId) -> String {
        let k = match res.vars[v.0 as usize].kind {
            VarKind::Global => "g",
            VarKind::Local => "l",
            VarKind::Param => "p",
        };
        format!("{k}{}", v.0)
    }

    fn run(src: &str) -> (SourceFile, Module, Resolution, Vec<Diagnostic>) {
        let file = SourceFile::new("t.pto", src);
        let (m, pd) = parse(&file);
        let pd: Vec<String> = pd.into_iter().map(|d| d.message).collect();
        assert_eq!(pd, Vec::<String>::new(), "構文のエラー");
        let (res, ds) = resolve(&m, &file);
        (file, m, res, ds)
    }

    /// 名前の出現をソースの順に `名前@行:列=参照` で並べる。変数を作る場所には `*`。
    /// hoisted は if 文の位置に `if@行:列^[g1]`。
    fn show(src: &str) -> String {
        let (file, m, res, _) = run(src);
        let mut occ = Vec::new();
        occ_stmts(&m.body, &mut occ);
        occ.sort_by_key(|o| o.span.start);
        let mut items = Vec::new();
        for o in occ {
            let (l, c) = file.line_col(o.span.start as usize);
            if o.is_if {
                if let Some(vs) = res.hoisted.get(&o.id) {
                    let vs: Vec<String> = vs.iter().map(|&v| var_label(&res, v)).collect();
                    items.push(format!("if@{l}:{c}^[{}]", vs.join(",")));
                }
            } else if let Some(r) = res.refs.get(&o.id) {
                let r = match *r {
                    Ref::Var(v) => var_label(&res, v),
                    Ref::Func(_) => "func".to_string(),
                    Ref::Builtin(_) => "builtin".to_string(),
                    Ref::Module(_) => "module".to_string(),
                };
                let star = if res.declares.contains(&o.id) {
                    "*"
                } else {
                    ""
                };
                items.push(format!("{}@{l}:{c}={r}{star}", o.name));
            }
        }
        items.join(" ")
    }

    fn errs(src: &str) -> Vec<String> {
        run(src).3.into_iter().map(|d| d.message).collect()
    }

    #[test]
    fn loops_are_blocks() {
        assert_eq!(
            show("x = 1\nprint(x)\n"),
            "x@1:1=g0* print@2:1=builtin x@2:7=g0"
        );
        assert_eq!(
            errs("for i in range(3):\n  t = i\nprint(t)\n"),
            vec!["t は for の中でしか使えません"]
        );
        assert_eq!(
            errs("for i in range(3):\n  pass\nprint(i)\n"),
            vec!["i は for の中でしか使えません"]
        );
        assert_eq!(
            errs("t = 0\nfor i in range(3):\n  t = i\nprint(t)\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("c = 1\nwhile c:\n  w = 1\nprint(w)\n"),
            vec!["w は while の中でしか使えません"]
        );
    }

    #[test]
    fn if_hoisting() {
        assert_eq!(
            show("c = 1\nif c:\n  a = 1\nelse:\n  a = 2\nprint(a)\n"),
            "c@1:1=g0* if@2:1^[g1] c@2:4=g0 a@3:3=g1 a@5:3=g1 print@6:1=builtin a@6:7=g1"
        );
        assert_eq!(
            errs("c = 1\nif c:\n  a = 1\nprint(a)\n"),
            vec!["a は if の一部の枝でしか作られていません"]
        );
        assert_eq!(
            errs("c = 1\nif c:\n  a = 1\nelif c:\n  a = 2\nprint(a)\n"),
            vec!["a は if の一部の枝でしか作られていません"]
        );
        assert_eq!(
            errs(
                "c = 1\nif c:\n  if c:\n    a = 1\n  else:\n    a = 2\nelse:\n  a = 3\nprint(a)\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn functions() {
        assert_eq!(
            show("n = 5\ndef f():\n  n = 1\n  return n\n"),
            "n@1:1=g0* f@2:5=func n@3:3=l1* n@4:10=l1"
        );
        assert_eq!(
            errs("cnt = 0\ndef f():\n  cnt += 1\n"),
            vec!["cnt はこの関数の変数です（3行目で代入しています）"]
        );
        assert_eq!(
            errs("cnt = 0\ndef f():\n  global cnt\n  cnt += 1\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("def f():\n  return v\nv = 3\nprint(f())\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("def f():\n  pass\ndef f():\n  pass\n"),
            vec!["f はすでに関数として定義されています"]
        );
        assert_eq!(
            errs("def f():\n  def g():\n    pass\n"),
            Vec::<String>::new()
        );
        assert_eq!(errs("return 1\n"), vec!["関数の外では return は使えません"]);
    }

    #[test]
    fn names_and_modules() {
        assert_eq!(errs("print(y)\n"), vec!["y は定義されていません"]);
        assert_eq!(errs("import numpy\n"), vec!["numpy は使えません"]);
        assert_eq!(
            errs("import sys\nsys.setrecursionlimit(10**6)\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            show("input:\n  n: int\nprint(n)\n"),
            "n@2:3=g0* print@3:1=builtin n@3:7=g0"
        );
        assert_eq!(
            errs("f = x => x\nprint(x)\n"),
            vec!["x は定義されていません"]
        );
        assert_eq!(
            show("max = 3\nprint(max)\n"),
            "max@1:1=g0* print@2:1=builtin max@2:7=g0"
        );
    }

    #[test]
    fn assignment_targets() {
        // for の対象が外の変数を書き換える。
        assert_eq!(
            show("i = 0\nfor i in range(3):\n  pass\nprint(i)\n"),
            "i@1:1=g0* i@2:5=g0 range@2:10=builtin print@4:1=builtin i@4:7=g0"
        );
        // モジュールの for で作った変数は Local。
        assert_eq!(
            show("for i in range(3):\n  print(i)\n"),
            "i@1:5=l0* range@1:10=builtin print@2:3=builtin i@2:9=l0"
        );
        // 注釈だけの代入も変数を作る。
        assert_eq!(
            show("x: int\nx = 1\nprint(x)\n"),
            "x@1:1=g0* x@2:1=g0 print@3:1=builtin x@3:7=g0"
        );
        assert_eq!(
            show("a, b = 1, 2\nb, a = a, b\n"),
            "a@1:1=g0* b@1:4=g1* b@2:1=g1 a@2:4=g0 a@2:8=g0 b@2:11=g1"
        );
        // 読めない名前は一度だけ報告し、代入で作った後は使える。
        assert_eq!(
            errs("x = x + 1\nprint(x)\n"),
            vec!["x は定義されていません"]
        );
        assert_eq!(errs("s += 1\nprint(s)\n"), vec!["s は定義されていません"]);
        assert_eq!(
            errs("print(y)\nprint(y)\n"),
            vec!["y は定義されていません", "y は定義されていません"]
        );
    }

    #[test]
    fn more_blocks() {
        assert_eq!(
            errs("def f():\n  while True:\n    w = 1\n  return w\n"),
            vec!["w は while の中でしか使えません"]
        );
        // 内側の if に else がなければ、外の if の後では一部の枝でしか作られていない。
        assert_eq!(
            errs("c = 1\nif c:\n  if c:\n    a = 1\nelse:\n  a = 2\nprint(a)\n"),
            vec!["a は if の一部の枝でしか作られていません"]
        );
        // 前の枝で作った名前は、後の枝では見えない。
        assert_eq!(
            errs("c = 1\nif c:\n  a = 1\nelse:\n  print(a)\n"),
            vec!["a は if の中でしか使えません"]
        );
        // 外へ出した変数は、一番外の if の前にだけ置く。
        assert_eq!(
            show(
                "c = 1\nif c:\n  if c:\n    a = 1\n  else:\n    a = 2\nelse:\n  a = 3\nprint(a)\n"
            ),
            "c@1:1=g0* if@2:1^[g1] c@2:4=g0 c@3:6=g0 a@4:5=g1 a@6:5=g1 a@8:3=g1 \
             print@9:1=builtin a@9:7=g1"
        );
        assert_eq!(
            show("def f(c):\n  if c:\n    r = 1\n  else:\n    r = 2\n  return r\n"),
            "f@1:5=func c@1:7=p0 if@2:3^[l1] c@2:6=p0 r@3:5=l1 r@5:5=l1 r@6:10=l1"
        );
        // ブロックを出た名前は、同じ名前の組み込みより先にエラーにする。
        assert_eq!(
            errs("for i in range(3):\n  min = i\nprint(min)\n"),
            vec!["min は for の中でしか使えません"]
        );
        assert_eq!(
            errs("for i in range(3):\n  pass\ndef f():\n  return i\n"),
            vec!["i は for の中でしか使えません"]
        );
    }

    #[test]
    fn bare_annotation_in_loop() {
        const E: &str = "ループの中では、値のない型注釈は書けません";
        // ループの外（モジュール直下、関数の先頭、ループの外の if）と、値のある注釈はよい。
        assert!(errs("x: int\nfor i in range(3):\n  x = i\nprint(x)\n").is_empty());
        assert!(errs("def f():\n  x: int\n  x = 1\n  return x\n").is_empty());
        assert!(errs("if True:\n  x: int\n  x = 1\n  print(x)\n").is_empty());
        assert!(errs("for i in range(3):\n  x: int = i\n  print(x)\n").is_empty());
        assert!(errs("for i in range(3):\n  input:\n    n: int\n  print(n)\n").is_empty());
        // ループの中の if の中でも、while でも、関数の中のループでも、エラー。
        assert_eq!(errs("for i in range(3):\n  if i:\n    x: int\n"), vec![E]);
        assert_eq!(errs("while True:\n  x: str\n  break\n"), vec![E]);
        assert_eq!(
            errs("def f():\n  for i in range(3):\n    x: int\n"),
            vec![E]
        );
        // モジュールのループの中に def は書けないので、def の本体はモジュールのループを見ない。
        assert!(errs("for i in range(3):\n  pass\ndef f():\n  x: int\n").is_empty());
        let (file, _, _, ds) = run("for i in range(3):\n  t: tuple[int, str]\n");
        assert_eq!(file.slice(ds[0].primary_span()), "t: tuple[int, str]");
        assert_eq!(
            ds[0].help.as_deref(),
            Some("`t: tuple[int, str] = …` のように値を書くか、ループの前に書いてください")
        );
    }

    #[test]
    fn diagnostic_details() {
        let (file, _, _, ds) = run("for i in range(3):\n  t = i\nprint(t)\n");
        let labels: Vec<(&str, bool, &str)> = ds[0]
            .labels
            .iter()
            .map(|l| (file.slice(l.span), l.primary, l.message.as_str()))
            .collect();
        assert_eq!(
            labels,
            vec![("t", true, ""), ("t", false, "ここで作られています")]
        );
        assert_eq!(file.line_col(ds[0].labels[1].span.start as usize), (2, 3));

        let (_, _, _, ds) = run("c = 1\nif c:\n  a = 1\nprint(a)\n");
        assert_eq!(
            ds[0].help.as_deref(),
            Some("すべての枝で代入するか、if の前で作ってください")
        );

        let (file, _, _, ds) = run("cnt = 0\ndef f():\n  cnt += 1\n");
        assert_eq!(file.line_col(ds[0].primary_span().start as usize), (3, 3));
        assert_eq!(
            ds[0].help.as_deref(),
            Some("外の cnt を書き換えるなら、関数の先頭に global cnt と書いてください")
        );
        assert_eq!(
            errs("def f():\n  print(x)\n  x: int\n"),
            vec!["x はこの関数の変数です（3行目で代入しています）"]
        );
    }

    #[test]
    fn functions_and_globals() {
        assert_eq!(
            errs("def f():\n  global x\n  x = 1\n  return x\n"),
            vec!["x は定義されていません"]
        );
        assert_eq!(
            show("n = 0\ndef f():\n  global n\n  n = 1\n"),
            "n@1:1=g0* f@2:5=func n@3:10=g0 n@4:3=g0"
        );
        assert_eq!(
            errs("def f():\n  global n\n  n += 1\nn = 0\nf()\n"),
            Vec::<String>::new()
        );
        assert_eq!(errs("global x\nx = 1\n"), Vec::<String>::new());
        assert_eq!(
            errs("def f():\n  pass\nf = 1\n"),
            vec!["f はすでに関数として定義されています"]
        );
        assert_eq!(
            errs("def f():\n  pass\ndef g():\n  f = 1\n  return f\n"),
            vec!["f はすでに関数として定義されています"]
        );
        assert_eq!(
            show("def f():\n  input:\n    n: int\n  return n\n"),
            "f@1:5=func n@3:5=l0* n@4:10=l0"
        );
        assert_eq!(
            show("k = 2\ndef f(a, b=k):\n  return a + b\n"),
            "k@1:1=g0* f@2:5=func a@2:7=p1 b@2:10=p2 k@2:12=g0 a@3:10=p1 b@3:14=p2"
        );
        assert_eq!(
            show("def f():\n  max = 1\n  return max\n"),
            "f@1:5=func max@2:3=l0* max@3:10=l0"
        );
        // 内包表記の対象は関数の変数にならない。
        assert_eq!(
            errs("x = 1\ndef f():\n  t = [x for x in range(3)]\n  return x\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("def f():\n  nonlocal x\n"),
            vec!["x は外側の関数の変数ではありません"]
        );
        assert_eq!(
            errs("nonlocal x\n"),
            vec!["x は外側の関数の変数ではありません"]
        );
        // モジュールの if の中の def は、まだ書けない。名前は、後で使ってもエラーを重ねない。
        assert_eq!(
            errs("c = 1\nif c:\n  def g():\n    pass\ng()\n"),
            vec!["入れ子の def にはまだ対応していません"]
        );
        // 同じ名前の引数（Python では文法エラー）。2つ目からは変数を作らない。
        assert_eq!(
            errs("def f(a, a):\n  return a\n"),
            vec!["書き方が正しくありません：引数 a が2回書かれています"]
        );
        assert_eq!(
            show("def f(a, b, a, a):\n  return a\n"),
            "f@1:5=func a@1:7=p0 b@1:10=p1 a@2:10=p0"
        );
        assert_eq!(
            errs("def f(a, b, a, a):\n  return a\n"),
            vec![
                "書き方が正しくありません：引数 a が2回書かれています",
                "書き方が正しくありません：引数 a が2回書かれています"
            ]
        );
        assert_eq!(
            errs("g = (a, a) => a\n"),
            vec!["書き方が正しくありません：引数 a が2回書かれています"]
        );
        assert_eq!(show("g = (a, a) => a\n"), "g@1:1=g1* a@1:6=p0 a@1:15=p0");
        // デコレータは解決しない（型推論で報告する）。
        assert_eq!(errs("@cache\ndef f():\n  pass\n"), Vec::<String>::new());

        let (_, m, res, _) =
            run("def f(a):\n  b = a\nfor i in range(2):\n  pass\ndef g():\n  pass\n");
        assert_eq!(res.funcs, vec![m.body[0].id, m.body[2].id]);
        let vars: Vec<(&str, VarKind, Owner)> = res
            .vars
            .iter()
            .map(|v| (v.name.as_str(), v.kind, v.owner))
            .collect();
        let f = Owner::Def(m.body[0].id);
        assert_eq!(
            vars,
            vec![
                ("i", VarKind::Local, Owner::Module),
                ("a", VarKind::Param, f),
                ("b", VarKind::Local, f),
            ]
        );
    }

    #[test]
    fn defs_do_not_see_module_blocks() {
        // ループの変数と同じ名前のモジュール直下の変数があっても、def はどちらも指さない。
        assert_eq!(
            errs(
                "def bump():\n  global i\n  i += 10\nfor i in range(3):\n  bump()\n  print(i)\ni = 0\n"
            ),
            vec!["i は for の中でしか使えません"]
        );
        assert_eq!(
            errs("def f():\n  return i * 2\nfor i in range(3):\n  print(f())\ni = 50\n"),
            vec!["i は for の中でしか使えません"]
        );
        let (file, _, _, ds) =
            run("def f():\n  return i * 2\nfor i in range(3):\n  print(f())\ni = 50\n");
        let d = &ds[0];
        assert_eq!(file.line_col(d.primary_span().start as usize), (2, 10));
        let labels: Vec<((usize, usize), &str)> = d
            .labels
            .iter()
            .filter(|l| !l.primary)
            .map(|l| (file.line_col(l.span.start as usize), l.message.as_str()))
            .collect();
        assert_eq!(labels, vec![((3, 5), "ここで作られています")]);
        // モジュール直下に i がなければ、undefined ではなく out_of_block。
        assert_eq!(
            errs("def f():\n  return i * 2\nfor i in range(3):\n  print(f())\n"),
            vec!["i は for の中でしか使えません"]
        );
        assert_eq!(
            errs("def f():\n  global i\n  i = 1\nfor i in range(3):\n  pass\n"),
            vec!["i は for の中でしか使えません"]
        );
        // while と if の中の変数も同じ。すべての枝で作ってモジュール直下に出た変数は見える。
        assert_eq!(
            errs("def f():\n  return w\nk = 0\nwhile k < 1:\n  w = k\n  k += 1\nw = 3\n"),
            vec!["w は while の中でしか使えません"]
        );
        assert_eq!(
            errs("def f():\n  return x\nc = 1\nif c:\n  x = 1\nelse:\n  x = 2\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(
                "def f():\n  return x\nfor j in range(2):\n  if j:\n    x = 1\n  else:\n    x = 2\nx = 5\n"
            ),
            vec!["x は for の中でしか使えません"]
        );
        // 同じ名前のブロックの変数がなければ、これまでどおりモジュール直下の変数を指す。
        assert_eq!(
            show("def f():\n  return n\nn = 1\nfor i in range(2):\n  pass\n"),
            "f@1:5=func n@2:10=g0 n@3:1=g0* i@4:5=l1* range@4:10=builtin"
        );
        // 関数の中の for の変数は、モジュールのブロックの変数ではない。
        assert_eq!(
            errs(
                "def f():\n  for i in range(2):\n    pass\n  return n\nn = 1\nfor q in range(2):\n  pass\n"
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn lambda_reads_name_assigned_later() {
        // 無名関数の中で、後で（またはこの文で）代入する名前を読む。名前ごとに診断は1つ。
        let fact = |name: &str| {
            vec![format!(
                "無名関数の中では、後で代入する {name} は使えません"
            )]
        };
        assert_eq!(
            errs("fact = n => if n == 0: 1 else: n * fact(n - 1)\nprint(fact(5))\n"),
            fact("fact")
        );
        assert_eq!(
            errs(
                "def h():\n    fib = n => if n < 2: n else: fib(n - 1) + fib(n - 2)\n    return fib(10)\nprint(h())\n"
            ),
            fact("fib")
        );
        assert_eq!(errs("g = x => x + k\nk = 3\nprint(g(1))\n"), fact("k"));
        assert_eq!(
            errs("def h():\n    g = x => x + k\n    k = 3\n    return g(1)\nprint(h())\n"),
            fact("k")
        );
        assert_eq!(
            errs("for i in range(2):\n    g = x => x + k\n    k = i\n    print(g(1))\n"),
            fact("k")
        );
        // 前に代入した名前と、def の中から読むモジュールの変数（後で代入してよい）は読める。
        assert_eq!(
            errs("k = 1\ng = x => x + k\nk = 2\nprint(g(1))\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("def h():\n    return (x => x + k)(1)\nk = 3\nprint(h())\n"),
            Vec::<String>::new()
        );
        // 無名関数の外と、どこでも代入しない名前は、これまでどおり。
        assert_eq!(errs("print(k)\nk = 3\n"), vec!["k は定義されていません"]);
        assert_eq!(errs("g = x => x + z\n"), vec!["z は定義されていません"]);
        assert_eq!(
            errs("def h():\n    print(n)\n    n = 5\nh()\n"),
            vec!["n はこの関数の変数です（3行目で代入しています）"]
        );
    }

    #[test]
    fn lambdas_comprehensions_modules() {
        assert_eq!(show("g = x => x + 1\n"), "g@1:1=g1* x@1:5=p0 x@1:10=p0");
        assert_eq!(
            errs("g = x => x + 1\nprint(x)\n"),
            vec!["x は定義されていません"]
        );
        assert_eq!(
            show("t = [i * 2 for i in range(3)]\n"),
            "t@1:1=g1* i@1:6=l0 i@1:16=l0* range@1:21=builtin"
        );
        assert_eq!(
            errs("t = [i for i in range(3)]\nprint(i)\n"),
            vec!["i は定義されていません"]
        );
        assert_eq!(
            show("sys.exit(0)\nexit()\nquit()\n"),
            "sys@1:1=module exit@2:1=builtin quit@3:1=builtin"
        );
        assert_eq!(
            errs("import numpy.linalg\nfrom collections import deque\nimport math, heapq\n"),
            vec!["numpy は使えません"]
        );
    }

    #[test]
    fn nested_defs() {
        assert_eq!(
            show("def f():\n  x = 1\n  def g(a):\n    return a + x\n  return g(2)\n"),
            "f@1:5=func x@2:3=l0* g@3:7=func a@3:9=p1 a@4:12=p1 x@4:16=l0 g@5:10=func"
        );
        // nonlocal の名前は、外側の関数の変数を指す。
        let src = "def f():\n  c = 0\n  def g():\n    nonlocal c\n    c += 1\n  g()\n  return c\n";
        assert_eq!(
            show(src),
            "f@1:5=func c@2:3=l0* g@3:7=func c@4:14=l0 c@5:5=l0 g@6:3=func c@7:10=l0"
        );
        assert_eq!(errs(src), Vec::<String>::new());
        assert_eq!(
            errs("def f(n):\n  def g():\n    nonlocal n\n    n += 1\n  g()\n  return n\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("x = 1\ndef f():\n  def g():\n    nonlocal x\n    x = 2\n  g()\n"),
            vec!["x は外側の関数の変数ではありません"]
        );
        assert_eq!(
            errs("def f(x):\n  nonlocal x\n"),
            vec!["x は外側の関数の変数ではありません"]
        );
        // 外側の関数の変数を nonlocal なしで書き換えると、入れ子の def の変数になる。
        assert_eq!(
            errs("def f():\n  x = 0\n  def g():\n    x += 1\n  g()\n"),
            vec!["x はこの関数の変数です（4行目で代入しています）"]
        );
        assert_eq!(
            show("def f():\n  x = 0\n  def g():\n    x = 1\n  g()\n"),
            "f@1:5=func x@2:3=l0* g@3:7=func x@4:5=l1* g@5:3=func"
        );
    }

    #[test]
    fn nested_def_names() {
        assert_eq!(
            errs("def f():\n  g()\n  def g():\n    pass\n"),
            vec!["g はこの関数の変数です（3行目で代入しています）"]
        );
        assert_eq!(
            errs("def f():\n  def g():\n    pass\n  g = 1\n"),
            vec!["g はすでに関数として定義されています"]
        );
        assert_eq!(
            errs("def f():\n  def g():\n    pass\n  def g():\n    pass\n"),
            vec!["g はすでに関数として定義されています"]
        );
        assert_eq!(
            errs("def f():\n  def g():\n    pass\n  def h():\n    g = 1\n"),
            vec!["g はすでに関数として定義されています"]
        );
        assert_eq!(
            errs(
                "def f():\n  for i in range(3):\n    def g():\n      return i\n    print(g())\n  g()\n"
            ),
            vec!["g は for の中でしか使えません"]
        );
        // 再帰と、外側の入れ子の def と、モジュール直下の def は、本体から呼べる。
        assert_eq!(
            show(
                "def m():\n  pass\ndef f():\n  def g(n):\n    def h():\n      return g(n - 1) + m()\n    return h()\n  return g(3)\n"
            ),
            "m@1:5=func f@3:5=func g@4:7=func n@4:9=p0 h@5:9=func g@6:14=func n@6:16=p0 m@6:25=func h@7:12=func g@8:10=func"
        );
    }

    #[test]
    fn nested_def_reads_later_variables() {
        // def 文より後で作る変数は、その変数のブロックの最初の文の前で宣言する。
        let src = "def f():\n  def g():\n    return x\n  x = 1\n  return g()\n";
        let (_, m, res, ds) = run(src);
        assert!(ds.is_empty());
        assert_eq!(
            show(src),
            "f@1:5=func g@2:7=func x@3:12=l0 x@4:3=l0 g@5:10=func"
        );
        let StmtKind::Def(f) = &m.body[0].kind else {
            panic!()
        };
        let first = f.body.stmts[0].id;
        assert_eq!(res.predeclared, HashMap::from([(first, vec![VarId(0)])]));
        // 読むだけの変数は、入れ子の def を呼んでも変わらない。
        assert!(res.outer_writes.is_empty());
        let src = "def f():\n  c = 0\n  def g():\n    nonlocal c\n    c += 1\n  def h():\n    def k():\n      nonlocal c\n      c = 5\n    k()\n  g()\n  h()\n  return c\n";
        let (_, _, res, ds) = run(src);
        assert!(ds.is_empty());
        assert_eq!(res.outer_writes, HashSet::from([VarId(0)]));
        // ループごとの変数は、そのループの最初の文の前で宣言する。
        let src = "def f():\n  for i in range(2):\n    def g():\n      return w\n    w = i\n    print(g())\n  for j in range(2):\n    def g():\n      return w\n    w = 1.5\n    print(g())\n";
        let (_, m, res, ds) = run(src);
        assert!(ds.is_empty());
        let StmtKind::Def(f) = &m.body[0].kind else {
            panic!()
        };
        let firsts: HashSet<NodeId> = f
            .body
            .stmts
            .iter()
            .map(|s| match &s.kind {
                StmtKind::For { body, .. } => body.stmts[0].id,
                _ => panic!(),
            })
            .collect();
        assert_eq!(
            res.predeclared.keys().copied().collect::<HashSet<_>>(),
            firsts
        );
        // if の両方の枝で作る変数も。
        let src = "def f(c):\n  def g():\n    return s\n  if c:\n    s = 'a'\n  else:\n    s = 'b'\n  return g()\n";
        let (_, _, res, ds) = run(src);
        assert!(ds.is_empty());
        assert!(res.hoisted.is_empty());
        assert_eq!(res.predeclared.values().flatten().count(), 1);
    }

    #[test]
    fn nested_def_used_before_outer_assignment() {
        assert_eq!(
            errs("def f():\n  def g():\n    return x\n  print(g())\n  x = 1\n"),
            vec!["x に値が入る前に g を使っています"]
        );
        // 呼ぶ入れ子の def が読む変数も。
        assert_eq!(
            errs(
                "def f():\n  def g():\n    return x\n  def h():\n    return g()\n  print(h())\n  x = 1\n"
            ),
            vec!["x に値が入る前に h を使っています"]
        );
        // 値として使う位置と、無名関数の中の位置。
        assert_eq!(
            errs("def f():\n  def g():\n    return x\n  k = g\n  x = 1\n  return k()\n"),
            vec!["x に値が入る前に g を使っています"]
        );
        assert_eq!(
            errs("def f():\n  def g():\n    return x\n  h = y => g()\n  x = 1\n  return h(0)\n"),
            vec!["x に値が入る前に g を使っています"]
        );
        // 使う位置ごとに1つ。
        assert_eq!(
            errs("def f():\n  def g():\n    return x + y\n  g()\n  g()\n  x = 1\n  y = 2\n"),
            vec![
                "x に値が入る前に g を使っています",
                "x に値が入る前に g を使っています"
            ]
        );
        // 値が入った後なら使える。
        assert_eq!(
            errs(
                "def f():\n  def dfs(v):\n    nonlocal cnt\n    cnt += 1\n  cnt = 0\n  dfs(0)\n  return cnt\n"
            ),
            Vec::<String>::new()
        );
    }
}
