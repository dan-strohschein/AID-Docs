//! `@calls`: scans each function body for call sites and resolves them
//! against what the file can see (its module, `#include`s and imports).
//!
//! Receivers of method calls are typed from parameters, local declarations
//! (`Foo f = ...`, `let f = Foo(...)`, `var x : T`), globals, `this`, field
//! chains, indexing (arrays, pointers, `StructuredBuffer<T>`), casts, and
//! the return types of resolved calls. A call through a generic `T : IFoo`
//! targets `IFoo`'s method entry. Unresolved calls (intrinsics like
//! `normalize`, library modules, swizzles) are left out.

use std::collections::HashMap;

use crate::index::{FileId, Index, Owner, TyRef};
use crate::lex::{Kind, Token};
use crate::parse::{self, Ty};

const NOT_CALLS: &[&str] = &["if", "for", "while", "switch", "return", "sizeof", "catch", "do", "else", "case", "__target_switch", "spirv_asm", "__intrinsic_asm"];

pub fn resolve_all(ix: &mut Index) {
    for id in 0..ix.fns.len() {
        let calls = Scan::new(ix, id).map(|mut s| s.run()).unwrap_or_default();
        ix.fns[id].calls = calls;
    }
}

/// A type and the file whose scope its names resolve in.
#[derive(Clone, Debug)]
struct TT {
    scope: FileId,
    ty: Ty,
}

enum R {
    Type(usize),
    Iface(usize),
    Generic(Vec<usize>),
    Builtin(String),
}

struct Scan<'a> {
    ix: &'a Index,
    id: usize,
    f: FileId,
    toks: &'a [Token],
    a: usize,
    b: usize,
    locals: HashMap<String, TT>,
    generics: HashMap<String, Vec<String>>,
    out: Vec<usize>,
}

impl<'a> Scan<'a> {
    fn new(ix: &'a Index, id: usize) -> Option<Scan<'a>> {
        let func = ix.func(id);
        let (a, b) = func.body?;
        let f = ix.fns[id].file;
        let mut s = Scan { ix, id, f, toks: &ix.files[f].p.tokens, a, b, locals: HashMap::new(), generics: HashMap::new(), out: vec![] };
        for g in &func.generics {
            s.generics.insert(g.name.clone(), g.bounds.clone());
        }
        if let Owner::Type(t) = ix.fns[id].owner {
            let td = &ix.files[ix.types[t].file].p.types[ix.types[t].idx];
            for g in &td.generics {
                s.generics.entry(g.name.clone()).or_insert_with(|| g.bounds.clone());
            }
        }
        for p in &func.params {
            s.locals.insert(p.name.clone(), TT { scope: f, ty: p.ty.clone() });
        }
        Some(s)
    }

    fn run(&mut self) -> Vec<usize> {
        let mut j = self.a;
        while j < self.b {
            let starts_stmt = j == self.a || self.toks[j - 1].kind == Kind::Punct && matches!(self.toks[j - 1].text.as_str(), "{" | ";" | "}" | "(");
            if starts_stmt {
                self.local_decl(j);
            }
            if self.toks[j].is("(") && j > self.a {
                self.call_at(j);
            }
            j += 1;
        }
        let me = self.id;
        let mut seen = std::collections::HashSet::new();
        self.out.retain(|&c| c != me && seen.insert(c));
        std::mem::take(&mut self.out)
    }

    fn ident_at(&self, k: usize) -> Option<&'a str> {
        let t = self.toks.get(k)?;
        (t.kind == Kind::Ident).then_some(t.text.as_str())
    }

    fn local_decl(&mut self, mut j: usize) {
        while let Some(w) = self.ident_at(j) {
            if matches!(w, "const" | "static" | "groupshared" | "precise" | "uniform") {
                j += 1;
            } else {
                break;
            }
        }
        let Some(w) = self.ident_at(j) else { return };
        if w == "let" || w == "var" {
            let Some(name) = self.ident_at(j + 1) else { return };
            let k = j + 2;
            if self.toks.get(k).is_some_and(|t| t.is(":")) {
                if let Some((ty, _)) = parse::type_at(&self.toks[..self.b], k + 1) {
                    self.locals.insert(name.to_string(), TT { scope: self.f, ty });
                }
            } else if self.toks.get(k).is_some_and(|t| t.is("=")) {
                let end = self.end_of_expr(k + 1);
                if let Some(tt) = self.type_before(k + 1, end, 0) {
                    self.locals.insert(name.to_string(), tt);
                }
            }
            return;
        }
        let Some((ty, mut k)) = parse::type_at(&self.toks[..self.b], j) else { return };
        if self.locals.contains_key(&ty.name) && ty.args.is_empty() {
            return; // `x = ...` / `x[i] = ...`, not a declaration
        }
        let Some(_) = self.ident_at(k) else { return };
        let follows = |k: usize| self.toks.get(k).map(|t| t.text.as_str()).unwrap_or("");
        if !matches!(follows(k + 1), "=" | ";" | "," | "[" | ":" | ")") {
            return;
        }
        // `a * b;` is a multiplication unless `a` is a type.
        if ty.ptr > 0 && self.resolve(&TT { scope: self.f, ty: Ty::named(&ty.name) }).is_none() && !is_builtin_type(&ty.name) {
            return;
        }
        loop {
            let Some(name) = self.ident_at(k) else { break };
            let mut vty = ty.clone();
            k += 1;
            while self.toks.get(k).is_some_and(|t| t.is("[")) {
                let close = self.match_fwd(k);
                vty.arrays.push(parse::join_tokens(&self.toks[k + 1..close.saturating_sub(1).max(k + 1)]));
                k = close;
            }
            self.locals.insert(name.to_string(), TT { scope: self.f, ty: vty });
            if self.toks.get(k).is_some_and(|t| t.is("=")) {
                k = self.end_of_expr(k + 1);
            }
            if self.toks.get(k).is_some_and(|t| t.is(",")) {
                k += 1;
                while self.toks.get(k).is_some_and(|t| t.is("*")) {
                    k += 1;
                }
            } else {
                break;
            }
        }
    }

    /// Index of the `,`/`;`/`)` that ends the expression starting at `k`.
    fn end_of_expr(&self, mut k: usize) -> usize {
        while k < self.b {
            let t = &self.toks[k];
            if t.kind == Kind::Punct {
                match t.text.as_str() {
                    "," | ";" | ")" | "}" | "]" => return k,
                    "(" | "[" | "{" => {
                        k = self.match_fwd(k);
                        continue;
                    }
                    _ => {}
                }
            }
            k += 1;
        }
        k
    }

    fn match_fwd(&self, k: usize) -> usize {
        let (o, c) = match self.toks[k].text.as_str() {
            "(" => ("(", ")"),
            "[" => ("[", "]"),
            "{" => ("{", "}"),
            _ => return k + 1,
        };
        let mut d = 0;
        let mut j = k;
        while j < self.b {
            if self.toks[j].is(o) {
                d += 1;
            } else if self.toks[j].is(c) {
                d -= 1;
                if d == 0 {
                    return j + 1;
                }
            }
            j += 1;
        }
        self.b
    }

    /// Index of the bracket opening the one closing at `k`.
    fn match_back(&self, lo: usize, k: usize) -> Option<usize> {
        let (o, c) = match self.toks[k].text.as_str() {
            ")" => ("(", ")"),
            "]" => ("[", "]"),
            ">" => ("<", ">"),
            _ => return None,
        };
        let mut d = 0;
        let mut j = k as isize;
        while j >= lo as isize {
            let t = &self.toks[j as usize];
            if t.is(c) {
                d += 1;
            } else if t.is(o) {
                d -= 1;
                if d == 0 {
                    return Some(j as usize);
                }
            } else if o == "<" && (t.is(";") || t.is("{") || t.is("}")) {
                return None;
            }
            j -= 1;
        }
        None
    }

    fn call_at(&mut self, j: usize) {
        let mut n = j - 1;
        // `f<T>(...)`
        if self.toks[n].is(">") {
            match self.match_back(self.a, n) {
                Some(open) if open > self.a => n = open - 1,
                _ => return,
            }
        }
        let Some(name) = self.ident_at(n) else { return };
        if NOT_CALLS.contains(&name) {
            return;
        }
        let prev = if n > self.a { self.toks[n - 1].text.as_str() } else { "" };
        let targets: Vec<usize> = if (prev == "." || prev == "->") && n > self.a + 1 {
            match self.type_before(self.a, n - 1, 0) {
                Some(recv) => self.methods(&recv, name),
                None => vec![],
            }
        } else if prev == "::" && n >= self.a + 2 {
            match self.ident_at(n - 2) {
                Some(q) if self.ix.lookup_type(self.f, q).is_some() || self.generics.contains_key(q) => self.methods(&TT { scope: self.f, ty: Ty::named(q) }, name),
                _ => self.ix.lookup_fn(self.f, name),
            }
        } else {
            self.unqualified(name)
        };
        self.out.extend(targets);
    }

    /// `f(...)`: a method of the enclosing type, a free function, or a constructor.
    fn unqualified(&self, name: &str) -> Vec<usize> {
        if self.locals.contains_key(name) {
            return vec![]; // calling a function-typed value
        }
        if let Some(owner) = self.owner_tt() {
            let m = self.methods(&owner, name);
            if !m.is_empty() {
                return m;
            }
        }
        let f = self.ix.lookup_fn(self.f, name);
        if !f.is_empty() {
            return f;
        }
        if self.ix.lookup_type(self.f, name).is_some() {
            return self.methods(&TT { scope: self.f, ty: Ty::named(name) }, "__init");
        }
        vec![]
    }

    fn owner_tt(&self) -> Option<TT> {
        let func = self.ix.func(self.id);
        func.owner.as_ref().map(|o| TT { scope: self.f, ty: Ty::named(o) })
    }

    fn resolve(&self, tt: &TT) -> Option<R> {
        let name = tt.ty.name.as_str();
        if tt.scope == self.f {
            if let Some(bounds) = self.generics.get(name) {
                let ifs: Vec<usize> = bounds
                    .iter()
                    .filter_map(|b| match self.ix.lookup_type(self.f, b.split('<').next().unwrap_or(b)) {
                        Some(TyRef::Iface(i)) => Some(i),
                        _ => None,
                    })
                    .collect();
                return Some(R::Generic(ifs));
            }
        }
        match self.ix.lookup_type(tt.scope, name) {
            Some(TyRef::Type(t)) => Some(R::Type(t)),
            Some(TyRef::Iface(i)) => Some(R::Iface(i)),
            None if self.ix.builtin_methods.contains_key(name) => Some(R::Builtin(name.to_string())),
            None => None,
        }
    }

    fn methods(&self, tt: &TT, name: &str) -> Vec<usize> {
        let tt = deref_container(tt.clone());
        if !tt.ty.arrays.is_empty() || tt.ty.ptr > 1 {
            return vec![];
        }
        let by_name = |ids: &[usize]| -> Vec<usize> { ids.iter().copied().filter(|&m| self.ix.func(m).name == name).collect() };
        match self.resolve(&tt) {
            Some(R::Type(t)) => {
                let m = by_name(&self.ix.types[t].methods);
                if !m.is_empty() {
                    return m;
                }
                // Default implementation from an interface the type conforms to.
                let tf = self.ix.types[t].file;
                for i in &self.ix.types[t].implements {
                    if let Some(TyRef::Iface(i)) = self.ix.lookup_type(tf, i) {
                        let m = self.iface_methods(i, name, 0);
                        if !m.is_empty() {
                            return m;
                        }
                    }
                }
                vec![]
            }
            Some(R::Iface(i)) => self.iface_methods(i, name, 0),
            Some(R::Generic(ifs)) => ifs.into_iter().flat_map(|i| self.iface_methods(i, name, 0)).collect(),
            Some(R::Builtin(b)) => by_name(self.ix.builtin_methods.get(&b).map(|v| v.as_slice()).unwrap_or(&[])),
            None => vec![],
        }
    }

    fn iface_methods(&self, i: usize, name: &str, depth: u8) -> Vec<usize> {
        let m: Vec<usize> = self.ix.ifaces[i].methods.iter().copied().filter(|&m| self.ix.func(m).name == name).collect();
        if !m.is_empty() || depth > 8 {
            return m;
        }
        let f = self.ix.ifaces[i].file;
        let def = &self.ix.files[f].p.ifaces[self.ix.ifaces[i].idx];
        for b in &def.bases {
            if let Some(TyRef::Iface(bi)) = self.ix.lookup_type(f, &b.name) {
                let m = self.iface_methods(bi, name, depth + 1);
                if !m.is_empty() {
                    return m;
                }
            }
        }
        vec![]
    }

    fn field(&self, tt: &TT, field: &str) -> Option<TT> {
        let mut tt = deref_container(tt.clone());
        if tt.ty.arrays.is_empty() && tt.ty.ptr > 0 {
            tt.ty.ptr -= 1;
        }
        match self.resolve(&tt)? {
            R::Type(t) => {
                let tf = self.ix.types[t].file;
                let td = &self.ix.files[tf].p.types[self.ix.types[t].idx];
                td.fields.iter().find(|f| f.name == field).map(|f| TT { scope: tf, ty: f.ty.clone() })
            }
            _ => None,
        }
    }

    fn ret_of(&self, m: usize) -> Option<TT> {
        let func = self.ix.func(m);
        let ty = if func.is_ctor { Ty::named(func.owner.as_deref()?) } else { func.ret.clone() };
        if ty.is_void() {
            return None;
        }
        Some(TT { scope: self.ix.fns[m].file, ty })
    }

    /// Type of the expression ending just before `end` (exclusive), not
    /// looking before `lo`.
    fn type_before(&self, lo: usize, end: usize, depth: u8) -> Option<TT> {
        if end <= lo || depth > 16 {
            return None;
        }
        let k = end - 1;
        let t = &self.toks[k];
        if t.is(")") {
            let open = self.match_back(lo, k)?;
            let mut n = open.checked_sub(1)?;
            if n >= lo && self.toks[n].is(">") {
                n = self.match_back(lo, n)?.checked_sub(1)?;
            }
            if n >= lo {
                if let Some(name) = self.ident_at(n) {
                    if NOT_CALLS.contains(&name) {
                        return None;
                    }
                    let prev = if n > lo { self.toks[n - 1].text.as_str() } else { "" };
                    let targets = if (prev == "." || prev == "->") && n > lo + 1 {
                        let recv = self.type_before(lo, n - 1, depth + 1)?;
                        self.methods(&recv, name)
                    } else {
                        if self.ix.lookup_type(self.f, name).is_some() || is_builtin_type(name) {
                            return Some(TT { scope: self.f, ty: Ty::named(name) });
                        }
                        self.unqualified(name)
                    };
                    return targets.first().and_then(|&m| self.ret_of(m));
                }
            }
            // `(expr)` or a cast `(T)expr` inside the parentheses.
            return self.paren(open + 1, k, depth + 1);
        }
        if t.is("]") {
            let open = self.match_back(lo, k)?;
            let base = self.type_before(lo, open, depth + 1)?;
            return elem(base);
        }
        let name = self.ident_at(k)?;
        if k > lo && (self.toks[k - 1].is(".") || self.toks[k - 1].is("->")) {
            let base = self.type_before(lo, k - 1, depth + 1)?;
            return self.field(&base, name);
        }
        // A cast applies to the whole postfix expression after it.
        if k > lo && self.toks[k - 1].is(")") {
            if let Some(c) = self.cast_ending_at(lo, k - 1) {
                return Some(c);
            }
        }
        if name == "this" {
            return self.owner_tt();
        }
        if let Some(l) = self.locals.get(name) {
            return Some(l.clone());
        }
        if let Some((scope, ty)) = self.ix.lookup_global(self.f, name) {
            return Some(TT { scope, ty });
        }
        if self.ix.lookup_type(self.f, name).is_some() || self.generics.contains_key(name) {
            return Some(TT { scope: self.f, ty: Ty::named(name) });
        }
        // Implicit `this.field`.
        if let Some(o) = self.owner_tt() {
            return self.field(&o, name);
        }
        None
    }

    fn paren(&self, a: usize, b: usize, depth: u8) -> Option<TT> {
        if a >= b {
            return None;
        }
        if self.toks[a].is("(") {
            let close = self.match_fwd(a);
            if close < b {
                if let Some((ty, used)) = parse::type_at(&self.toks[..close - 1], a + 1) {
                    if used == close - 1 {
                        return Some(TT { scope: self.f, ty });
                    }
                }
            }
        }
        self.type_before(a, b, depth)
    }

    /// `(T)` closing at `k`, when it is a cast.
    fn cast_ending_at(&self, lo: usize, k: usize) -> Option<TT> {
        let open = self.match_back(lo, k)?;
        if open > lo && self.ident_at(open - 1).is_some() {
            return None; // a call
        }
        let (ty, used) = parse::type_at(&self.toks[..k], open + 1)?;
        if used != k {
            return None;
        }
        let known = self.ix.lookup_type(self.f, &ty.name).is_some() || is_builtin_type(&ty.name) || ty.ptr > 0;
        known.then_some(TT { scope: self.f, ty })
    }
}

/// `ParameterBlock<T>`, `ConstantBuffer<T>` and `ref<T>` act as `T`.
fn deref_container(mut tt: TT) -> TT {
    while tt.ty.arrays.is_empty() && tt.ty.ptr == 0 && matches!(tt.ty.name.as_str(), "ParameterBlock" | "ConstantBuffer" | "Ref" | "Ptr" | "Optional") && !tt.ty.args.is_empty() {
        let inner = tt.ty.args[0].clone();
        tt.ty = if tt.ty.name == "Ptr" { Ty { ptr: inner.ptr + 1, ..inner } } else { inner };
    }
    tt
}

/// Element type of `x[i]`.
fn elem(tt: TT) -> Option<TT> {
    let mut tt = deref_container(tt);
    if !tt.ty.arrays.is_empty() {
        tt.ty.arrays.remove(0);
        return Some(tt);
    }
    if tt.ty.ptr > 0 {
        tt.ty.ptr -= 1;
        return Some(tt);
    }
    let inner = tt.ty.args.first()?.clone();
    Some(TT { scope: tt.scope, ty: inner })
}

/// Scalar/vector/matrix and resource type names, which are never user types.
pub fn is_builtin_type(n: &str) -> bool {
    const SCALARS: &[&str] = &[
        "bool", "int", "uint", "float", "half", "double", "dword", "min16float", "min10float", "min16int", "min12int", "min16uint", "int8_t", "uint8_t", "int16_t", "uint16_t",
        "int32_t", "uint32_t", "int64_t", "uint64_t", "float16_t", "float32_t", "float64_t",
    ];
    let base = n.trim_end_matches(|c: char| c.is_ascii_digit() || c == 'x');
    if SCALARS.contains(&n) || (SCALARS.contains(&base) && n.len() > base.len() && n.len() - base.len() <= 3) {
        return true;
    }
    matches!(n, "vector" | "matrix" | "void" | "SamplerState" | "SamplerComparisonState" | "RayDesc" | "RayQuery" | "RaytracingAccelerationStructure")
        || ["Texture", "RWTexture", "Buffer", "RWBuffer", "StructuredBuffer", "RWStructuredBuffer", "ByteAddressBuffer", "RWByteAddressBuffer", "AppendStructuredBuffer", "ConsumeStructuredBuffer", "Sampler", "Feedback", "RasterizerOrdered"]
            .iter()
            .any(|p| n.starts_with(p))
}
