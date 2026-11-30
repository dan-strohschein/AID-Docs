//! Pass 2: walk function bodies and resolve call sites to workspace functions.
//!
//! Receiver types are inferred from parameters, `let` annotations and
//! initializers, constructors (`T::new()`, `T { .. }`), field chains
//! (`self.world.physics.step()`), return types of resolved calls, `?`,
//! `unwrap`-style adapters, indexing, `for` loops, closure parameters of
//! iterator adapters, and `if let`/`match` on `Option`/`Result`. Calls whose
//! target can't be determined are left out.

use std::collections::{HashMap, HashSet};

use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Expr, Pat, Token};

use crate::index::{Def, FnId, Index};
use crate::resolve::{is_deref_wrapper, Ty, TyCtx};

pub fn resolve_all(ix: &mut Index) {
    let mut results: Vec<(FnId, Vec<FnId>, Vec<String>, Vec<(String, String)>)> = Vec::new();
    let ixr: &Index = ix;
    for f in 0..ixr.fns.len() {
        let ix = ixr;
        if !ix.fns[f].emitted {
            continue;
        }
        let Some(body) = ix.fns[f].body.as_ref() else { continue };
        let cx = ix.fn_ctx(f);
        let mut w = Walker { ix, cx, scopes: vec![HashMap::new()], calls: Vec::new(), seen: HashSet::new(), env: Vec::new(), shaders: Vec::new() };
        w.bind_params(f);
        w.visit_block(body);
        let calls = w.calls;
        let env = w.env;
        results.push((f, calls, env, w.shaders));
    }
    for (f, calls, env, shaders) in results {
        ix.fns[f].calls = calls;
        ix.fns[f].env = env;
        ix.fns[f].shader_refs = shaders;
    }
}

struct Walker<'a> {
    ix: &'a Index,
    cx: TyCtx,
    scopes: Vec<HashMap<String, Ty>>,
    calls: Vec<FnId>,
    seen: HashSet<FnId>,
    env: Vec<String>,
    shaders: Vec<(String, String)>,
}

impl Walker<'_> {
    fn bind_params(&mut self, f: FnId) {
        let sig = self.ix.fns[f].sig.clone();
        for input in &sig.inputs {
            match input {
                syn::FnArg::Receiver(_) => {
                    if let Some(s) = self.cx.self_ty.clone() {
                        self.bind("self", s);
                    }
                }
                syn::FnArg::Typed(pt) => {
                    if let Some(t) = self.ix.resolve_ty(&pt.ty, &self.cx) {
                        self.bind_pat(&pt.pat, t);
                    }
                }
            }
        }
    }

    fn bind(&mut self, name: &str, t: Ty) {
        self.scopes.last_mut().unwrap().insert(name.to_string(), t);
    }

    fn get(&self, name: &str) -> Option<Ty> {
        self.scopes.iter().rev().find_map(|s| s.get(name).cloned())
    }

    fn record(&mut self, f: FnId) {
        if self.ix.fns[f].emitted && self.seen.insert(f) {
            self.calls.push(f);
        }
    }

    /// Bind identifiers in a pattern matched against a value of type `t`.
    fn bind_pat(&mut self, p: &Pat, t: Ty) {
        match p {
            Pat::Ident(pi) => {
                if pi.subpat.is_none() {
                    self.bind(&pi.ident.to_string(), t);
                }
            }
            Pat::Type(pt) => {
                let declared = self.ix.resolve_ty(&pt.ty, &self.cx).unwrap_or(t);
                self.bind_pat(&pt.pat, declared);
            }
            Pat::Reference(r) => self.bind_pat(&r.pat, t),
            Pat::Paren(pp) => self.bind_pat(&pp.pat, t),
            Pat::Tuple(pt) => {
                if let Ty::Tuple(elems) = &t {
                    for (sub, et) in pt.elems.iter().zip(elems.iter()) {
                        self.bind_pat(sub, et.clone());
                    }
                }
            }
            Pat::TupleStruct(ts) if self.variant_fields(&t, &ts.path).is_some() => {
                let fields = self.variant_fields(&t, &ts.path).unwrap();
                for (sub, f) in ts.elems.iter().zip(fields.iter()) {
                    if let Some(ft) = &f.1 {
                        self.bind_pat(sub, ft.clone());
                    }
                }
            }
            Pat::Struct(ps) if self.variant_fields(&t, &ps.path).is_some() => {
                let fields = self.variant_fields(&t, &ps.path).unwrap();
                for fp in &ps.fields {
                    let key = match &fp.member {
                        syn::Member::Named(i) => i.to_string(),
                        syn::Member::Unnamed(i) => i.index.to_string(),
                    };
                    if let Some((_, Some(ft))) = fields.iter().find(|(n, _)| *n == key) {
                        self.bind_pat(&fp.pat, ft.clone());
                    }
                }
            }
            Pat::TupleStruct(ts) => {
                let variant = ts.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
                let inner = match (&t, variant.as_str()) {
                    (Ty::Named(n, a), "Some") if n == "Option" => a.first().cloned(),
                    (Ty::Named(n, a), "Ok") if n == "Result" => a.first().cloned(),
                    (Ty::Named(n, a), "Err") if n == "Result" => a.get(1).cloned(),
                    _ => None,
                };
                if let (Some(inner), Some(first)) = (inner, ts.elems.first()) {
                    self.bind_pat(first, inner);
                }
            }
            _ => {}
        }
    }

    /// Payload (name, type) pairs of the enum variant (or struct) a pattern names,
    /// when matched against a local type. Tuple payloads are named "0", "1", …
    fn variant_fields(&self, t: &Ty, path: &syn::Path) -> Option<Vec<(String, Option<Ty>)>> {
        let Ty::Local(tid, _) = t else { return None };
        let tid = self.ix.alias_target(*tid, 0)?;
        let ti = &self.ix.types[tid];
        let cx = TyCtx { module: ti.module, self_ty: Some(Ty::Local(tid, vec![])), generics: HashMap::new() };
        let last = path.segments.last()?.ident.to_string();
        let fields: Vec<(String, &syn::Type)> = if let Some(v) = ti.variants.iter().find(|v| v.ident == last) {
            v.fields.iter().enumerate().map(|(i, f)| (f.ident.as_ref().map(|i| i.to_string()).unwrap_or(i.to_string()), &f.ty)).collect()
        } else if ti.name == last || last == "Self" {
            ti.fields.iter().map(|f| (f.name.clone(), &f.ty)).collect()
        } else {
            return None;
        };
        Some(fields.into_iter().map(|(n, ty)| (n, self.ix.resolve_ty(ty, &cx))).collect())
    }

    /// Bind names in a pattern with no known type, shadowing outer bindings.
    fn shadow_pat(&mut self, p: &Pat) {
        match p {
            Pat::Ident(pi) => {
                self.scopes.last_mut().unwrap().remove(&pi.ident.to_string());
                // Insert an unknown marker so outer bindings don't leak through.
                self.bind(&pi.ident.to_string(), Ty::Named("_".into(), vec![]));
            }
            Pat::Type(pt) => match self.ix.resolve_ty(&pt.ty, &self.cx) {
                Some(t) => self.bind_pat(&pt.pat, t),
                None => self.shadow_pat(&pt.pat),
            },
            Pat::Reference(r) => self.shadow_pat(&r.pat),
            Pat::Tuple(t) => t.elems.iter().for_each(|e| self.shadow_pat(e)),
            Pat::TupleStruct(t) => t.elems.iter().for_each(|e| self.shadow_pat(e)),
            Pat::Struct(s) => s.fields.iter().for_each(|f| self.shadow_pat(&f.pat)),
            Pat::Slice(s) => s.elems.iter().for_each(|e| self.shadow_pat(e)),
            Pat::Or(o) => o.cases.iter().for_each(|e| self.shadow_pat(e)),
            Pat::Paren(pp) => self.shadow_pat(&pp.pat),
            _ => {}
        }
    }

    fn bind_or_shadow(&mut self, p: &Pat, t: Option<Ty>) {
        self.shadow_pat(p);
        if let Some(t) = t {
            self.bind_pat(p, t);
        }
    }

    // ---------- inference ----------

    fn infer(&self, e: &Expr) -> Option<Ty> {
        match e {
            Expr::Path(p) => {
                if p.qself.is_none() && p.path.segments.len() == 1 {
                    let name = p.path.segments[0].ident.to_string();
                    if let Some(t) = self.get(&name) {
                        return if is_unknown(&t) { None } else { Some(t) };
                    }
                }
                // A path to a const/static: its declared type.
                let segs = path_segs(&p.path);
                for d in self.ix.resolve_segments(self.cx.module, &segs, 0) {
                    if let Def::Const(c) = d {
                        let ci = &self.ix.consts[c];
                        let cx = TyCtx { module: ci.module, self_ty: None, generics: HashMap::new() };
                        return self.ix.resolve_ty(&ci.ty, &cx);
                    }
                }
                None
            }
            Expr::Field(f) => {
                let base = self.infer(&f.base)?;
                let name = match &f.member {
                    syn::Member::Named(i) => i.to_string(),
                    syn::Member::Unnamed(i) => i.index.to_string(),
                };
                self.ix.field_type(&base, &name)
            }
            Expr::MethodCall(mc) => {
                let recv = self.infer(&mc.receiver);
                let name = mc.method.to_string();
                if let Some(r) = &recv {
                    if let Some(f) = self.ix.method_on(r, &name) {
                        return self.ix.fn_return(f, Some(&self_of(r)));
                    }
                    // std methods, looking through Arc/Rc/Box/guards.
                    let mut cur = r.clone();
                    for _ in 0..4 {
                        if let Some(t) = builtin_method(&cur, &name) {
                            return Some(t);
                        }
                        match cur {
                            Ty::Named(n, a) if is_deref_wrapper(&n) && !a.is_empty() => cur = a[0].clone(),
                            _ => return None,
                        }
                    }
                }
                None
            }
            Expr::Call(c) => {
                let Expr::Path(p) = &*c.func else { return None };
                match self.resolve_call_path(p) {
                    Some(Callee::Fn(f, self_ty)) => self.ix.fn_return(f, self_ty.as_ref()),
                    Some(Callee::Ctor(t)) => Some(Ty::Local(t, vec![])),
                    None => {
                        let last = p.path.segments.last()?.ident.to_string();
                        let arg = || c.args.first().and_then(|a| self.infer(a));
                        match last.as_str() {
                            "Some" => Some(Ty::Named("Option".into(), vec![arg()?])),
                            "Ok" => Some(Ty::Named("Result".into(), vec![arg()?])),
                            "Box" | "Rc" | "Arc" => None,
                            _ if p.path.segments.len() >= 2 => {
                                // Box::new(x), Arc::new(x), Rc::new(x), Mutex::new(x)
                                let ty_seg = p.path.segments[p.path.segments.len() - 2].ident.to_string();
                                if last == "new" {
                                    match ty_seg.as_str() {
                                        "Box" => arg(),
                                        "Rc" | "Arc" | "Mutex" | "RwLock" | "RefCell" | "Cell" => Some(Ty::Named(ty_seg, vec![arg()?])),
                                        _ => None,
                                    }
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        }
                    }
                }
            }
            Expr::Struct(s) => {
                let segs = path_segs(&s.path);
                if segs.len() == 1 && segs[0] == "Self" {
                    return self.cx.self_ty.clone();
                }
                self.ix.resolve_segments(self.cx.module, &segs, 0).into_iter().find_map(|d| match d {
                    Def::Type(t) => Some(Ty::Local(t, vec![])),
                    _ => None,
                })
            }
            Expr::Try(t) => unwrap_ty(self.infer(&t.expr)?),
            Expr::Await(a) => self.infer(&a.base),
            Expr::Reference(r) => self.infer(&r.expr),
            Expr::Paren(p) => self.infer(&p.expr),
            Expr::Group(g) => self.infer(&g.expr),
            Expr::Unary(u) => match u.op {
                syn::UnOp::Deref(_) => {
                    let t = self.infer(&u.expr)?;
                    match &t {
                        Ty::Named(n, a) if is_deref_wrapper(n) => a.first().cloned(),
                        _ => Some(t),
                    }
                }
                _ => None,
            },
            Expr::Cast(c) => self.ix.resolve_ty(&c.ty, &self.cx),
            Expr::Index(i) => {
                let base = self.infer(&i.expr)?;
                elem_of(&base, true)
            }
            Expr::Tuple(t) => Some(Ty::Tuple(t.elems.iter().map(|e| self.infer(e).unwrap_or(crate::resolve::unknown())).collect())),
            _ => None,
        }
    }

    fn resolve_call_path(&self, p: &syn::ExprPath) -> Option<Callee> {
        // <T as Trait>::method / <T>::method
        if let Some(q) = &p.qself {
            let method = p.path.segments.last()?.ident.to_string();
            if q.position > 0 {
                let trait_segs: Vec<String> = p.path.segments.iter().take(q.position).map(|s| s.ident.to_string()).collect();
                for d in self.ix.resolve_segments(self.cx.module, &trait_segs, 0) {
                    if let Def::Trait(tr) = d {
                        let self_ty = self.ix.resolve_ty(&q.ty, &self.cx);
                        // Prefer the concrete impl when the self type is local.
                        if let Some(st) = &self_ty {
                            if let Some(f) = self.ix.method_on(st, &method) {
                                return Some(Callee::Fn(f, Some(st.clone())));
                            }
                        }
                        return self.ix.method_of_trait(tr, &method, 0).map(|f| Callee::Fn(f, self_ty));
                    }
                }
                return None;
            }
            let st = self.ix.resolve_ty(&q.ty, &self.cx)?;
            return self.ix.method_on(&st, &method).map(|f| Callee::Fn(f, Some(st)));
        }
        let segs = path_segs(&p.path);
        // Self::f, T::f (generic param), local_var-free paths.
        if segs.len() == 2 {
            let head = segs[0].as_str();
            let ty = if head == "Self" {
                self.cx.self_ty.clone()
            } else {
                self.cx.generics.get(head).filter(|b| !b.is_empty()).map(|b| Ty::Traits(b.clone()))
            };
            if let Some(t) = ty {
                return self.ix.method_on(&t, &segs[1]).map(|f| Callee::Fn(f, Some(t)));
            }
        }
        if segs.len() == 1 && segs[0] == "Self" {
            if let Some(Ty::Local(t, _)) = &self.cx.self_ty {
                return Some(Callee::Ctor(*t)); // tuple-struct constructor
            }
        }
        let defs = self.ix.resolve_segments(self.cx.module, &segs, 0);
        for d in &defs {
            if let Def::Fn(f) = *d {
                // Self for `Type::method` is that type.
                let self_ty = if segs.len() >= 2 {
                    let prefix = &segs[..segs.len() - 1];
                    self.ix.resolve_segments(self.cx.module, prefix, 0).into_iter().find_map(|d| match d {
                        Def::Type(t) => Some(Ty::Local(self.ix.alias_target(t, 0).unwrap_or(t), vec![])),
                        _ => None,
                    })
                } else {
                    None
                };
                return Some(Callee::Fn(f, self_ty));
            }
        }
        for d in defs {
            if let Def::Type(t) = d {
                return Some(Callee::Ctor(t));
            }
        }
        None
    }

    /// `f(device, "gather.slang", "gather_rays")`: a shader file literal
    /// followed by entry-point literals, in the arguments of one call.
    fn shader_refs<'e>(&mut self, args: impl Iterator<Item = &'e Expr>) {
        let lit = |e: &Expr| match e {
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
            _ => None,
        };
        let mut file: Option<String> = None;
        for a in args {
            match (lit(a), &file) {
                (Some(v), _) if crate::shaders::is_shader_file(&v) => file = Some(v),
                (Some(v), Some(f)) if crate::shaders::is_entry_name(&v) => {
                    let r = (f.clone(), v);
                    if !self.shaders.contains(&r) {
                        self.shaders.push(r);
                    }
                }
                _ => {}
            }
        }
    }

    fn env_var(&mut self, args: &Punctuated<Expr, Token![,]>) {
        if let Some(Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. })) = args.first() {
            let v = s.value();
            if !self.env.contains(&v) {
                self.env.push(v);
            }
        }
    }
}

enum Callee {
    Fn(FnId, Option<Ty>),
    Ctor(crate::index::TypeId),
}

fn path_segs(p: &syn::Path) -> Vec<String> {
    p.segments.iter().map(|s| s.ident.to_string()).collect()
}

fn is_unknown(t: &Ty) -> bool {
    matches!(t, Ty::Named(n, _) if n == "_")
}

/// The `Self` a method sees when called on a value of type `t`.
fn self_of(t: &Ty) -> Ty {
    match t {
        Ty::Named(n, a) if is_deref_wrapper(n) => a.first().map(self_of).unwrap_or_else(|| t.clone()),
        _ => t.clone(),
    }
}

/// `?` / `unwrap()`: Option<T> / Result<T, E> → T.
fn unwrap_ty(t: Ty) -> Option<Ty> {
    match &t {
        Ty::Named(n, a) if n == "Option" || n == "Result" || n == "LockResult" => a.first().cloned(),
        _ => Some(t),
    }
}

/// Element type for indexing / iteration.
fn elem_of(t: &Ty, index: bool) -> Option<Ty> {
    match t {
        Ty::Named(n, a) => match n.as_str() {
            "Vec" | "VecDeque" | "SmallVec" | "ArrayVec" | "HashSet" | "BTreeSet" | "IndexSet" | "Iter" | "Option" => a.first().cloned(),
            "HashMap" | "BTreeMap" | "IndexMap" | "FxHashMap" | "SlotMap" | "SecondaryMap" | "DenseSlotMap" | "HopSlotMap" => {
                if index {
                    a.get(1).cloned()
                } else {
                    Some(Ty::Tuple(vec![a.first().cloned()?, a.get(1).cloned()?]))
                }
            }
            n if is_deref_wrapper(n) => elem_of(a.first()?, index),
            _ => None,
        },
        _ => None,
    }
}

/// Return types of std methods that matter for following call chains.
fn builtin_method(r: &Ty, name: &str) -> Option<Ty> {
    let (n, a) = match r {
        Ty::Named(n, a) => (n.as_str(), a.as_slice()),
        _ => ("", &[][..]),
    };
    match name {
        "unwrap" | "expect" | "unwrap_or_default" | "unwrap_or" | "unwrap_or_else" | "unwrap_unchecked" => unwrap_ty(r.clone()),
        "clone" | "to_owned" | "as_ref" | "as_mut" | "borrow" | "borrow_mut" | "as_deref" | "as_deref_mut" | "deref" | "deref_mut" | "get_or_insert_with" | "by_ref" => match (n, name) {
            ("RefCell", "borrow" | "borrow_mut") => a.first().cloned(),
            ("Option", "get_or_insert_with") => a.first().cloned(),
            (w, "deref" | "deref_mut") if is_deref_wrapper(w) => a.first().cloned(),
            _ => Some(r.clone()),
        },
        "lock" | "read" | "write" | "try_lock" | "try_read" | "try_write" if matches!(n, "Mutex" | "RwLock") => {
            // std returns LockResult<Guard>; parking_lot returns the guard. Both
            // `.lock().unwrap().f()` and `.lock().f()` reach T.
            Some(Ty::Named("LockGuard".into(), vec![a.first().cloned()?]))
        }
        "upgrade" if n == "Weak" => Some(Ty::Named("Option".into(), vec![a.first().cloned()?])),
        "get" | "get_mut" | "first" | "last" | "first_mut" | "last_mut" | "pop" | "pop_front" | "pop_back" | "front" | "back" | "remove" if n != "Iter" => {
            if matches!(n, "Vec" | "VecDeque" | "SmallVec" | "ArrayVec" | "HashMap" | "BTreeMap" | "IndexMap" | "FxHashMap" | "SlotMap" | "SecondaryMap" | "DenseSlotMap" | "HopSlotMap") {
                let e = elem_of(r, true)?;
                if name == "remove" && matches!(n, "Vec" | "SmallVec" | "ArrayVec") {
                    Some(e)
                } else {
                    Some(Ty::Named("Option".into(), vec![e]))
                }
            } else if n == "OnceCell" || n == "OnceLock" {
                Some(Ty::Named("Option".into(), vec![a.first().cloned()?]))
            } else {
                None
            }
        }
        "get_or_init" if n == "OnceCell" || n == "OnceLock" => a.first().cloned(),
        "iter" | "iter_mut" | "into_iter" | "drain" | "values" | "values_mut" => {
            let e = if matches!(name, "values" | "values_mut") {
                a.get(1).cloned()?
            } else {
                elem_of(r, false)?
            };
            Some(Ty::Named("Iter".into(), vec![e]))
        }
        "keys" => Some(Ty::Named("Iter".into(), vec![a.first().cloned()?])),
        "filter" | "rev" | "skip" | "take" | "peekable" | "cloned" | "copied" | "chain" | "skip_while" | "take_while" | "step_by" | "inspect" if n == "Iter" => Some(r.clone()),
        "next" | "find" | "last" | "min_by_key" | "max_by_key" | "min_by" | "max_by" | "nth" | "peek" if n == "Iter" => {
            Some(Ty::Named("Option".into(), vec![a.first().cloned()?]))
        }
        "enumerate" if n == "Iter" => Some(Ty::Named("Iter".into(), vec![Ty::Tuple(vec![Ty::Named("usize".into(), vec![]), a.first().cloned()?])])),
        "ok" if n == "Result" => Some(Ty::Named("Option".into(), vec![a.first().cloned()?])),
        _ => None,
    }
}

/// Iterator adapters whose closure's first parameter is the element.
fn closure_elem_method(name: &str) -> bool {
    matches!(
        name,
        "map" | "for_each" | "filter" | "filter_map" | "flat_map" | "any" | "all" | "find" | "find_map" | "position" | "inspect" | "take_while" | "skip_while" | "map_while" | "partition" | "max_by_key" | "min_by_key" | "try_for_each" | "sort_by_key" | "retain" | "is_some_and" | "is_ok_and" | "and_then" | "map_or" | "map_or_else" | "unwrap_or_else" | "then"
    )
}

impl<'ast> Visit<'ast> for Walker<'_> {
    fn visit_item(&mut self, _: &'ast syn::Item) {
        // Nested items (inner fns, impls) are not indexed; don't attribute their calls here.
    }

    fn visit_block(&mut self, b: &'ast syn::Block) {
        self.scopes.push(HashMap::new());
        visit::visit_block(self, b);
        self.scopes.pop();
    }

    fn visit_local(&mut self, l: &'ast syn::Local) {
        let mut t = None;
        if let Some(init) = &l.init {
            self.visit_expr(&init.expr);
            if let Some((_, div)) = &init.diverge {
                self.visit_expr(div);
            }
            t = self.infer(&init.expr);
        }
        self.bind_or_shadow(&l.pat, t);
    }

    fn visit_expr_let(&mut self, l: &'ast syn::ExprLet) {
        self.visit_expr(&l.expr);
        let t = self.infer(&l.expr);
        self.bind_or_shadow(&l.pat, t);
    }

    fn visit_expr_for_loop(&mut self, f: &'ast syn::ExprForLoop) {
        self.visit_expr(&f.expr);
        let t = self.infer(&f.expr).and_then(|t| elem_of(&t, false));
        self.scopes.push(HashMap::new());
        self.bind_or_shadow(&f.pat, t);
        self.visit_block(&f.body);
        self.scopes.pop();
    }

    fn visit_expr_match(&mut self, m: &'ast syn::ExprMatch) {
        self.visit_expr(&m.expr);
        let t = self.infer(&m.expr);
        for arm in &m.arms {
            self.scopes.push(HashMap::new());
            self.bind_or_shadow(&arm.pat, t.clone());
            if let Some((_, g)) = &arm.guard {
                self.visit_expr(g);
            }
            self.visit_expr(&arm.body);
            self.scopes.pop();
        }
    }

    fn visit_expr_closure(&mut self, c: &'ast syn::ExprClosure) {
        self.scopes.push(HashMap::new());
        for p in &c.inputs {
            self.bind_or_shadow(p, None);
        }
        self.visit_expr(&c.body);
        self.scopes.pop();
    }

    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        if let Expr::Path(p) = &*c.func {
            if let Some(Callee::Fn(f, _)) = self.resolve_call_path(p) {
                self.record(f);
            }
            let segs = path_segs(&p.path);
            if segs.len() >= 2 && segs[segs.len() - 2] == "env" && matches!(segs[segs.len() - 1].as_str(), "var" | "var_os") {
                self.env_var(&c.args);
            }
        } else {
            self.visit_expr(&c.func);
        }
        self.shader_refs(c.args.iter());
        for a in &c.args {
            self.visit_expr(a);
        }
    }

    fn visit_expr_method_call(&mut self, mc: &'ast syn::ExprMethodCall) {
        self.visit_expr(&mc.receiver);
        let recv = self.infer(&mc.receiver);
        let name = mc.method.to_string();
        self.shader_refs(mc.args.iter());
        if let Some(r) = &recv {
            if let Some(f) = self.ix.method_on(r, &name) {
                self.record(f);
            }
        }
        // Closure arguments of iterator/Option adapters see the element type.
        let elem = recv.as_ref().and_then(|r| match r {
            Ty::Named(n, a) if (n == "Iter" || n == "Option" || n == "Vec") && closure_elem_method(&name) => a.first().cloned(),
            _ => None,
        });
        for a in &mc.args {
            match (a, &elem) {
                (Expr::Closure(c), Some(et)) => {
                    self.scopes.push(HashMap::new());
                    for (i, p) in c.inputs.iter().enumerate() {
                        self.bind_or_shadow(p, if i == 0 { Some(et.clone()) } else { None });
                    }
                    self.visit_expr(&c.body);
                    self.scopes.pop();
                }
                _ => self.visit_expr(a),
            }
        }
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        let name = m.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        if let Ok(args) = m.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            if name == "env" || name == "option_env" {
                self.env_var(&args);
            }
            self.shader_refs(args.iter());
            for e in &args {
                self.visit_expr(e);
            }
        } else if let Ok(block) = m.parse_body_with(|input: syn::parse::ParseStream| {
            let mut stmts = Vec::new();
            while !input.is_empty() {
                stmts.push(input.parse::<syn::Stmt>()?);
            }
            Ok(stmts)
        }) {
            for s in &block {
                self.visit_stmt(s);
            }
        }
    }
}
