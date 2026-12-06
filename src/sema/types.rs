//! 型の表現と単一化。変数の束縛と、束縛した場所を TypeStore が持つ。

use crate::source::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TyVar(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Var(TyVar),
    Int,
    Float,
    Bool,
    Str,
    None,
    Tuple(Vec<Type>),
    List(Box<Type>),
    Dict(Box<Type>, Box<Type>),
    Set(Box<Type>),
    /// 長さの決まらないタプル（`tuple(a)`、`tuple[int, ...]`）。
    VarTuple(Box<Type>),
    /// 関数の値。引数の型と戻り値の型。
    Func(Vec<Type>, Box<Type>),
    /// その場で使う繰り返し（map の結果など）。要素の型。
    Iter(Box<Type>),
    /// クラスのオブジェクト。番号は `Resolution::classes` の番号。
    Class(usize),
}

impl Type {
    pub fn list(t: Type) -> Type {
        Type::List(Box::new(t))
    }
    pub fn dict(k: Type, v: Type) -> Type {
        Type::Dict(Box::new(k), Box::new(v))
    }
    pub fn set(t: Type) -> Type {
        Type::Set(Box::new(t))
    }
    pub fn var_tuple(t: Type) -> Type {
        Type::VarTuple(Box::new(t))
    }
    pub fn func(params: Vec<Type>, ret: Type) -> Type {
        Type::Func(params, Box::new(ret))
    }
    pub fn iter(t: Type) -> Type {
        Type::Iter(Box::new(t))
    }
}

/// 単一化の失敗。どちらも zonk 済み。
#[derive(Clone, Debug, PartialEq)]
pub struct UnifyError {
    pub left: Type,
    pub right: Type,
}

#[derive(Default)]
pub struct TypeStore {
    bindings: Vec<Option<Type>>,
    origins: Vec<Option<Span>>,
    /// クラスの名前（`Type::Class` の番号の順）。`display` が使う。
    pub class_names: Vec<String>,
}

impl TypeStore {
    pub fn new() -> TypeStore {
        TypeStore::default()
    }

    pub fn fresh(&mut self) -> Type {
        let id = self.bindings.len() as u32;
        self.bindings.push(None);
        self.origins.push(None);
        Type::Var(TyVar(id))
    }

    /// 先頭の変数をたどる。
    pub fn resolve(&self, t: &Type) -> Type {
        let mut cur = t.clone();
        while let Type::Var(v) = cur {
            match &self.bindings[v.0 as usize] {
                Some(next) => cur = next.clone(),
                None => return Type::Var(v),
            }
        }
        cur
    }

    /// 中まで置き換える。決まっていない変数は残す。
    pub fn zonk(&self, t: &Type) -> Type {
        match self.resolve(t) {
            Type::Tuple(items) => Type::Tuple(items.iter().map(|i| self.zonk(i)).collect()),
            Type::List(t) => Type::list(self.zonk(&t)),
            Type::Dict(k, v) => Type::dict(self.zonk(&k), self.zonk(&v)),
            Type::Set(t) => Type::set(self.zonk(&t)),
            Type::VarTuple(t) => Type::var_tuple(self.zonk(&t)),
            Type::Func(ps, r) => {
                Type::func(ps.iter().map(|p| self.zonk(p)).collect(), self.zonk(&r))
            }
            Type::Iter(t) => Type::iter(self.zonk(&t)),
            other => other,
        }
    }

    pub fn unify(&mut self, a: &Type, b: &Type, at: Span) -> Result<(), UnifyError> {
        let mut trail = Vec::new();
        let result = self.unify_inner(a, b, at, &mut trail);
        if result.is_err() {
            // 途中まで束縛した分だけを戻す。
            for v in trail {
                self.bindings[v.0 as usize] = None;
                self.origins[v.0 as usize] = None;
            }
        }
        result.map_err(|_| UnifyError {
            left: self.zonk(a),
            right: self.zonk(b),
        })
    }

    fn unify_inner(
        &mut self,
        a: &Type,
        b: &Type,
        at: Span,
        trail: &mut Vec<TyVar>,
    ) -> Result<(), ()> {
        let a = self.resolve(a);
        let b = self.resolve(b);
        match (&a, &b) {
            (Type::Var(x), Type::Var(y)) if x == y => Ok(()),
            (Type::Var(x), other) | (other, Type::Var(x)) => {
                if self.occurs(*x, other) {
                    return Err(());
                }
                self.bindings[x.0 as usize] = Some(other.clone());
                self.origins[x.0 as usize] = Some(at);
                trail.push(*x);
                Ok(())
            }
            (Type::Int, Type::Int)
            | (Type::Float, Type::Float)
            | (Type::Bool, Type::Bool)
            | (Type::Str, Type::Str)
            | (Type::None, Type::None) => Ok(()),
            (Type::Class(x), Type::Class(y)) if x == y => Ok(()),
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys) {
                    self.unify_inner(x, y, at, trail)?;
                }
                Ok(())
            }
            (Type::List(x), Type::List(y))
            | (Type::Set(x), Type::Set(y))
            | (Type::VarTuple(x), Type::VarTuple(y))
            | (Type::Iter(x), Type::Iter(y)) => self.unify_inner(x, y, at, trail),
            (Type::Dict(k1, v1), Type::Dict(k2, v2)) => {
                self.unify_inner(k1, k2, at, trail)?;
                self.unify_inner(v1, v2, at, trail)
            }
            (Type::Func(p1, r1), Type::Func(p2, r2)) if p1.len() == p2.len() => {
                for (x, y) in p1.iter().zip(p2) {
                    self.unify_inner(x, y, at, trail)?;
                }
                self.unify_inner(r1, r2, at, trail)
            }
            _ => Err(()),
        }
    }

    fn occurs(&self, v: TyVar, t: &Type) -> bool {
        match self.resolve(t) {
            Type::Var(w) => v == w,
            Type::Tuple(items) => items.iter().any(|i| self.occurs(v, i)),
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => self.occurs(v, &t),
            Type::Dict(k, val) => self.occurs(v, &k) || self.occurs(v, &val),
            Type::Func(ps, r) => ps.iter().any(|p| self.occurs(v, p)) || self.occurs(v, &r),
            _ => false,
        }
    }

    /// 変数の連鎖をたどり、最後に非変数の型へ束縛した場所を返す。
    pub fn origin(&self, t: &Type) -> Option<Span> {
        let &Type::Var(mut v) = t else { return None };
        loop {
            match &self.bindings[v.0 as usize] {
                Some(Type::Var(next)) => v = *next,
                Some(_) => return self.origins[v.0 as usize],
                None => return None,
            }
        }
    }

    pub fn is_resolved(&self, t: &Type) -> bool {
        match self.resolve(t) {
            Type::Var(_) => false,
            Type::Tuple(items) => items.iter().all(|i| self.is_resolved(i)),
            Type::List(t) | Type::Set(t) | Type::VarTuple(t) | Type::Iter(t) => {
                self.is_resolved(&t)
            }
            Type::Dict(k, v) => self.is_resolved(&k) && self.is_resolved(&v),
            Type::Func(ps, r) => ps.iter().all(|p| self.is_resolved(p)) && self.is_resolved(&r),
            _ => true,
        }
    }

    pub fn display(&self, t: &Type) -> String {
        match self.resolve(t) {
            Type::Var(_) => "?".into(),
            Type::Int => "int".into(),
            Type::Float => "float".into(),
            Type::Bool => "bool".into(),
            Type::Str => "str".into(),
            Type::None => "None".into(),
            Type::Tuple(items) => {
                let inner: Vec<String> = items.iter().map(|i| self.display(i)).collect();
                format!("tuple[{}]", inner.join(", "))
            }
            Type::List(t) => format!("list[{}]", self.display(&t)),
            Type::Dict(k, v) => format!("dict[{}, {}]", self.display(&k), self.display(&v)),
            Type::Set(t) => format!("set[{}]", self.display(&t)),
            Type::VarTuple(t) => format!("tuple[{}, ...]", self.display(&t)),
            Type::Func(ps, r) => {
                let ps: Vec<String> = ps.iter().map(|p| self.display(p)).collect();
                format!("({}) => {}", ps.join(", "), self.display(&r))
            }
            Type::Iter(t) => format!("Iterator[{}]", self.display(&t)),
            Type::Class(c) => match self.class_names.get(c) {
                Some(name) => name.clone(),
                None => format!("class#{c}"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_scenario() {
        let mut s = TypeStore::new();
        let a = s.fresh();
        s.unify(&a, &Type::Int, Span::new(3, 4)).unwrap();
        assert_eq!(s.display(&a), "int");
        assert_eq!(s.origin(&a), Some(Span::new(3, 4)));
        let b = s.fresh();
        s.unify(
            &Type::Tuple(vec![b.clone(), Type::Str]),
            &Type::Tuple(vec![Type::Float, Type::Str]),
            Span::default(),
        )
        .unwrap();
        assert_eq!(s.display(&b), "float");
        let e = s
            .unify(&Type::Int, &Type::Str, Span::default())
            .unwrap_err();
        assert_eq!(
            (s.display(&e.left), s.display(&e.right)),
            ("int".into(), "str".into())
        );
        let c = s.fresh();
        assert!(
            s.unify(&c, &Type::Tuple(vec![c.clone()]), Span::default())
                .is_err()
        );
        assert_eq!(s.display(&Type::Tuple(vec![Type::Int])), "tuple[int]");
    }

    #[test]
    fn failed_tuple_unify_rolls_back() {
        let mut s = TypeStore::new();
        let a = s.fresh();
        let l = Type::Tuple(vec![a.clone(), Type::Int]);
        let r = Type::Tuple(vec![Type::Str, Type::Float]);
        assert!(s.unify(&l, &r, Span::default()).is_err());
        assert_eq!(s.resolve(&a), a);
        assert_eq!(s.origin(&a), None);
    }

    #[test]
    fn occurs_check_leaves_store_unchanged() {
        let mut s = TypeStore::new();
        let c = s.fresh();
        let e = s
            .unify(&c, &Type::Tuple(vec![c.clone()]), Span::default())
            .unwrap_err();
        assert_eq!(e.left, c);
        assert_eq!(s.resolve(&c), c);
    }

    #[test]
    fn var_var_then_bind() {
        let mut s = TypeStore::new();
        let a = s.fresh();
        let b = s.fresh();
        s.unify(&a, &a, Span::default()).unwrap();
        assert_eq!(s.resolve(&a), a);
        s.unify(&a, &b, Span::new(1, 2)).unwrap();
        assert_eq!(s.origin(&a), None);
        s.unify(&b, &Type::Bool, Span::new(5, 6)).unwrap();
        assert_eq!(s.display(&a), "bool");
        assert_eq!(s.display(&b), "bool");
        assert_eq!(s.origin(&a), Some(Span::new(5, 6)));
        assert_eq!(s.origin(&Type::Int), None);
    }

    #[test]
    fn tuple_length_mismatch() {
        let mut s = TypeStore::new();
        let l = Type::Tuple(vec![Type::Int]);
        let r = Type::Tuple(vec![Type::Int, Type::Int]);
        assert!(s.unify(&l, &r, Span::default()).is_err());
    }

    #[test]
    fn display_and_is_resolved() {
        let mut s = TypeStore::new();
        let a = s.fresh();
        assert_eq!(s.display(&a), "?");
        let t = Type::Tuple(vec![
            Type::Int,
            Type::Tuple(vec![Type::Str, Type::None]),
            a.clone(),
        ]);
        assert_eq!(s.display(&t), "tuple[int, tuple[str, None], ?]");
        assert!(!s.is_resolved(&t));
        s.unify(&a, &Type::Bool, Span::default()).unwrap();
        assert!(s.is_resolved(&t));
        assert_eq!(s.zonk(&a), Type::Bool);
    }

    #[test]
    fn container_and_function_types() {
        let mut s = TypeStore::new();
        let sp = Span::default();
        let a = s.fresh();
        s.unify(&Type::list(a.clone()), &Type::list(Type::Int), sp)
            .unwrap();
        assert_eq!(s.display(&a), "int");
        assert_eq!(
            s.display(&Type::dict(Type::Str, Type::list(Type::Int))),
            "dict[str, list[int]]"
        );
        assert_eq!(s.display(&Type::set(Type::Int)), "set[int]");
        assert_eq!(s.display(&Type::var_tuple(Type::Int)), "tuple[int, ...]");
        assert_eq!(
            s.display(&Type::func(vec![Type::Int, Type::Str], Type::Bool)),
            "(int, str) => bool"
        );
        assert_eq!(s.display(&Type::func(vec![], Type::Int)), "() => int");
        assert_eq!(s.display(&Type::iter(Type::Int)), "Iterator[int]");
        assert!(
            s.unify(&Type::list(Type::Int), &Type::set(Type::Int), sp)
                .is_err()
        );
        assert!(
            s.unify(
                &Type::var_tuple(Type::Int),
                &Type::Tuple(vec![Type::Int]),
                sp
            )
            .is_err()
        );
        assert!(
            s.unify(
                &Type::func(vec![Type::Int], Type::Int),
                &Type::func(vec![], Type::Int),
                sp
            )
            .is_err()
        );
        let c = s.fresh();
        assert!(s.unify(&c, &Type::list(c.clone()), sp).is_err());
    }

    #[test]
    fn class_types() {
        let mut s = TypeStore::new();
        s.class_names = vec!["P".into(), "Q".into()];
        let sp = Span::default();
        let a = s.fresh();
        s.unify(&Type::list(a.clone()), &Type::list(Type::Class(1)), sp)
            .unwrap();
        assert_eq!(s.display(&a), "Q");
        assert_eq!(
            s.display(&Type::Tuple(vec![Type::Class(0), Type::Int])),
            "tuple[P, int]"
        );
        assert!(s.unify(&Type::Class(0), &Type::Class(0), sp).is_ok());
        assert!(s.unify(&Type::Class(0), &Type::Class(1), sp).is_err());
        assert!(s.unify(&Type::Class(0), &Type::Int, sp).is_err());
        assert!(s.is_resolved(&Type::Class(0)));
    }
}
