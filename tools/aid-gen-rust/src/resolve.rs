//! Name resolution and lightweight type inference over the symbol index.
//!
//! Resolution follows Rust's rules closely enough for documentation:
//! `crate::`/`self::`/`super::` paths, items of the current module, `use`
//! imports (including renames and re-export chains), glob imports, and other
//! workspace crates by their code name. Anything that cannot be resolved with
//! certainty resolves to `None` — a missing call edge is better than a wrong one.

use std::collections::HashMap;

use syn::{GenericArgument, PathArguments, Type};

use crate::index::{Def, FnId, Index, ModId, Owner, TraitId, TypeId, TypeKind, UsePath};

/// An inferred type.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// A workspace type with its generic arguments.
    Local(TypeId, Vec<Ty>),
    /// A workspace trait (from `dyn Trait`, `impl Trait`, or a generic bound).
    Traits(Vec<TraitId>),
    /// A type outside the workspace, by last path segment (`Vec`, `Option`, `Arc`, …).
    Named(String, Vec<Ty>),
    Tuple(Vec<Ty>),
}

/// Context for resolving type syntax: the module it appears in, what `Self`
/// means, and the bounds of in-scope generic parameters.
#[derive(Clone)]
pub struct TyCtx {
    pub module: ModId,
    pub self_ty: Option<Ty>,
    pub generics: HashMap<String, Vec<TraitId>>,
}

const DEPTH: usize = 12;

impl Index {
    // ---------- path resolution ----------

    /// Look up `name` as seen from module `m`: own items, imports, globs,
    /// then workspace crates by code name.
    pub fn lookup(&self, m: ModId, name: &str, depth: usize) -> Vec<Def> {
        if depth > DEPTH {
            return vec![];
        }
        let module = &self.modules[m];
        if let Some(d) = module.defs.get(name) {
            if !d.is_empty() {
                return d.clone();
            }
        }
        if let Some(uses) = module.uses.get(name) {
            let mut out = Vec::new();
            for u in uses {
                out.extend(self.resolve_use(m, u, depth + 1));
            }
            if !out.is_empty() {
                return out;
            }
        }
        for g in &module.globs {
            for d in self.resolve_use(m, g, depth + 1) {
                if let Def::Mod(gm) = d {
                    if gm != m {
                        let r = self.lookup(gm, name, depth + 1);
                        if !r.is_empty() {
                            return r;
                        }
                    }
                }
                if let Def::Type(t) = d {
                    // `use Enum::*` — variants aren't callables; nothing to return.
                    let _ = t;
                }
            }
        }
        self.extern_crate(m, name).map(|c| vec![Def::Mod(self.crate_root[c])]).unwrap_or_default()
    }

    fn extern_crate(&self, m: ModId, name: &str) -> Option<usize> {
        let k = self.modules[m].krate;
        if name == self.crates[k].ident {
            return Some(k);
        }
        if let Some(pkg) = self.crates[k].deps.get(name) {
            if let Some(i) = self.crates.iter().position(|c| &c.name == pkg) {
                return Some(i);
            }
        }
        self.crate_by_ident.get(name).copied()
    }

    fn resolve_use(&self, m: ModId, u: &UsePath, depth: usize) -> Vec<Def> {
        if u.leading_colon {
            let Some(first) = u.segs.first() else { return vec![] };
            let Some(c) = self.crate_by_ident.get(first.as_str()) else { return vec![] };
            return self.walk_segments(vec![Def::Mod(self.crate_root[*c])], &u.segs[1..], depth);
        }
        self.resolve_segments(m, &u.segs, depth)
    }

    /// Resolve a path of plain identifiers from module `m`.
    pub fn resolve_segments(&self, m: ModId, segs: &[String], depth: usize) -> Vec<Def> {
        if segs.is_empty() || depth > DEPTH {
            return vec![];
        }
        let first = segs[0].as_str();
        let start = match first {
            "crate" => vec![Def::Mod(self.crate_root[self.modules[m].krate])],
            "self" => vec![Def::Mod(m)],
            "super" => match self.modules[m].parent {
                Some(p) => vec![Def::Mod(p)],
                None => return vec![],
            },
            _ => self.lookup(m, first, depth + 1),
        };
        self.walk_segments(start, &segs[1..], depth)
    }

    fn walk_segments(&self, mut cur: Vec<Def>, rest: &[String], depth: usize) -> Vec<Def> {
        for seg in rest {
            let mut next = Vec::new();
            for d in &cur {
                match *d {
                    Def::Mod(mm) => {
                        if seg == "super" {
                            if let Some(p) = self.modules[mm].parent {
                                next.push(Def::Mod(p));
                            }
                        } else if seg == "self" {
                            next.push(Def::Mod(mm));
                        } else {
                            next.extend(self.lookup(mm, seg, depth + 1));
                        }
                    }
                    Def::Type(t) => {
                        let t = self.alias_target(t, 0).unwrap_or(t);
                        if let Some(f) = self.method_of_type(t, seg) {
                            next.push(Def::Fn(f));
                        }
                    }
                    Def::Trait(tr) => {
                        if let Some(f) = self.method_of_trait(tr, seg, 0) {
                            next.push(Def::Fn(f));
                        }
                    }
                    _ => {}
                }
            }
            if next.is_empty() {
                return next;
            }
            cur = next;
        }
        cur
    }

    /// Follow `type A = B;` to the local type B (when B is local).
    pub fn alias_target(&self, t: TypeId, depth: usize) -> Option<TypeId> {
        let ti = &self.types[t];
        if ti.kind != TypeKind::Alias || depth > 4 {
            return Some(t);
        }
        let Some(Type::Path(p)) = &ti.alias else { return None };
        let segs: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
        for d in self.resolve_segments(ti.module, &segs, 0) {
            if let Def::Type(t2) = d {
                if t2 != t {
                    return self.alias_target(t2, depth + 1);
                }
            }
        }
        None
    }

    pub fn resolve_self_type(&self, m: ModId, ty: &Type) -> Option<TypeId> {
        let Type::Path(p) = ty else { return None };
        if p.qself.is_some() {
            return None;
        }
        let segs: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
        self.resolve_segments(m, &segs, 0).into_iter().find_map(|d| match d {
            Def::Type(t) => self.alias_target(t, 0),
            _ => None,
        })
    }

    pub fn resolve_trait_path(&self, m: ModId, path: &syn::Path) -> Option<TraitId> {
        let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        self.resolve_segments(m, &segs, 0).into_iter().find_map(|d| match d {
            Def::Trait(t) => Some(t),
            _ => None,
        })
    }

    // ---------- methods ----------

    pub fn method_of_type(&self, t: TypeId, name: &str) -> Option<FnId> {
        let ti = &self.types[t];
        if let Some(&f) = ti.method_by_name.get(name) {
            return Some(f);
        }
        // Default methods of implemented traits.
        for (tr, _) in &ti.traits {
            if let Some(tr) = tr {
                if let Some(f) = self.method_of_trait(*tr, name, 0) {
                    return Some(f);
                }
            }
        }
        None
    }

    pub fn method_of_trait(&self, tr: TraitId, name: &str, depth: usize) -> Option<FnId> {
        if depth > 6 {
            return None;
        }
        let t = &self.traits[tr];
        if let Some(&f) = t.method_by_name.get(name) {
            return Some(f);
        }
        t.super_ids.iter().find_map(|&s| self.method_of_trait(s, name, depth + 1))
    }

    /// Method `name` on a value of type `ty`, auto-dereferencing smart pointers.
    pub fn method_on(&self, ty: &Ty, name: &str) -> Option<FnId> {
        match ty {
            Ty::Local(t, _) => {
                let t = self.alias_target(*t, 0)?;
                self.method_of_type(t, name)
            }
            Ty::Traits(ts) => ts.iter().find_map(|&t| self.method_of_trait(t, name, 0)),
            Ty::Named(n, args) if is_deref_wrapper(n) => args.first().and_then(|a| self.method_on(a, name)),
            _ => None,
        }
    }

    // ---------- types ----------

    /// Resolve type syntax to an inferred type.
    pub fn resolve_ty(&self, ty: &Type, cx: &TyCtx) -> Option<Ty> {
        match ty {
            Type::Reference(r) => self.resolve_ty(&r.elem, cx),
            Type::Paren(p) => self.resolve_ty(&p.elem, cx),
            Type::Group(g) => self.resolve_ty(&g.elem, cx),
            Type::Ptr(p) => self.resolve_ty(&p.elem, cx),
            Type::Slice(s) => Some(Ty::Named("Vec".into(), vec![self.resolve_ty(&s.elem, cx).unwrap_or(unknown())])),
            Type::Array(a) => Some(Ty::Named("Vec".into(), vec![self.resolve_ty(&a.elem, cx).unwrap_or(unknown())])),
            Type::Tuple(t) => Some(Ty::Tuple(t.elems.iter().map(|e| self.resolve_ty(e, cx).unwrap_or(unknown())).collect())),
            Type::TraitObject(t) => self.bounds_ty(t.bounds.iter(), cx),
            Type::ImplTrait(t) => self.bounds_ty(t.bounds.iter(), cx),
            Type::Path(p) if p.qself.is_none() => {
                let path = &p.path;
                let last = path.segments.last()?;
                let args: Vec<Ty> = match &last.arguments {
                    PathArguments::AngleBracketed(a) => a
                        .args
                        .iter()
                        .filter_map(|g| match g {
                            GenericArgument::Type(t) => Some(self.resolve_ty(t, cx).unwrap_or(unknown())),
                            _ => None,
                        })
                        .collect(),
                    _ => vec![],
                };
                if path.segments.len() == 1 {
                    let name = last.ident.to_string();
                    if name == "Self" {
                        return cx.self_ty.clone();
                    }
                    if let Some(b) = cx.generics.get(&name) {
                        return if b.is_empty() { None } else { Some(Ty::Traits(b.clone())) };
                    }
                    if name == "Box" {
                        return args.into_iter().next();
                    }
                }
                let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
                for d in self.resolve_segments(cx.module, &segs, 0) {
                    match d {
                        Def::Type(t) => {
                            let ti = &self.types[t];
                            if ti.kind == TypeKind::Alias {
                                if let Some(target) = &ti.alias {
                                    let acx = TyCtx { module: ti.module, self_ty: None, generics: HashMap::new() };
                                    return self.resolve_ty(target, &acx);
                                }
                            }
                            return Some(Ty::Local(t, args));
                        }
                        Def::Trait(tr) => return Some(Ty::Traits(vec![tr])),
                        _ => {}
                    }
                }
                Some(Ty::Named(last.ident.to_string(), args))
            }
            _ => None,
        }
    }

    fn bounds_ty<'a>(&self, bounds: impl Iterator<Item = &'a syn::TypeParamBound>, cx: &TyCtx) -> Option<Ty> {
        let ids: Vec<TraitId> = bounds
            .filter_map(|b| match b {
                syn::TypeParamBound::Trait(tb) => self.resolve_trait_path(cx.module, &tb.path),
                _ => None,
            })
            .collect();
        if ids.is_empty() {
            None
        } else {
            Some(Ty::Traits(ids))
        }
    }

    /// Generic parameter bounds (`T: Trait`, `where T: Trait`) that name workspace traits.
    pub fn generic_bounds(&self, m: ModId, gens: &[&syn::Generics], into: &mut HashMap<String, Vec<TraitId>>) {
        for g in gens {
            for p in &g.params {
                if let syn::GenericParam::Type(tp) = p {
                    let ids: Vec<TraitId> = tp
                        .bounds
                        .iter()
                        .filter_map(|b| match b {
                            syn::TypeParamBound::Trait(tb) => self.resolve_trait_path(m, &tb.path),
                            _ => None,
                        })
                        .collect();
                    into.entry(tp.ident.to_string()).or_default().extend(ids);
                }
            }
            if let Some(w) = &g.where_clause {
                for pred in &w.predicates {
                    if let syn::WherePredicate::Type(pt) = pred {
                        if let Type::Path(tp) = &pt.bounded_ty {
                            if let Some(id) = tp.path.get_ident() {
                                let ids: Vec<TraitId> = pt
                                    .bounds
                                    .iter()
                                    .filter_map(|b| match b {
                                        syn::TypeParamBound::Trait(tb) => self.resolve_trait_path(m, &tb.path),
                                        _ => None,
                                    })
                                    .collect();
                                into.entry(id.to_string()).or_default().extend(ids);
                            }
                        }
                    }
                }
            }
        }
    }

    /// The `TyCtx` for a function body or signature.
    pub fn fn_ctx(&self, f: FnId) -> TyCtx {
        let fi = &self.fns[f];
        let self_ty = match fi.owner {
            Owner::Type(t) => Some(Ty::Local(t, vec![])),
            Owner::Trait(t) => Some(Ty::Traits(vec![t])),
            Owner::Free => None,
        };
        let mut generics = HashMap::new();
        self.generic_bounds(fi.module, &[&fi.outer_generics, &fi.sig.generics], &mut generics);
        TyCtx { module: fi.module, self_ty, generics }
    }

    /// Declared return type of a function, as an inferred type. `self_ty`
    /// substitutes `Self` (the receiver's type for trait methods).
    pub fn fn_return(&self, f: FnId, self_ty: Option<&Ty>) -> Option<Ty> {
        let fi = &self.fns[f];
        let syn::ReturnType::Type(_, t) = &fi.sig.output else { return None };
        let mut cx = self.fn_ctx(f);
        if let Some(s) = self_ty {
            cx.self_ty = Some(s.clone());
        }
        let ty = self.resolve_ty(t, &cx)?;
        // `async fn` returns the awaited value directly in our model.
        Some(ty)
    }

    /// Declared type of field `name` on a value of type `ty`.
    pub fn field_type(&self, ty: &Ty, name: &str) -> Option<Ty> {
        match ty {
            Ty::Local(t, _) => {
                let t = self.alias_target(*t, 0)?;
                let ti = &self.types[t];
                let fi = ti.fields.iter().find(|f| f.name == name)?;
                let mut generics = HashMap::new();
                self.generic_bounds(ti.module, &[&ti.generics], &mut generics);
                let cx = TyCtx { module: ti.module, self_ty: Some(Ty::Local(t, vec![])), generics };
                self.resolve_ty(&fi.ty, &cx)
            }
            Ty::Named(n, args) if is_deref_wrapper(n) => args.first().and_then(|a| self.field_type(a, name)),
            Ty::Tuple(elems) => name.parse::<usize>().ok().and_then(|i| elems.get(i).cloned()),
            _ => None,
        }
    }
}

pub fn unknown() -> Ty {
    Ty::Named("_".into(), vec![])
}

/// Types that auto-deref to their first type argument for method/field lookup.
pub fn is_deref_wrapper(n: &str) -> bool {
    matches!(
        n,
        "Box" | "Rc" | "Arc" | "Ref" | "RefMut" | "Cow" | "Pin" | "ManuallyDrop" | "MutexGuard" | "RwLockReadGuard" | "RwLockWriteGuard" | "LockGuard" | "LazyLock" | "Lazy"
    )
}
