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
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys) {
                    self.unify_inner(x, y, at, trail)?;
                }
                Ok(())
            }
            _ => Err(()),
        }
    }

    fn occurs(&self, v: TyVar, t: &Type) -> bool {
        match self.resolve(t) {
            Type::Var(w) => v == w,
            Type::Tuple(items) => items.iter().any(|i| self.occurs(v, i)),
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
}
