//! Pass 3: render one `.aid` document per AID module.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use syn::{FnArg, ReturnType, Type};

use crate::index::{AidId, Def, FnId, Index, Owner, TypeKind};
use crate::types::{render_generics, split_result, Render};

pub fn emit_module(ix: &Index, a: AidId, version: &str, include_private_fields: bool) -> Option<String> {
    let am = &ix.aids[a];
    let consts: Vec<usize> = sorted(ix, (0..ix.consts.len()).filter(|&c| ix.consts[c].aid == a && ix.consts[c].emitted), |c| (ix.consts[c].file, ix.consts[c].line));
    let types: Vec<usize> = sorted(ix, (0..ix.types.len()).filter(|&t| ix.types[t].aid == a && ix.types[t].emitted), |t| (ix.types[t].file, ix.types[t].line));
    let traits: Vec<usize> = sorted(ix, (0..ix.traits.len()).filter(|&t| ix.traits[t].aid == a && ix.traits[t].emitted), |t| (ix.traits[t].file, ix.traits[t].line));
    let fns: Vec<FnId> = sorted(ix, (0..ix.fns.len()).filter(|&f| ix.fns[f].aid == a && ix.fns[f].emitted), |f| (ix.fns[f].file, ix.fns[f].line));

    // Group functions by entry name; same-named ones (cfg variants, several
    // `impl From<X>`) become one entry with several @sig lines.
    let mut groups: BTreeMap<String, Vec<FnId>> = BTreeMap::new();
    for &f in &fns {
        groups.entry(ix.fns[f].aid_name.clone()).or_default().push(f);
    }

    let mut out = String::new();
    out.push_str("// [generated] Layer 1 mechanical extraction — not yet reviewed\n\n");
    let _ = writeln!(out, "@module {}", am.name);
    out.push_str("@lang rust\n");
    let _ = writeln!(out, "@version {version}");
    if let Some(p) = &am.purpose {
        let _ = writeln!(out, "@purpose {p}");
    }
    let deps = module_deps(ix, a, &fns, &types);
    if !deps.is_empty() {
        let _ = writeln!(out, "@depends [{}]", deps.into_iter().collect::<Vec<_>>().join(", "));
    }
    // @env: environment variables read in this module.
    let mut env: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for &f in &fns {
        for v in &ix.fns[f].env {
            let e = env.entry(v.clone()).or_default();
            if !e.contains(&ix.fns[f].aid_name) {
                e.push(ix.fns[f].aid_name.clone());
            }
        }
    }
    if !env.is_empty() {
        out.push_str("@env\n");
        for (k, users) in env {
            let _ = writeln!(out, "  {k}: str — read by {}", users.join(", "));
        }
    }
    // @global_state: `static mut` and statics with interior mutability.
    let globals: Vec<usize> = (0..ix.consts.len())
        .filter(|&c| ix.consts[c].aid == a && ix.consts[c].is_static && (ix.consts[c].mutable || interior_mutable(&ix.consts[c].ty)))
        .collect();
    if !globals.is_empty() {
        out.push_str("@global_state\n");
        for c in globals {
            let ci = &ix.consts[c];
            let r = Render { self_name: None };
            let kind = if ci.mutable { "static mut" } else { "static" };
            let _ = writeln!(out, "  {}: {} — {kind}", ci.name, r.ty(&ci.ty));
        }
    }
    out.push_str("@aid_version 0.2\n");

    let mut emitted_groups = BTreeSet::new();
    let mut emit_group = |out: &mut String, name: &str| {
        if emitted_groups.insert(name.to_string()) {
            if let Some(g) = groups.get(name) {
                out.push_str("\n---\n\n");
                emit_fn(out, ix, a, g);
            }
        }
    };

    for &c in &consts {
        out.push_str("\n---\n\n");
        emit_const(&mut out, ix, c);
    }
    for &t in &types {
        out.push_str("\n---\n\n");
        emit_type(&mut out, ix, t, include_private_fields);
        for &f in &ix.types[t].methods {
            if ix.fns[f].emitted && ix.fns[f].aid == a {
                emit_group(&mut out, &ix.fns[f].aid_name.clone());
            }
        }
    }
    // Methods of types defined in other directories.
    for &f in &fns {
        if let Owner::Type(t) = ix.fns[f].owner {
            if ix.types[t].aid != a || !ix.types[t].emitted {
                emit_group(&mut out, &ix.fns[f].aid_name.clone());
            }
        }
    }
    for &t in &traits {
        out.push_str("\n---\n\n");
        emit_trait(&mut out, ix, t);
        for &f in &ix.traits[t].methods {
            emit_group(&mut out, &ix.fns[f].aid_name.clone());
        }
    }
    for &f in &fns {
        if ix.fns[f].owner == Owner::Free {
            emit_group(&mut out, &ix.fns[f].aid_name.clone());
        }
    }
    Some(out)
}

fn sorted(_ix: &Index, it: impl Iterator<Item = usize>, key: impl Fn(usize) -> (usize, usize)) -> Vec<usize> {
    let mut v: Vec<usize> = it.collect();
    v.sort_by_key(|&i| key(i));
    v
}

fn module_deps(ix: &Index, a: AidId, fns: &[FnId], types: &[usize]) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    for &f in fns {
        for &c in &ix.fns[f].calls {
            let ca = ix.fns[c].aid;
            if ca != a {
                deps.insert(ix.aids[ca].name.clone());
            }
        }
    }
    for &f in fns {
        for c in &ix.fns[f].shader_calls {
            // `concordia-render/shaders.gather_rays` → `concordia-render/shaders`
            if let Some((m, _)) = c.rsplit_once('.') {
                deps.insert(m.to_string());
            }
        }
    }
    for &t in types {
        for (tr, _) in &ix.types[t].traits {
            if let Some(tr) = tr {
                let ta = ix.traits[*tr].aid;
                if ta != a {
                    deps.insert(ix.aids[ta].name.clone());
                }
            }
        }
    }
    deps
}

fn interior_mutable(ty: &Type) -> bool {
    let s = quote::ToTokens::to_token_stream(ty).to_string();
    ["Mutex", "RwLock", "Atomic", "RefCell", "Cell", "OnceLock", "OnceCell", "LazyLock", "Lazy", "thread_local"]
        .iter()
        .any(|k| s.contains(k))
}

fn self_name(ix: &Index, f: FnId) -> Option<String> {
    match ix.fns[f].owner {
        Owner::Type(t) => Some(ix.types[t].name.clone()),
        Owner::Trait(_) => Some("Self".into()),
        Owner::Free => None,
    }
}

/// `[T: Bound](self, a: A) -> R ! E`
pub fn render_sig(ix: &Index, f: FnId) -> String {
    let fi = &ix.fns[f];
    let sn = self_name(ix, f);
    let r = Render { self_name: sn.as_deref() };
    let mut s = String::new();
    if fi.sig.asyncness.is_some() {
        s.push_str("async ");
    }
    s.push_str(&render_generics(&fi.sig.generics, &r));
    let mut params = Vec::new();
    for input in &fi.sig.inputs {
        match input {
            FnArg::Receiver(rc) => {
                let mutable = if rc.colon_token.is_some() {
                    quote::ToTokens::to_token_stream(&rc.ty).to_string().contains("mut")
                } else {
                    rc.reference.is_some() && rc.mutability.is_some()
                };
                params.push(if mutable { "mut self".to_string() } else { "self".to_string() });
            }
            FnArg::Typed(pt) => {
                params.push(format!("{}: {}", pat_name(&pt.pat), r.ty(&pt.ty)));
            }
        }
    }
    if fi.sig.variadic.is_some() {
        params.push("...args: any".into());
    }
    let _ = write!(s, "({}) -> {}", params.join(", "), render_return(ix, f, &r));
    s
}

fn pat_name(p: &syn::Pat) -> String {
    match p {
        syn::Pat::Ident(i) => i.ident.to_string(),
        syn::Pat::Type(t) => pat_name(&t.pat),
        syn::Pat::Reference(r) => pat_name(&r.pat),
        syn::Pat::Wild(_) => "_".into(),
        other => quote::ToTokens::to_token_stream(other).to_string().replace(' ', ""),
    }
}

fn render_return(ix: &Index, f: FnId, r: &Render) -> String {
    let fi = &ix.fns[f];
    let ReturnType::Type(_, t) = &fi.sig.output else { return "None".into() };
    let ok_str = |t: &Type| r.ty(t);
    if let Some((ok, err, path)) = split_result(t) {
        let ok_s = ok_str(ok);
        let err_s = match err {
            Some(e) => r.ty(e),
            None => result_alias_error(ix, f, path, r),
        };
        return format!("{ok_s} ! {err_s}");
    }
    // `fmt::Result` / `io::Result` without arguments.
    if let Type::Path(p) = &**t {
        if let Some(last) = p.path.segments.last() {
            if last.ident == "Result" && last.arguments.is_empty() {
                return format!("None ! {}", result_alias_error(ix, f, &p.path, r));
            }
        }
    }
    r.ty(t)
}

/// Error type of a one-argument `Result<T>` alias.
fn result_alias_error(ix: &Index, f: FnId, path: &syn::Path, r: &Render) -> String {
    let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    for d in ix.resolve_segments(ix.fns[f].module, &segs, 0) {
        if let Def::Type(t) = d {
            let ti = &ix.types[t];
            if ti.kind == TypeKind::Alias {
                if let Some(target) = &ti.alias {
                    if let Some((_, Some(e), _)) = split_result(target) {
                        return r.ty(e);
                    }
                }
            }
        }
    }
    if segs.len() >= 2 {
        return format!("{}.Error", segs[segs.len() - 2]);
    }
    "Error".into()
}

fn call_name(ix: &Index, from: AidId, c: FnId) -> String {
    let ci = &ix.fns[c];
    if ci.aid == from {
        ci.aid_name.clone()
    } else {
        format!("{}.{}", ix.aids[ci.aid].name, ci.aid_name)
    }
}

fn emit_fn(out: &mut String, ix: &Index, a: AidId, group: &[FnId]) {
    let first = group[0];
    let fi = &ix.fns[first];
    let _ = writeln!(out, "@fn {}", fi.aid_name);
    if let Some(p) = group.iter().find_map(|&f| ix.fns[f].purpose.clone()) {
        let _ = writeln!(out, "@purpose {p}");
    }
    let mut sigs: Vec<String> = Vec::new();
    for &f in group {
        let s = render_sig(ix, f);
        if !sigs.contains(&s) {
            sigs.push(s);
        }
    }
    for s in &sigs {
        let _ = writeln!(out, "@sig {s}");
    }
    let mut calls: Vec<String> = Vec::new();
    for &f in group {
        for &c in &ix.fns[f].calls {
            let n = call_name(ix, a, c);
            if !calls.contains(&n) && n != fi.aid_name {
                calls.push(n);
            }
        }
    }
    for &f in group {
        for c in &ix.fns[f].shader_calls {
            if !calls.contains(c) {
                calls.push(c.clone());
            }
        }
    }
    if !calls.is_empty() {
        let _ = writeln!(out, "@calls [{}]", calls.join(", "));
    }
    let traits: Vec<&String> = group.iter().filter_map(|&f| ix.fns[f].trait_impl.as_ref()).collect::<BTreeSet<_>>().into_iter().collect();
    if !traits.is_empty() {
        let _ = writeln!(out, "@trait_impl {}", traits.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
    }
    if fi.sig.unsafety.is_some() {
        out.push_str("@unsafe true\n");
    }
    if fi.sig.constness.is_some() {
        out.push_str("@const_fn true\n");
    }
    let _ = writeln!(out, "@source_file {}", ix.files[fi.file].rel);
    let _ = writeln!(out, "@source_line {}", fi.line);
    if let Some(d) = &fi.deprecated {
        let _ = writeln!(out, "@deprecated {d}");
    }
}

fn emit_type(out: &mut String, ix: &Index, t: usize, all_fields: bool) {
    let ti = &ix.types[t];
    let r = Render { self_name: Some(&ti.name) };
    let kind = match ti.kind {
        TypeKind::Struct if ti.tuple && ti.fields.len() == 1 => "newtype",
        TypeKind::Struct => "struct",
        TypeKind::Enum => "enum",
        TypeKind::Union => "union",
        TypeKind::Alias => "alias",
    };
    let _ = writeln!(out, "@type {}", ti.aid_name);
    let _ = writeln!(out, "@kind {kind}");
    if let Some(p) = &ti.purpose {
        let _ = writeln!(out, "@purpose {p}");
    }
    let g = render_generics(&ti.generics, &r);
    if !g.is_empty() {
        let _ = writeln!(out, "@generic_params {}", &g[1..g.len() - 1]);
    }
    if let Some(alias) = &ti.alias {
        out.push_str("@fields\n");
        let _ = writeln!(out, "  (alias): {}", r.ty(alias));
    }
    let shown: Vec<_> = ti.fields.iter().filter(|f| all_fields || f.public).collect();
    if !shown.is_empty() {
        if shown.len() < ti.fields.len() {
            out.push_str("@fields_visibility partial\n");
        }
        out.push_str("@fields\n");
        for f in shown {
            match &f.purpose {
                Some(p) => {
                    let _ = writeln!(out, "  {}: {} — {p}", f.name, r.ty(&f.ty));
                }
                None => {
                    let _ = writeln!(out, "  {}: {}", f.name, r.ty(&f.ty));
                }
            }
        }
    } else if !ti.fields.is_empty() {
        out.push_str("@fields_visibility private\n");
    }
    if !ti.variants.is_empty() {
        out.push_str("@variants\n");
        for v in &ti.variants {
            let payload = match &v.fields {
                syn::Fields::Unit => String::new(),
                syn::Fields::Unnamed(u) => format!("({})", u.unnamed.iter().map(|f| r.ty(&f.ty)).collect::<Vec<_>>().join(", ")),
                syn::Fields::Named(n) => format!(
                    "({})",
                    n.named.iter().map(|f| format!("{}: {}", f.ident.as_ref().unwrap(), r.ty(&f.ty))).collect::<Vec<_>>().join(", ")
                ),
            };
            let disc = v
                .discriminant
                .as_ref()
                .map(|(_, e)| format!(" = {}", quote::ToTokens::to_token_stream(e).to_string().replace(' ', "")))
                .unwrap_or_default();
            let desc = crate::index::doc_purpose(&v.attrs).map(|p| format!(" — {p}")).unwrap_or_default();
            let _ = writeln!(out, "  | {}{payload}{disc}{desc}", v.ident);
        }
    }
    let methods: Vec<String> = {
        let mut seen = BTreeSet::new();
        ti.methods.iter().filter(|&&f| ix.fns[f].emitted).map(|&f| ix.fns[f].name.clone()).filter(|n| seen.insert(n.clone())).collect()
    };
    if !methods.is_empty() {
        let _ = writeln!(out, "@methods {}", methods.join(", "));
    }
    let mut implements: Vec<String> = ti.derives.clone();
    for (_, name) in &ti.traits {
        if !implements.contains(name) {
            implements.push(name.clone());
        }
    }
    if !implements.is_empty() {
        let _ = writeln!(out, "@implements [{}]", implements.join(", "));
    }
    let _ = writeln!(out, "@source_file {}", ix.files[ti.file].rel);
    let _ = writeln!(out, "@source_line {}", ti.line);
    if let Some(d) = &ti.deprecated {
        let _ = writeln!(out, "@deprecated {d}");
    }
}

fn emit_trait(out: &mut String, ix: &Index, t: usize) {
    let ti = &ix.traits[t];
    let r = Render { self_name: Some("Self") };
    let _ = writeln!(out, "@trait {}", ti.aid_name);
    if let Some(p) = &ti.purpose {
        let _ = writeln!(out, "@purpose {p}");
    }
    let g = render_generics(&ti.generics, &r);
    if !g.is_empty() {
        let _ = writeln!(out, "@generic_params {}", &g[1..g.len() - 1]);
    }
    let sup = r.bounds(ti.supertraits.iter());
    if !sup.is_empty() {
        let _ = writeln!(out, "@extends {}", sup.replace(" + ", ", "));
    }
    let (req, prov): (Vec<FnId>, Vec<FnId>) = ti.methods.iter().partition(|&&f| ix.fns[f].body.is_none());
    if !req.is_empty() {
        out.push_str("@requires\n");
        for f in req {
            let _ = writeln!(out, "  fn {}{}", ix.fns[f].name, render_sig(ix, f));
        }
    }
    if !prov.is_empty() {
        out.push_str("@provided\n");
        for f in prov {
            let _ = writeln!(out, "  fn {}{}", ix.fns[f].name, render_sig(ix, f));
        }
    }
    if !ti.implementors.is_empty() {
        let _ = writeln!(out, "@implementors [{}]", ti.implementors.join(", "));
    }
    let _ = writeln!(out, "@source_file {}", ix.files[ti.file].rel);
    let _ = writeln!(out, "@source_line {}", ti.line);
    if let Some(d) = &ti.deprecated {
        let _ = writeln!(out, "@deprecated {d}");
    }
}

fn emit_const(out: &mut String, ix: &Index, c: usize) {
    let ci = &ix.consts[c];
    let r = Render { self_name: None };
    let _ = writeln!(out, "@const {}", ci.aid_name);
    if let Some(p) = &ci.purpose {
        let _ = writeln!(out, "@purpose {p}");
    }
    let _ = writeln!(out, "@type {}", r.ty(&ci.ty));
    if let Some(v) = &ci.value {
        let _ = writeln!(out, "@value {v}");
    }
    let _ = writeln!(out, "@source_file {}", ix.files[ci.file].rel);
    let _ = writeln!(out, "@source_line {}", ci.line);
}
