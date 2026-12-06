//! 入れ子の def（def の中の def）と nonlocal の名前解決。
//!
//! 入れ子の def の本体は、外側の関数の本体をたどり終えてから、def 文の位置で見えていたブロック
//! （`Frame`）の中でたどる（`nested_bodies`）。外側の関数の名前は `outer_lookup` で探す。入れ子の def が
//! 読み書きする外側の関数の変数は `note_var`・`note_write`・`note_func` で覚え、`nested_checks` が
//! 最後に確かめる。Python が文法エラーにする global・nonlocal の書き方は `check_declarations`。

use std::collections::{BTreeSet, HashMap, HashSet};

use super::{Cx, Gone, Names, Owner, Ref, Resolver, Temp, VarId, VarKind, Visible};
use crate::msg;
use crate::source::Span;
use crate::syntax::ast::*;

/// 入れ子の def から見た外側の関数。`chain` は def 文の位置で見えていたブロック（外から内へ。
/// `Resolver::scopes` の番号）で、ほかは外側の関数をたどり終えたときのもの。
#[derive(Clone)]
pub(super) struct Frame {
    chain: Vec<usize>,
    globals: HashSet<String>,
    gone: HashMap<String, Gone>,
    poison: HashSet<String>,
}

/// 外側の関数で見つけた名前（`outer_lookup`）。
pub(super) enum Outer {
    Var(Temp),
    Func(NodeId),
    /// ブロックを出たために見えない。
    Gone(Gone),
    /// エラーをすでに出した名前。
    Poison,
    /// 外側の関数で global と書いた名前か、どの外側の関数にもない名前。モジュールで探す。
    Module,
}

impl<'a> Resolver<'a> {
    /// 入れ子の def が読み書きする外側の関数の変数（呼び出す入れ子の def が読み書きするものも）を
    /// 求めて、次の3つをする。
    /// - 入れ子の def を、それを直接含む関数の本体で使う位置で、その関数の変数のどれかがまだ見えて
    ///   いなければ（値が入っていなければ）、`nested_before_assign` を1つ出す。Python では、そこで
    ///   呼ぶと NameError になる。
    /// - def 文の位置で見えていなかった変数は、属するブロックの最初の文の前で宣言する
    ///   （`Resolution::predeclared`）。生成する C++ のラムダが、宣言の前の変数を取り込めないため。
    pub(super) fn nested_checks(&mut self) {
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

    /// 変数 t を読み書きした。外側の関数の変数なら、今の関数が使う変数として覚え、true を返す。
    pub(super) fn note_var(&mut self, t: Temp) -> bool {
        if let Owner::Def(cur) = self.cx.owner
            && let Owner::Def(o) = self.vars[t as usize].info.owner
            && o != cur
        {
            self.uses.push((cur, t));
            return true;
        }
        false
    }

    /// 変数 t に値を入れた。外側の関数の変数なら覚える（`Resolution::outer_writes`）。
    pub(super) fn note_write(&mut self, t: Temp) {
        if self.note_var(t) {
            self.outer_writes.push(t);
        }
    }

    /// def d を使った（呼び出しか値）。d が入れ子の def なら覚える。
    pub(super) fn note_func(&mut self, d: NodeId, span: Span) {
        let (Some(&(parent, _)), Owner::Def(cur)) = (self.nested.get(&d), self.cx.owner) else {
            return;
        };
        self.edges.push((cur, d));
        if parent == cur {
            // 値のない型注釈で作っただけの変数には、まだ値が入っていない（Python では NameError）。
            let seen = self
                .own_temps()
                .into_iter()
                .filter(|&t| !self.unassigned.contains(&self.find(t)))
                .collect();
            self.outer_refs.push((d, span, seen));
        }
    }

    /// 外側の関数（入れ子の def から見て）を、内の関数から外へ探す。それぞれの関数では、def 文の
    /// 位置で見えていたブロックを内から外へ見て、なければ、ブロックを出た名前か、エラーを出した
    /// 名前かを見る。
    pub(super) fn outer_lookup(&self, name: &str) -> Outer {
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

    /// name が def かクラスの名前（モジュール直下の def とクラス、この関数の入れ子の def、外側の関数から
    /// 見える入れ子の def）か。そこへの代入は、定義し直しのエラー（`redefined`）にする。
    pub(super) fn func_named(&self, name: &str) -> bool {
        self.def_names.contains_key(name)
            || self.class_names.contains_key(name)
            || self.nested_func_named(name)
    }

    /// name が、この関数の入れ子の def か、外側の関数から見える入れ子の def の名前か。
    fn nested_func_named(&self, name: &str) -> bool {
        self.cx.nested_names.contains_key(name) || matches!(self.outer_lookup(name), Outer::Func(_))
    }

    /// `func_named` の名前への代入に出す文言。入れ子の def は、同じ名前のモジュール直下のクラスより
    /// 近いので、関数の文言にする。
    pub(super) fn redefined(&self, name: &str) -> String {
        if self.class_names.contains_key(name) && !self.nested_func_named(name) {
            msg::redefined_class(name)
        } else {
            msg::redefined_func(name)
        }
    }

    /// Python が文法エラーにする global・nonlocal の書き方を確かめ（R43・R45）、誤りのあった名前を
    /// 返す。`params` は関数の引数（モジュール直下では空）。名前ごとに診断は1つで、次の順に1つ目を
    /// 出す。`in_def` が false（モジュール直下）なら最後のものだけを見る（モジュール直下の nonlocal は
    /// `stmt` が nonlocal_unbound にし、global の型注釈は Python も通す）。
    /// - 引数の名前に global を書いた（最初の global の名前に。引数の nonlocal は `nonlocal_ident` が
    ///   nonlocal_unbound にする）。
    /// - 同じ関数で global と nonlocal の両方を書いた（後に書いた方の名前に）。
    /// - global・nonlocal と書いた名前に型注釈を書いた（値がなくても。最初の型注釈に）。
    /// - global・nonlocal の文より前に、同じ関数（かモジュール）でその名前を使った（読んでも
    ///   書いても。その文の名前に）。無名関数の本体、内包表記（最初の in の式を除く）、入れ子の def の
    ///   中は、Python と同じく数えない。
    pub(super) fn check_declarations(
        &mut self,
        body: &[Stmt],
        params: &[Param],
        names: &Names,
        in_def: bool,
    ) -> HashSet<String> {
        let mut decls: Vec<(&Ident, &'static str)> =
            names.global_idents.iter().map(|n| (*n, "global")).collect();
        if in_def {
            decls.extend(names.nonlocals.iter().map(|n| (*n, "nonlocal")));
        }
        let mut bad = HashSet::new();
        if decls.is_empty() {
            return bad;
        }
        decls.sort_by_key(|(n, _)| n.span.start);
        // 書いた名前ごとに、最初に使った位置。
        let declared: HashSet<&str> = decls.iter().map(|(n, _)| n.name.as_str()).collect();
        let mut first_use: HashMap<String, Span> = HashMap::new();
        let mut note = |name: &str, at: Span| {
            if declared.contains(name) {
                let e = first_use.entry(name.to_string()).or_insert(at);
                if at.start < e.start {
                    *e = at;
                }
            }
        };
        for (name, span) in &names.assigned {
            note(name, *span);
        }
        each_stmt_expr_in(body, &mut |e| scope_names(e, &mut note));
        for &(n, _) in &decls {
            let name = n.name.as_str();
            if bad.contains(name) {
                continue;
            }
            let same: Vec<&(&Ident, &str)> = decls.iter().filter(|(m, _)| m.name == name).collect();
            let other = same.iter().find(|(_, k)| *k != same[0].1);
            let annotated = names.annotated.iter().find(|(a, _)| a == name);
            let global = same.iter().find(|(_, k)| *k == "global");
            let param = params.iter().any(|p| p.name.name == name);
            let (detail, at) = if let (true, Some((m, _))) = (param, global) {
                (msg::detail_global_param(name), m.span)
            } else if let (true, Some((m, _))) = (in_def, other) {
                (msg::detail_global_and_nonlocal(name), m.span)
            } else if let (true, Some((_, at))) = (in_def, annotated) {
                (msg::detail_annotated_declaration(same[0].1, name), *at)
            } else if let Some(used) = first_use.get(name)
                && let Some((m, k)) = same.iter().find(|(m, _)| used.start < m.span.start)
            {
                (msg::detail_used_before_declaration(k, name), m.span)
            } else {
                continue;
            };
            self.error(msg::syntax(&detail), at);
            bad.insert(name.to_string());
        }
        bad
    }

    /// 関数の本体の `nonlocal x`（本体のどこに書いたものも、本体をたどる前に）。x は、外側の関数の
    /// 変数で、def 文の位置から見えるもの。今の関数の一番外のブロックに、その変数として置く
    /// （新しい変数は作らない）。なければ nonlocal_unbound を出し、x は以降何も言わない名前にする。
    pub(super) fn nonlocal_ident(&mut self, n: &Ident) {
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

    /// 関数 parent の本体の中の def。名前は今のブロックの入れ子の def にする（同じ関数のブロックで
    /// 見えている名前と同じなら、定義し直しのエラー）。既定値はここで解決し、本体は parent の本体の
    /// 後でたどる（`nested_bodies`）。
    pub(super) fn nested_def(&mut self, id: NodeId, f: &'a FuncDef, parent: NodeId) {
        let name = &f.name.name;
        match self.visible(name) {
            Some(Visible::Class(_)) => self.error(msg::redefined_class(name), f.name.span),
            Some(_) => self.error(msg::redefined_func(name), f.name.span),
            None => {
                self.res.refs.insert(f.name.id, Ref::Func(id));
                self.cur_scope()
                    .funcs
                    .insert(name.clone(), (id, f.name.span));
            }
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

    /// 今の関数の本体をたどり終えた後、その中の入れ子の def の本体をたどる（def 文の順）。
    pub(super) fn nested_bodies(&mut self) {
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
}

/// 式の中の、今の関数（かモジュール）のスコープの名前を f に渡す。無名関数の本体と、内包表記の
/// 最初の in の式より後は、Python では別のスコープなので入らない。
fn scope_names(e: &Expr, f: &mut dyn FnMut(&str, Span)) {
    match &e.kind {
        ExprKind::Name(n) => f(n, e.span),
        ExprKind::Lambda { .. } => {}
        ExprKind::ListComp { gens, .. }
        | ExprKind::SetComp { gens, .. }
        | ExprKind::GenExp { gens, .. }
        | ExprKind::DictComp { gens, .. } => {
            if let Some(g) = gens.first() {
                scope_names(&g.iter, f);
            }
        }
        _ => children(e, &mut |x| scope_names(x, f)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{errs, run, show};
    use super::super::*;
    use crate::syntax::ast::*;
    use std::collections::{HashMap, HashSet};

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
            vec!["g を定義する前に使っています（3行目で定義しています）"]
        );
        // 無名関数の中でも。変数の文言は変わらない。
        assert_eq!(
            errs("def f():\n  h = y => g()\n  def g():\n    return 1\n  return h(0)\n"),
            vec!["g を定義する前に使っています（3行目で定義しています）"]
        );
        assert_eq!(
            errs("def f():\n  print(x)\n  x = 1\n"),
            vec!["x はこの関数の変数です（3行目で代入しています）"]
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

    #[test]
    fn bare_annotation_does_not_assign() {
        // 値のない型注釈は、入れ子の def から見て値を入れたことにならない（Python では NameError）。
        assert_eq!(
            errs("def f():\n  def g():\n    return len(a)\n  a: list[int]\n  print(g())\nf()\n"),
            vec!["a に値が入る前に g を使っています"]
        );
        assert_eq!(
            errs(
                "def f():\n  def g():\n    return len(a)\n  a: list[int]\n  a = [1]\n  print(g())\nf()\n"
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(
                "def f():\n  def g():\n    return len(a)\n  a: list[int] = []\n  print(g())\nf()\n"
            ),
            Vec::<String>::new()
        );
        // if のすべての枝で作っても、値のない枝があれば値は入っていない。
        assert_eq!(
            errs(
                "def f(c):\n  def g():\n    return n\n  if c:\n    n = 1\n  else:\n    n: int\n  print(g())\nf(True)\n"
            ),
            vec!["n に値が入る前に g を使っています"]
        );
    }

    #[test]
    fn declarations_python_rejects() {
        let syntax = |d: &str| vec![format!("書き方が正しくありません：{d}")];
        // nonlocal より前に使う（読む・書く）。
        assert_eq!(
            errs("def f():\n  x = 1\n  def g():\n    print(x)\n    nonlocal x\n    x = 2\n  g()\n"),
            syntax("nonlocal x より前に x を使っています")
        );
        assert_eq!(
            errs("def f():\n  x = 1\n  def g():\n    x = 3\n    nonlocal x\n  g()\n"),
            syntax("nonlocal x より前に x を使っています")
        );
        // global と nonlocal の両方（どちらが先でも）。
        assert_eq!(
            errs(
                "x = 0\ndef f():\n  x = 1\n  def g():\n    global x\n    nonlocal x\n    x = 2\n  g()\n"
            ),
            syntax("x に global と nonlocal の両方を書いています")
        );
        assert_eq!(
            errs(
                "x = 0\ndef f():\n  x = 1\n  def g():\n    nonlocal x\n    global x\n    x = 2\n  g()\n"
            ),
            syntax("x に global と nonlocal の両方を書いています")
        );
        // 型注釈（値があってもなくても、nonlocal の前でも後でも）。
        assert_eq!(
            errs("def f():\n  x = 1\n  def g():\n    nonlocal x\n    x: int = 5\n  g()\n"),
            syntax("nonlocal の x には型注釈を書けません")
        );
        assert_eq!(
            errs("def f():\n  x = 1\n  def g():\n    x: int = 5\n    nonlocal x\n  g()\n"),
            syntax("nonlocal の x には型注釈を書けません")
        );
        assert_eq!(
            errs("def f():\n  x = 1\n  def g():\n    nonlocal x\n    x: int\n  g()\n"),
            syntax("nonlocal の x には型注釈を書けません")
        );
        // global も同じ。モジュール直下でも、2つ目の global の前に使っても。
        assert_eq!(
            errs("x = 0\ndef f():\n  print(x)\n  global x\n  x = 1\nf()\n"),
            syntax("global x より前に x を使っています")
        );
        assert_eq!(
            errs("x = 1\nprint(x)\nglobal x\n"),
            syntax("global x より前に x を使っています")
        );
        assert_eq!(
            errs("x = 0\ndef f():\n  global x\n  print(x)\n  global x\nf()\n"),
            syntax("global x より前に x を使っています")
        );
        assert_eq!(
            errs("x = [0]\ndef f():\n  a = [y for y in x]\n  global x\n  return a\nprint(f())\n"),
            syntax("global x より前に x を使っています")
        );
        assert_eq!(
            errs("x = 0\ndef f():\n  s = f\"{x}\"\n  global x\n  return s\nprint(f())\n"),
            syntax("global x より前に x を使っています")
        );
        assert_eq!(
            errs("x = 0\ndef f():\n  global x\n  x: int = 5\nf()\n"),
            syntax("global の x には型注釈を書けません")
        );
        // 引数に global（モジュール直下の def と入れ子の def）。
        assert_eq!(
            errs("x = 5\ndef f(x):\n  global x\n  print(x)\nf(1)\n"),
            syntax("引数 x に global を書いています")
        );
        assert_eq!(
            errs(
                "x = 5\ndef f():\n  def g(x):\n    global x\n    return x\n  return g(1)\nprint(f())\n"
            ),
            syntax("引数 x に global を書いています")
        );
        // Python が通すもの：無名関数・内包表記の中・入れ子の def の中で前に使う、モジュール直下の
        // global の型注釈。
        assert_eq!(
            errs("x = 0\ndef f():\n  h = y => x\n  global x\n  x = 1\n  return h(0)\nprint(f())\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(
                "x = 0\ndef f():\n  a = [x for _ in range(2)]\n  global x\n  return a\nprint(f())\n"
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            errs(
                "x = 0\ndef f():\n  def g():\n    return x\n  global x\n  x = 1\n  return g()\nprint(f())\n"
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            errs("global x\nx: int = 1\nprint(x)\n"),
            Vec::<String>::new()
        );
    }
}
