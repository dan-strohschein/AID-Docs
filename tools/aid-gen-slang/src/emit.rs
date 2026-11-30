//! Renders one `.aid` document per AID module (source directory).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::index::{FileId, Index, Owner};
use crate::parse::{Func, Generic, Global, Ty, TypeKind};

/// Slang type → AID notation: `StructuredBuffer<T>` → `StructuredBuffer[T]`,
/// `T*` → `*T`, `T x[4]` → `[T; 4]`, `T x[]` → `[T]`, `void` → `None`.
pub fn render_ty(t: &Ty) -> String {
    let mut s = if t.name == "void" && t.ptr == 0 { "None".to_string() } else { t.name.clone() };
    if !t.args.is_empty() {
        let a: Vec<String> = t.args.iter().map(render_ty).collect();
        s = format!("{s}[{}]", a.join(", "));
    }
    for _ in 0..t.ptr {
        s = format!("*{s}");
    }
    for d in t.arrays.iter().rev() {
        s = if d.is_empty() { format!("[{s}]") } else { format!("[{s}; {d}]") };
    }
    s
}

fn render_generics(g: &[Generic]) -> String {
    if g.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = g
        .iter()
        .map(|g| match (&g.value_ty, g.bounds.is_empty()) {
            (Some(t), _) => format!("let {}: {t}", g.name),
            (None, true) => g.name.clone(),
            (None, false) => format!("{}: {}", g.name, g.bounds.join(" + ")),
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

pub fn render_sig(f: &Func) -> String {
    let mut params = Vec::new();
    for p in &f.params {
        let mods: Vec<&str> = p.mods.iter().map(String::as_str).filter(|m| *m != "in" && *m != "const").collect();
        let m = if mods.is_empty() { String::new() } else { format!("{} ", mods.join(" ")) };
        params.push(format!("{m}{}: {}", p.name, render_ty(&p.ty)));
    }
    let ret = if f.is_ctor { f.owner.clone().unwrap_or_else(|| "None".into()) } else { render_ty(&f.ret) };
    format!("{}({}) -> {ret}", render_generics(&f.generics), params.join(", "))
}

/// First sentence of a comment block, or `None` for commented-out code and
/// separator lines.
pub fn purpose(doc: &Option<Vec<String>>) -> Option<String> {
    let lines = doc.as_ref()?;
    let mut para: Vec<&str> = Vec::new();
    for l in lines {
        let l = l.trim();
        if l.is_empty() {
            if para.is_empty() {
                continue;
            }
            break;
        }
        para.push(l);
    }
    let text = para.join(" ");
    let text = text.trim();
    if text.is_empty() || text.chars().all(|c| !c.is_alphanumeric()) || text.ends_with(';') || text.ends_with('{') || text.ends_with('}') {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut end = chars.len();
    let mut depth = 0i32;
    let mut tick = false;
    for i in 0..chars.len() {
        match chars[i] {
            '`' => tick = !tick,
            '(' | '[' if !tick => depth += 1,
            ')' | ']' if !tick => depth -= 1,
            '.' | '!' | '?' if !tick && depth <= 0 && (i + 1 == chars.len() || chars[i + 1] == ' ') => {
                end = i + 1;
                break;
            }
            _ => {}
        }
    }
    let mut s: String = chars[..end].iter().collect();
    if s.chars().count() > 240 {
        s = s.chars().take(237).collect::<String>() + "...";
    }
    Some(s)
}

fn in_module(ix: &Index, f: FileId) -> bool {
    ix.files[f].p.module.is_some() || ix.files[f].p.implementing.is_some()
}

fn is_public(ix: &Index, f: FileId, mods: &[String]) -> bool {
    !in_module(ix, f) || mods.iter().any(|m| m == "public")
}

pub fn emit_module(ix: &Index, a: usize) -> String {
    let am = &ix.aids[a];
    let mut fns: Vec<usize> = (0..ix.fns.len()).filter(|&k| ix.files[ix.fns[k].file].aid == a).collect();
    fns.sort_by_key(|&k| (ix.files[ix.fns[k].file].rel.clone(), ix.func(k).line));
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for &k in &fns {
        groups.entry(ix.fns[k].aid_name.clone()).or_default().push(k);
    }
    let key = |f: FileId, line: usize| (ix.files[f].rel.clone(), line);
    let mut consts: Vec<usize> = (0..ix.consts.len()).filter(|&c| ix.files[ix.consts[c].file].aid == a).collect();
    consts.sort_by_key(|&c| key(ix.consts[c].file, ix.consts[c].line));
    let mut types: Vec<usize> = (0..ix.types.len()).filter(|&t| ix.files[ix.types[t].file].aid == a).collect();
    types.sort_by_key(|&t| key(ix.types[t].file, ix.files[ix.types[t].file].p.types[ix.types[t].idx].line));
    let mut ifaces: Vec<usize> = (0..ix.ifaces.len()).filter(|&t| ix.files[ix.ifaces[t].file].aid == a).collect();
    ifaces.sort_by_key(|&t| key(ix.ifaces[t].file, ix.files[ix.ifaces[t].file].p.ifaces[ix.ifaces[t].idx].line));

    let mut out = String::new();
    out.push_str("// [generated] Layer 1 mechanical extraction — not yet reviewed\n\n");
    let _ = writeln!(out, "@module {}", am.name);
    out.push_str("@lang slang\n");
    let _ = writeln!(out, "@version {}", am.version);
    if am.files.len() == 1 {
        if let Some(p) = file_purpose(ix, am.files[0]) {
            let _ = writeln!(out, "@purpose {p}");
        }
    }
    let deps = module_deps(ix, a, &fns);
    if !deps.is_empty() {
        let _ = writeln!(out, "@depends [{}]", deps.into_iter().collect::<Vec<_>>().join(", "));
    }
    let mut globals: Vec<(FileId, &Global)> = Vec::new();
    for &f in &am.files {
        for g in &ix.files[f].p.globals {
            if !g.is_const() && g.owner.is_none() {
                globals.push((f, g));
            }
        }
    }
    if !globals.is_empty() {
        out.push_str("@global_state\n");
        for (f, g) in globals {
            let _ = writeln!(out, "  {}: {} — {}", g.name, render_ty(&g.ty), global_desc(ix, f, g));
        }
    }
    out.push_str("@aid_version 0.2\n");

    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut emit_group = |out: &mut String, name: &str| {
        if done.insert(name.to_string()) {
            if let Some(g) = groups.get(name) {
                out.push_str("\n---\n\n");
                emit_fn(out, ix, a, g);
            }
        }
    };
    for &c in &consts {
        out.push_str("\n---\n\n");
        let ci = &ix.consts[c];
        let _ = writeln!(out, "@const {}", ci.aid_name);
        if let Some(p) = purpose(&ci.doc) {
            let _ = writeln!(out, "@purpose {p}");
        }
        if !ci.public {
            out.push_str("@visibility internal\n");
        }
        let _ = writeln!(out, "@type {}", ci.ty);
        if let Some(v) = &ci.value {
            let _ = writeln!(out, "@value {v}");
        }
        let _ = writeln!(out, "@source_file {}", ix.files[ci.file].rel);
        let _ = writeln!(out, "@source_line {}", ci.line);
    }
    for &t in &types {
        out.push_str("\n---\n\n");
        emit_type(&mut out, ix, t);
        for &m in &ix.types[t].methods {
            if ix.files[ix.fns[m].file].aid == a {
                emit_group(&mut out, &ix.fns[m].aid_name.clone());
            }
        }
    }
    // Extension methods of types from other directories, and of builtins.
    for &k in &fns {
        let foreign = match ix.fns[k].owner {
            Owner::Type(t) => ix.files[ix.types[t].file].aid != a,
            Owner::Builtin(_) => true,
            _ => false,
        };
        if foreign {
            emit_group(&mut out, &ix.fns[k].aid_name.clone());
        }
    }
    for &i in &ifaces {
        out.push_str("\n---\n\n");
        emit_iface(&mut out, ix, i);
        for &m in &ix.ifaces[i].methods {
            emit_group(&mut out, &ix.fns[m].aid_name.clone());
        }
    }
    for &k in &fns {
        if ix.fns[k].owner == Owner::Free {
            emit_group(&mut out, &ix.fns[k].aid_name.clone());
        }
    }
    out
}

/// The header comment of a file (before its first declaration).
fn file_purpose(ix: &Index, f: FileId) -> Option<String> {
    let first = ix.files[f].p.tokens.first()?;
    if ix.files[f].p.module.is_some() && first.is("module") {
        return purpose(&first.doc);
    }
    None
}

fn global_desc(ix: &Index, f: FileId, g: &Global) -> String {
    let mut parts: Vec<String> = Vec::new();
    let kind = if g.mods.iter().any(|m| m == "groupshared") {
        "groupshared"
    } else if g.mods.iter().any(|m| m == "static") {
        "static"
    } else {
        "shader parameter"
    };
    parts.push(kind.to_string());
    for a in &g.attrs {
        let n = a.name.trim_start_matches("vk::");
        match n {
            "binding" if !a.args.is_empty() => {
                let set = a.args.get(1).map(|s| format!(" set {s}")).unwrap_or_default();
                parts.push(format!("binding {}{set}", a.args[0]));
            }
            _ if a.args.is_empty() => parts.push(a.name.clone()),
            _ => parts.push(format!("{}({})", a.name, a.args.join(", "))),
        }
    }
    if let Some(r) = &g.register {
        parts.push(r.clone());
    }
    if !is_public(ix, f, &g.mods) {
        parts.push("internal".into());
    }
    let file = ix.files[f].rel.rsplit('/').next().unwrap_or("");
    format!("{} ({file}:{})", parts.join(", "), g.line)
}

fn module_deps(ix: &Index, a: usize, fns: &[usize]) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    for &k in fns {
        for &c in &ix.fns[k].calls {
            let ca = ix.files[ix.fns[c].file].aid;
            if ca != a {
                deps.insert(ix.aids[ca].name.clone());
            }
        }
    }
    for &f in &ix.aids[a].files {
        for &i in &ix.files[f].imports {
            let ia = ix.files[i].aid;
            if ia != a {
                deps.insert(ix.aids[ia].name.clone());
            }
        }
    }
    deps
}

fn call_name(ix: &Index, from: usize, c: usize) -> String {
    let ca = ix.files[ix.fns[c].file].aid;
    if ca == from {
        ix.fns[c].aid_name.clone()
    } else {
        format!("{}.{}", ix.aids[ca].name, ix.fns[c].aid_name)
    }
}

fn emit_fn(out: &mut String, ix: &Index, a: usize, group: &[usize]) {
    let first = group[0];
    let f0 = ix.func(first);
    let file = ix.fns[first].file;
    let _ = writeln!(out, "@fn {}", ix.fns[first].aid_name);
    if let Some(p) = group.iter().find_map(|&k| purpose(&ix.func(k).doc)) {
        let _ = writeln!(out, "@purpose {p}");
    }
    if !is_public(ix, file, &f0.mods) && ix.fns[first].owner == Owner::Free {
        out.push_str("@visibility internal\n");
    }
    let mut sigs: Vec<String> = Vec::new();
    for &k in group {
        let s = render_sig(ix.func(k));
        if !sigs.contains(&s) {
            sigs.push(s);
        }
    }
    for s in &sigs {
        let _ = writeln!(out, "@sig {s}");
    }
    let mut calls: Vec<String> = Vec::new();
    for &k in group {
        for &c in &ix.fns[k].calls {
            let n = call_name(ix, a, c);
            if !calls.contains(&n) && n != ix.fns[first].aid_name {
                calls.push(n);
            }
        }
    }
    if !calls.is_empty() {
        let _ = writeln!(out, "@calls [{}]", calls.join(", "));
    }
    // Entry-point attributes.
    let mut other: Vec<String> = Vec::new();
    for at in &f0.attrs {
        match at.name.as_str() {
            "shader" if !at.args.is_empty() => {
                let _ = writeln!(out, "@shader_stage {}", at.args[0]);
            }
            "numthreads" => {
                let _ = writeln!(out, "@numthreads {}", at.args.join(", "));
            }
            _ if at.args.is_empty() => other.push(at.name.clone()),
            _ => other.push(format!("{}({})", at.name, at.args.join(", "))),
        }
    }
    if !other.is_empty() {
        let _ = writeln!(out, "@attributes [{}]", other.join(", "));
    }
    let mut sem: Vec<String> = f0.params.iter().filter_map(|p| p.semantic.as_ref().map(|s| format!("{}: {s}", p.name))).collect();
    if let Some(r) = &f0.ret_semantic {
        sem.push(format!("return: {r}"));
    }
    if !sem.is_empty() {
        let _ = writeln!(out, "@semantics {}", sem.join(", "));
    }
    let _ = writeln!(out, "@source_file {}", ix.files[file].rel);
    let _ = writeln!(out, "@source_line {}", f0.line);
}

fn emit_type(out: &mut String, ix: &Index, t: usize) {
    let ti = &ix.types[t];
    let f = ti.file;
    let td = &ix.files[f].p.types[ti.idx];
    let _ = writeln!(out, "@type {}", ti.aid_name);
    let kind = match td.kind {
        TypeKind::Struct | TypeKind::CBuffer => "struct",
        TypeKind::Enum => "enum",
        TypeKind::Alias => "alias",
    };
    let _ = writeln!(out, "@kind {kind}");
    let mut p = purpose(&td.doc);
    if td.kind == TypeKind::CBuffer {
        p = Some(p.map(|p| format!("cbuffer. {p}")).unwrap_or_else(|| "cbuffer".into()));
    }
    if let Some(p) = p {
        let _ = writeln!(out, "@purpose {p}");
    }
    let g = render_generics(&td.generics);
    if !g.is_empty() {
        let _ = writeln!(out, "@generic_params {}", &g[1..g.len() - 1]);
    }
    if let Some(al) = &td.alias {
        out.push_str("@fields\n");
        let _ = writeln!(out, "  (alias): {}", render_ty(al));
    }
    if !td.fields.is_empty() {
        out.push_str("@fields\n");
        for fl in &td.fields {
            match purpose(&fl.doc) {
                Some(p) => {
                    let _ = writeln!(out, "  {}: {} — {p}", fl.name, render_ty(&fl.ty));
                }
                None => {
                    let _ = writeln!(out, "  {}: {}", fl.name, render_ty(&fl.ty));
                }
            }
        }
    }
    if !td.variants.is_empty() {
        out.push_str("@variants\n");
        for v in &td.variants {
            let val = v.value.as_ref().map(|x| format!(" = {x}")).unwrap_or_default();
            let desc = purpose(&v.doc).map(|p| format!(" — {p}")).unwrap_or_default();
            let _ = writeln!(out, "  | {}{val}{desc}", v.name);
        }
    }
    let mut seen = BTreeSet::new();
    let methods: Vec<String> = ti.methods.iter().map(|&m| ix.func(m).name.clone()).filter(|n| seen.insert(n.clone())).collect();
    if !methods.is_empty() {
        let _ = writeln!(out, "@methods {}", methods.join(", "));
    }
    if !ti.implements.is_empty() {
        let _ = writeln!(out, "@implements [{}]", ti.implements.join(", "));
    }
    let _ = writeln!(out, "@source_file {}", ix.files[f].rel);
    let _ = writeln!(out, "@source_line {}", td.line);
}

fn emit_iface(out: &mut String, ix: &Index, i: usize) {
    let ii = &ix.ifaces[i];
    let f = ii.file;
    let d = &ix.files[f].p.ifaces[ii.idx];
    let _ = writeln!(out, "@trait {}", ii.aid_name);
    if let Some(p) = purpose(&d.doc) {
        let _ = writeln!(out, "@purpose {p}");
    }
    let g = render_generics(&d.generics);
    if !g.is_empty() {
        let _ = writeln!(out, "@generic_params {}", &g[1..g.len() - 1]);
    }
    if !d.bases.is_empty() {
        let _ = writeln!(out, "@extends {}", d.bases.iter().map(render_ty).collect::<Vec<_>>().join(", "));
    }
    let (req, prov): (Vec<usize>, Vec<usize>) = ii.methods.iter().partition(|&&m| ix.func(m).body.is_none());
    if !req.is_empty() {
        out.push_str("@requires\n");
        for m in req {
            let _ = writeln!(out, "  fn {}{}", ix.func(m).name, render_sig(ix.func(m)));
        }
    }
    if !prov.is_empty() {
        out.push_str("@provided\n");
        for m in prov {
            let _ = writeln!(out, "  fn {}{}", ix.func(m).name, render_sig(ix.func(m)));
        }
    }
    if !ii.implementors.is_empty() {
        let _ = writeln!(out, "@implementors [{}]", ii.implementors.join(", "));
    }
    let _ = writeln!(out, "@source_file {}", ix.files[f].rel);
    let _ = writeln!(out, "@source_line {}", d.line);
}
