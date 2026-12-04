//! Types, interned in a [`TyCtx`] (DESIGN.md §3.1, §6.2).

use rustc_hash::FxHashMap;

use crate::hir::{DefId, DefKind, Hir};

/// An interned type. Two equal types always have the same id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TyId(u32);

impl TyId {
    fn index(self) -> usize {
        // A u32 always fits in usize on the 32- and 64-bit targets the compiler supports.
        self.0 as usize
    }
}

/// What a type is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TyKind {
    /// `{error}`: the type of something already reported. It's compatible with every type, so
    /// it never causes another diagnostic.
    Error,
    /// The type of `return`, `break`, `continue` and `panic(…)`; a subtype of every type.
    Never,
    /// No value: the result of procedures.
    Unit,
    /// The type of the `nil` literal, a subtype of every `T?`.
    Nil,
    /// The top type, only written in declaration files.
    Unknown,
    Bool,
    Int,
    Number,
    String,
    /// `T?`. The inner type is never nullable itself.
    Nullable(TyId),
    Array(TyId),
    MutArray(TyId),
    Map(TyId, TyId),
    MutMap(TyId, TyId),
    /// A user or extern class, or an interface.
    Adt {
        /// The class or interface.
        def: DefId,
        /// Its type arguments.
        args: Vec<TyId>,
    },
    /// A type parameter of an extern class or function.
    Param(DefId),
    /// `fn(A, B) yields -> R`.
    Fn {
        /// The parameter types.
        params: Vec<TyId>,
        /// The result type, `Unit` for a procedure.
        ret: TyId,
        /// Whether calling it yields.
        yields: bool,
    },
    /// The types a type parameter pack stands for. It only appears as the last type argument of
    /// a class with a pack (`Signal<A, B>` holds `Pack([A, B])`), and as the result of a call to
    /// a function declared `-> ..T`, before the checker unpacks it.
    Pack(Vec<TyId>),
    /// `Result<T, E>` (§3.9). A side that is `Never` can't happen: `Result<T, Never>` is always
    /// `Ok`, which is what a smart cast after `is Ok` gives.
    Result {
        /// The success type, `Unit` when there's no value.
        ok: TyId,
        /// The error type.
        err: TyId,
    },
}

/// Owns every type of a compilation.
#[derive(Debug)]
pub struct TyCtx {
    kinds: Vec<TyKind>,
    ids: FxHashMap<TyKind, TyId>,
    /// `{error}`.
    pub error: TyId,
    /// `Never`.
    pub never: TyId,
    /// `Unit`.
    pub unit: TyId,
    /// The `nil` literal's type.
    pub nil: TyId,
    /// `Unknown`.
    pub unknown: TyId,
    /// `Bool`.
    pub bool: TyId,
    /// `Int`.
    pub int: TyId,
    /// `Number`.
    pub number: TyId,
    /// `String`.
    pub string: TyId,
}

impl Default for TyCtx {
    fn default() -> Self {
        Self::new()
    }
}

impl TyCtx {
    /// Creates a context holding the primitive types.
    pub fn new() -> Self {
        let placeholder = TyId(0);
        let mut tcx = Self {
            kinds: Vec::new(),
            ids: FxHashMap::default(),
            error: placeholder,
            never: placeholder,
            unit: placeholder,
            nil: placeholder,
            unknown: placeholder,
            bool: placeholder,
            int: placeholder,
            number: placeholder,
            string: placeholder,
        };
        tcx.error = tcx.intern(TyKind::Error);
        tcx.never = tcx.intern(TyKind::Never);
        tcx.unit = tcx.intern(TyKind::Unit);
        tcx.nil = tcx.intern(TyKind::Nil);
        tcx.unknown = tcx.intern(TyKind::Unknown);
        tcx.bool = tcx.intern(TyKind::Bool);
        tcx.int = tcx.intern(TyKind::Int);
        tcx.number = tcx.intern(TyKind::Number);
        tcx.string = tcx.intern(TyKind::String);
        tcx
    }

    /// Returns the id of `kind`, adding it if it's new.
    pub fn intern(&mut self, kind: TyKind) -> TyId {
        if let Some(&id) = self.ids.get(&kind) {
            return id;
        }
        let id = TyId(u32::try_from(self.kinds.len()).expect("fewer than 2^32 types"));
        self.kinds.push(kind.clone());
        self.ids.insert(kind, id);
        id
    }

    /// Returns what a type is.
    ///
    /// # Panics
    ///
    /// Panics if `ty` came from another context.
    pub fn kind(&self, ty: TyId) -> &TyKind {
        &self.kinds[ty.index()]
    }

    /// `ty?`. `T??` is `T?`, `{error}?` is `{error}`, and `Never?` is the type of `nil`.
    pub fn nullable(&mut self, ty: TyId) -> TyId {
        match self.kind(ty) {
            TyKind::Nullable(_) | TyKind::Nil | TyKind::Error | TyKind::Unknown => ty,
            TyKind::Never => self.nil,
            _ => self.intern(TyKind::Nullable(ty)),
        }
    }

    /// The type without its `?`: `T` for `T?`, and `ty` itself otherwise.
    pub fn non_null(&self, ty: TyId) -> TyId {
        match *self.kind(ty) {
            TyKind::Nullable(inner) => inner,
            _ => ty,
        }
    }

    /// Whether `nil` is a value of the type.
    pub fn is_nullable(&self, ty: TyId) -> bool {
        matches!(self.kind(ty), TyKind::Nullable(_) | TyKind::Nil)
    }

    /// Whether the type is `{error}`.
    pub fn is_error(&self, ty: TyId) -> bool {
        matches!(self.kind(ty), TyKind::Error)
    }

    /// Whether the type is `Int` or `Number`.
    pub fn is_numeric(&self, ty: TyId) -> bool {
        matches!(self.kind(ty), TyKind::Int | TyKind::Number)
    }

    /// Replaces type parameters by the types `subst` maps them to.
    pub fn subst(&mut self, ty: TyId, subst: &[(DefId, TyId)]) -> TyId {
        if subst.is_empty() {
            return ty;
        }
        match self.kind(ty).clone() {
            TyKind::Param(def) => subst
                .iter()
                .find(|(param, _)| *param == def)
                .map_or(ty, |&(_, arg)| arg),
            TyKind::Nullable(inner) => {
                let inner = self.subst(inner, subst);
                self.nullable(inner)
            }
            TyKind::Array(elem) => {
                let elem = self.subst(elem, subst);
                self.intern(TyKind::Array(elem))
            }
            TyKind::MutArray(elem) => {
                let elem = self.subst(elem, subst);
                self.intern(TyKind::MutArray(elem))
            }
            TyKind::Map(key, value) => {
                let key = self.subst(key, subst);
                let value = self.subst(value, subst);
                self.intern(TyKind::Map(key, value))
            }
            TyKind::MutMap(key, value) => {
                let key = self.subst(key, subst);
                let value = self.subst(value, subst);
                self.intern(TyKind::MutMap(key, value))
            }
            TyKind::Adt { def, args } => {
                let args = args.iter().map(|&arg| self.subst(arg, subst)).collect();
                self.intern(TyKind::Adt { def, args })
            }
            TyKind::Fn {
                params,
                ret,
                yields,
            } => {
                // A pack spread into the parameters, `fn(..T)`, becomes one parameter per type.
                let mut new_params = Vec::with_capacity(params.len());
                for param in params {
                    let param = self.subst(param, subst);
                    match self.kind(param) {
                        TyKind::Pack(types) => new_params.extend(types.iter().copied()),
                        _ => new_params.push(param),
                    }
                }
                let ret = self.subst(ret, subst);
                self.intern(TyKind::Fn {
                    params: new_params,
                    ret,
                    yields,
                })
            }
            TyKind::Pack(types) => {
                let types = types.iter().map(|&ty| self.subst(ty, subst)).collect();
                self.intern(TyKind::Pack(types))
            }
            TyKind::Result { ok, err } => {
                let ok = self.subst(ok, subst);
                let err = self.subst(err, subst);
                self.result(ok, err)
            }
            _ => ty,
        }
    }

    /// `Result<ok, err>`.
    pub fn result(&mut self, ok: TyId, err: TyId) -> TyId {
        self.intern(TyKind::Result { ok, err })
    }

    /// The success and error types of a `Result`.
    pub fn result_sides(&self, ty: TyId) -> Option<(TyId, TyId)> {
        match *self.kind(ty) {
            TyKind::Result { ok, err } => Some((ok, err)),
            _ => None,
        }
    }

    /// Whether the type is a `Result`.
    pub fn is_result(&self, ty: TyId) -> bool {
        matches!(self.kind(ty), TyKind::Result { .. })
    }

    /// The types of a class's type arguments, with a trailing pack spread out: `Signal<A, B>`
    /// gives `[A, B]`.
    pub fn flat_args(&self, args: &[TyId]) -> Vec<TyId> {
        let mut flat = Vec::with_capacity(args.len());
        for &arg in args {
            match self.kind(arg) {
                TyKind::Pack(types) => flat.extend(types.iter().copied()),
                _ => flat.push(arg),
            }
        }
        flat
    }

    /// Whether every value of `sub` is a value of `sup` (§3.2). `{error}` is compatible both
    /// ways.
    pub fn is_subtype(&self, hir: &Hir, sub: TyId, sup: TyId) -> bool {
        if sub == sup {
            return true;
        }
        match (self.kind(sub), self.kind(sup)) {
            (TyKind::Error, _) | (_, TyKind::Error) | (TyKind::Never, _) => true,
            // `Unit` has no value, so it can't be passed where any value is accepted.
            (TyKind::Unit, _) => false,
            (_, TyKind::Unknown) => true,
            (TyKind::Nil, TyKind::Nullable(_)) => true,
            (TyKind::Nullable(a), TyKind::Nullable(b)) => self.is_subtype(hir, *a, *b),
            (_, TyKind::Nullable(b)) => self.is_subtype(hir, sub, *b),
            (TyKind::Int, TyKind::Number) => true,
            (TyKind::Array(a) | TyKind::MutArray(a), TyKind::Array(b)) => {
                self.is_subtype(hir, *a, *b)
            }
            (TyKind::Map(ka, va) | TyKind::MutMap(ka, va), TyKind::Map(kb, vb)) => {
                ka == kb && self.is_subtype(hir, *va, *vb)
            }
            // The type arguments of an extern generic class, such as `Signal<Player>`, must
            // match exactly.
            (
                TyKind::Adt {
                    def: a,
                    args: a_args,
                },
                TyKind::Adt {
                    def: b,
                    args: b_args,
                },
            ) if a == b => {
                a_args.len() == b_args.len()
                    && a_args
                        .iter()
                        .zip(b_args)
                        .all(|(&x, &y)| self.is_equivalent(hir, x, y))
            }
            (TyKind::Adt { def: a, .. }, TyKind::Adt { def: b, .. }) => {
                is_nominal_subtype(hir, *a, *b)
            }
            (TyKind::Pack(a), TyKind::Pack(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|(&x, &y)| self.is_equivalent(hir, x, y))
            }
            // Both sides are covariant: `Result<Int, Frozen>` is a `Result<Number, BankError>`.
            (
                TyKind::Result {
                    ok: sub_ok,
                    err: sub_err,
                },
                TyKind::Result {
                    ok: sup_ok,
                    err: sup_err,
                },
            ) => self.is_subtype(hir, *sub_ok, *sup_ok) && self.is_subtype(hir, *sub_err, *sup_err),
            // Parameters are contravariant and the result covariant. A function that doesn't
            // yield can stand in for one that may, but not the other way round. A result is never
            // dropped: `fn() -> Int` isn't a `fn()`.
            (
                TyKind::Fn {
                    params: sub_params,
                    ret: sub_ret,
                    yields: sub_yields,
                },
                TyKind::Fn {
                    params: sup_params,
                    ret: sup_ret,
                    yields: sup_yields,
                },
            ) => {
                (!sub_yields || *sup_yields)
                    && sub_params.len() == sup_params.len()
                    && sub_params
                        .iter()
                        .zip(sup_params)
                        .all(|(&sub_param, &sup_param)| self.is_subtype(hir, sup_param, sub_param))
                    && self.is_subtype(hir, *sub_ret, *sup_ret)
            }
            _ => false,
        }
    }

    /// Whether each type is a subtype of the other.
    fn is_equivalent(&self, hir: &Hir, a: TyId, b: TyId) -> bool {
        self.is_subtype(hir, a, b) && self.is_subtype(hir, b, a)
    }

    /// The least upper bound of two types (§3.3), or `None` when there's no unique one.
    pub fn join(&mut self, hir: &Hir, a: TyId, b: TyId) -> Option<TyId> {
        if self.is_subtype(hir, a, b) {
            return Some(b);
        }
        if self.is_subtype(hir, b, a) {
            return Some(a);
        }
        if self.is_nullable(a) || self.is_nullable(b) {
            let joined = match (self.kind(a), self.kind(b)) {
                (TyKind::Nil, _) => Some(self.non_null(b)),
                (_, TyKind::Nil) => Some(self.non_null(a)),
                _ => {
                    let (a, b) = (self.non_null(a), self.non_null(b));
                    self.join(hir, a, b)
                }
            }?;
            return Some(self.nullable(joined));
        }
        match (self.kind(a).clone(), self.kind(b).clone()) {
            (TyKind::Array(x) | TyKind::MutArray(x), TyKind::Array(y) | TyKind::MutArray(y)) => {
                let elem = self.join(hir, x, y)?;
                Some(self.intern(TyKind::Array(elem)))
            }
            (
                TyKind::Map(ka, va) | TyKind::MutMap(ka, va),
                TyKind::Map(kb, vb) | TyKind::MutMap(kb, vb),
            ) if ka == kb => {
                let value = self.join(hir, va, vb)?;
                Some(self.intern(TyKind::Map(ka, value)))
            }
            (
                TyKind::Result {
                    ok: ok_a,
                    err: err_a,
                },
                TyKind::Result {
                    ok: ok_b,
                    err: err_b,
                },
            ) => {
                let ok = self.join(hir, ok_a, ok_b)?;
                let err = self.join(hir, err_a, err_b)?;
                Some(self.result(ok, err))
            }
            _ => None,
        }
    }

    /// Renders a type for messages: `Array<Int>`, `String?`, `{error}`.
    pub fn display(&self, hir: &Hir, ty: TyId) -> String {
        let show = |ty| self.display(hir, ty);
        match self.kind(ty) {
            TyKind::Error => "{error}".to_owned(),
            TyKind::Never => "Never".to_owned(),
            TyKind::Unit => "Unit".to_owned(),
            TyKind::Nil => "nil".to_owned(),
            TyKind::Unknown => "Unknown".to_owned(),
            TyKind::Bool => "Bool".to_owned(),
            TyKind::Int => "Int".to_owned(),
            TyKind::Number => "Number".to_owned(),
            TyKind::String => "String".to_owned(),
            TyKind::Nullable(inner) => format!("{}?", show(*inner)),
            TyKind::Array(elem) => format!("Array<{}>", show(*elem)),
            TyKind::MutArray(elem) => format!("MutArray<{}>", show(*elem)),
            TyKind::Map(key, value) => format!("Map<{}, {}>", show(*key), show(*value)),
            TyKind::MutMap(key, value) => format!("MutMap<{}, {}>", show(*key), show(*value)),
            TyKind::Adt { def, args } => {
                let args: Vec<String> = self.flat_args(args).into_iter().map(show).collect();
                if args.is_empty() {
                    hir.path(*def)
                } else {
                    format!("{}<{}>", hir.path(*def), args.join(", "))
                }
            }
            TyKind::Param(def) => hir.def(*def).name.clone(),
            TyKind::Fn {
                params,
                ret,
                yields,
            } => {
                let params: Vec<String> = params.iter().map(|&param| show(param)).collect();
                let mut text = format!("fn({})", params.join(", "));
                if *yields {
                    text.push_str(" yields");
                }
                if *ret != self.unit {
                    text.push_str(" -> ");
                    text.push_str(&show(*ret));
                }
                text
            }
            TyKind::Pack(types) => {
                let types: Vec<String> = types.iter().map(|&ty| show(ty)).collect();
                format!("({})", types.join(", "))
            }
            TyKind::Result { ok, err } => format!("Result<{}, {}>", show(*ok), show(*err)),
        }
    }
}

/// Whether class or interface `sub` is `sup` or one of its subtypes (§3.2): a superclass, an
/// interface it or an ancestor implements, or an interface one of those extends.
pub fn is_nominal_subtype(hir: &Hir, sub: DefId, sup: DefId) -> bool {
    if sub == sup {
        return true;
    }
    // The built-in `Scope` is `Destroyable` (§3.14); declaration files can't say so.
    if hir.lang.scope == Some(sub) && hir.lang.destroyable == Some(sup) {
        return true;
    }
    match &hir.def(sub).kind {
        DefKind::Class(class) => {
            let via_impl = class.impls.iter().any(|&imp| match &hir.def(imp).kind {
                DefKind::Impl(imp) => imp.contract.is_some_and(|(contract, _)| {
                    matches!(hir.def(contract).kind, DefKind::Interface(_))
                        && is_nominal_subtype(hir, contract, sup)
                }),
                _ => false,
            });
            via_impl
                || class
                    .base
                    .is_some_and(|base| is_nominal_subtype(hir, base, sup))
        }
        DefKind::Interface(interface) => interface
            .supers
            .iter()
            .any(|&(parent, _)| is_nominal_subtype(hir, parent, sup)),
        _ => false,
    }
}

impl TyCtx {
    /// Whether the type is an array or map, or a nullable one.
    pub fn is_collection(&self, ty: TyId) -> bool {
        matches!(
            self.kind(self.non_null(ty)),
            TyKind::Array(_) | TyKind::MutArray(_) | TyKind::Map(..) | TyKind::MutMap(..)
        )
    }

    /// Whether two types have the same Luau type: `Int` and `Number` are both `number`, and the
    /// mutable collections are the same tables as the read-only ones.
    pub fn same_luau_shape(&self, a: TyId, b: TyId) -> bool {
        use TyKind::{Array, Int, Map, MutArray, MutMap, Nullable, Number};
        match (self.kind(a), self.kind(b)) {
            (Int | Number, Int | Number) => true,
            (Nullable(x), Nullable(y)) => self.same_luau_shape(*x, *y),
            (Array(x) | MutArray(x), Array(y) | MutArray(y)) => self.same_luau_shape(*x, *y),
            (Map(ka, va) | MutMap(ka, va), Map(kb, vb) | MutMap(kb, vb)) => {
                self.same_luau_shape(*ka, *kb) && self.same_luau_shape(*va, *vb)
            }
            (
                TyKind::Fn {
                    params: pa,
                    ret: ra,
                    ..
                },
                TyKind::Fn {
                    params: pb,
                    ret: rb,
                    ..
                },
            ) => {
                pa.len() == pb.len()
                    && pa.iter().zip(pb).all(|(&x, &y)| self.same_luau_shape(x, y))
                    && self.same_luau_shape(*ra, *rb)
            }
            (TyKind::Result { ok: oa, err: ea }, TyKind::Result { ok: ob, err: eb }) => {
                self.same_luau_shape(*oa, *ob) && self.same_luau_shape(*ea, *eb)
            }
            _ => a == b,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_and_nullable_collapse() {
        let mut tcx = TyCtx::new();
        let int_opt = tcx.nullable(tcx.int);
        assert_eq!(tcx.nullable(int_opt), int_opt);
        assert_eq!(tcx.intern(TyKind::Nullable(tcx.int)), int_opt);
        assert_eq!(tcx.nullable(tcx.never), tcx.nil);
        assert_eq!(tcx.non_null(int_opt), tcx.int);
    }

    #[test]
    fn subtyping_follows_the_collection_rules() {
        let hir = Hir::default();
        let mut tcx = TyCtx::new();
        let int = tcx.int;
        let number = tcx.number;
        let ints = tcx.intern(TyKind::Array(int));
        let mut_ints = tcx.intern(TyKind::MutArray(int));
        let numbers = tcx.intern(TyKind::Array(number));
        let mut_numbers = tcx.intern(TyKind::MutArray(number));
        assert!(tcx.is_subtype(&hir, mut_ints, ints));
        assert!(tcx.is_subtype(&hir, ints, numbers));
        assert!(tcx.is_subtype(&hir, mut_ints, numbers));
        assert!(!tcx.is_subtype(&hir, mut_ints, mut_numbers));
        assert!(!tcx.is_subtype(&hir, ints, mut_ints));
        let int_opt = tcx.nullable(int);
        assert!(tcx.is_subtype(&hir, tcx.nil, int_opt));
        assert!(tcx.is_subtype(&hir, int, int_opt));
        assert!(!tcx.is_subtype(&hir, int_opt, int));
        assert!(!tcx.is_subtype(&hir, tcx.unit, tcx.unknown));
    }

    #[test]
    fn function_types_are_contravariant_in_parameters() {
        let hir = Hir::default();
        let mut tcx = TyCtx::new();
        let (int, number, unit) = (tcx.int, tcx.number, tcx.unit);
        let mut func = |params: Vec<TyId>, ret: TyId, yields: bool| {
            tcx.intern(TyKind::Fn {
                params,
                ret,
                yields,
            })
        };
        let takes_number = func(vec![number], unit, false);
        let takes_int = func(vec![int], unit, false);
        let takes_int_yields = func(vec![int], unit, true);
        let gives_int = func(Vec::new(), int, false);
        let gives_number = func(Vec::new(), number, false);
        let procedure = func(Vec::new(), unit, false);
        let two_ints = func(vec![int, int], unit, false);
        assert!(tcx.is_subtype(&hir, takes_number, takes_int));
        assert!(!tcx.is_subtype(&hir, takes_int, takes_number));
        assert!(tcx.is_subtype(&hir, gives_int, gives_number));
        assert!(!tcx.is_subtype(&hir, gives_number, gives_int));
        assert!(tcx.is_subtype(&hir, takes_int, takes_int_yields));
        assert!(!tcx.is_subtype(&hir, takes_int_yields, takes_int));
        assert!(!tcx.is_subtype(&hir, gives_int, procedure));
        assert!(!tcx.is_subtype(&hir, takes_int, two_ints));
        assert_eq!(tcx.display(&hir, takes_int_yields), "fn(Int) yields");
        assert_eq!(tcx.display(&hir, gives_int), "fn() -> Int");
    }

    #[test]
    fn join_finds_the_least_upper_bound() {
        let hir = Hir::default();
        let mut tcx = TyCtx::new();
        let (int, number, string, nil, never) =
            (tcx.int, tcx.number, tcx.string, tcx.nil, tcx.never);
        assert_eq!(tcx.join(&hir, int, number), Some(number));
        assert_eq!(tcx.join(&hir, never, string), Some(string));
        let int_opt = tcx.nullable(int);
        assert_eq!(tcx.join(&hir, nil, int), Some(int_opt));
        assert_eq!(tcx.join(&hir, int, string), None);
        let mut_ints = tcx.intern(TyKind::MutArray(int));
        let mut_numbers = tcx.intern(TyKind::MutArray(number));
        let numbers = tcx.intern(TyKind::Array(number));
        assert_eq!(tcx.join(&hir, mut_ints, mut_numbers), Some(numbers));
    }
}
