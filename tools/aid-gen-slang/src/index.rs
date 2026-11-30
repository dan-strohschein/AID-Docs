//! Project-wide index: source files grouped into AID modules (one per
//! directory), import/include resolution, per-file visibility, and the
//! entity tables `calls.rs` and `emit.rs` work from.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::lex;
use crate::parse::{self, Parsed, Ty, TypeKind};

pub type FileId = usize;

pub struct SrcFile {
    /// Path relative to the project root, `/`-separated.
    pub rel: String,
    pub stem: String,
    pub aid: usize,
    pub p: Parsed,
    /// Files whose top-level names this file can see, nearest first.
    pub visible: Vec<FileId>,
    /// Resolved `import`s.
    pub imports: Vec<FileId>,
    /// Slang module declared with `module` / `implementing` and `__include`
    /// (files of one module see each other's declarations).
    pub group: Vec<FileId>,
}

pub struct AidModule {
    pub name: String,
    pub dir: String,
    pub version: String,
    pub files: Vec<FileId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    Free,
    Type(usize),
    Iface(usize),
    /// Extension of a builtin type (`extension float3`); index into `builtin_names`.
    Builtin(usize),
}

pub struct FnInfo {
    pub file: FileId,
    pub idx: usize,
    pub owner: Owner,
    pub aid_name: String,
    pub calls: Vec<usize>,
}

pub struct TypeInfo {
    pub file: FileId,
    pub idx: usize,
    pub aid_name: String,
    pub methods: Vec<usize>,
    pub implements: Vec<String>,
}

pub struct IfaceInfo {
    pub file: FileId,
    pub idx: usize,
    pub aid_name: String,
    pub methods: Vec<usize>,
    pub implementors: Vec<String>,
}

pub struct ConstInfo {
    pub file: FileId,
    pub name: String,
    pub aid_name: String,
    pub ty: String,
    pub value: Option<String>,
    pub line: usize,
    pub doc: Option<Vec<String>>,
    pub public: bool,
}

pub struct Index {
    pub root: PathBuf,
    pub files: Vec<SrcFile>,
    pub aids: Vec<AidModule>,
    pub fns: Vec<FnInfo>,
    pub types: Vec<TypeInfo>,
    pub ifaces: Vec<IfaceInfo>,
    pub consts: Vec<ConstInfo>,
    pub builtin_names: Vec<String>,
    /// Per file: free functions, types and interfaces by source name.
    pub file_fns: Vec<HashMap<String, Vec<usize>>>,
    pub file_types: Vec<HashMap<String, usize>>,
    pub file_ifaces: Vec<HashMap<String, usize>>,
    pub builtin_methods: HashMap<String, Vec<usize>>,
    pub warnings: Vec<String>,
}

pub struct Options {
    pub version: Option<String>,
    pub include_dirs: Vec<PathBuf>,
}

pub const EXTENSIONS: &[&str] = &["slang", "slangh", "hlsl", "hlsli"];
const SKIP_DIRS: &[&str] = &["target", "node_modules", "third_party", "thirdparty", "vendor", "external", "tests", "benches", "examples", "build", "out"];

/// Shader files under `root`, sorted.
pub fn discover(root: &Path, exclude: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let rel = rel_path(root, &p);
            if exclude.iter().any(|x| crate::glob(x, &rel) || crate::glob(x, &name)) {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(p);
                }
            } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| EXTENSIONS.contains(&x)) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

pub fn rel_path(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// Module name for a directory: `<crate>/<path from the crate root>` inside
/// a Cargo package, otherwise the path from the project root.
///
/// aid-gen-rust names `<crate>/src/<rel>` as `<crate>/<rel>` (and `src/`
/// itself as `<crate>`), so a shader directory `<crate>/<rel>` whose Rust
/// twin exists gets a `-slang` suffix: `concordia-rhi/conformance-slang`.
pub fn module_name(root: &Path, dir: &Path) -> (String, Option<PathBuf>) {
    let mut d = Some(dir);
    while let Some(cur) = d {
        if let Some(name) = cargo_package(&cur.join("Cargo.toml")) {
            let rel = rel_path(cur, dir);
            let mut n = if rel.is_empty() { name.clone() } else { format!("{name}/{rel}") };
            let rust_twin = if rel.is_empty() { cur.join("src") } else { cur.join("src").join(&rel) };
            if !rel.starts_with("src/") && rel != "src" && has_rust_files(&rust_twin) {
                n.push_str("-slang");
            }
            return (n, Some(cur.to_path_buf()));
        }
        if cur == root {
            break;
        }
        d = cur.parent();
    }
    let rel = rel_path(root, dir);
    if rel.is_empty() {
        let base = root.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "shaders".into());
        (base, None)
    } else {
        (rel, None)
    }
}

fn has_rust_files(dir: &Path) -> bool {
    fs::read_dir(dir).map(|rd| rd.flatten().any(|e| e.path().extension().is_some_and(|x| x == "rs"))).unwrap_or(false)
}

fn cargo_package(manifest: &Path) -> Option<String> {
    let text = fs::read_to_string(manifest).ok()?;
    let v: toml::Value = text.parse().ok()?;
    v.get("package")?.get("name")?.as_str().map(str::to_string)
}

/// Cargo version of the crate at `dir`, resolving `version.workspace = true`.
fn cargo_version(crate_dir: &Path) -> Option<String> {
    let text = fs::read_to_string(crate_dir.join("Cargo.toml")).ok()?;
    let v: toml::Value = text.parse().ok()?;
    let ver = v.get("package")?.get("version")?;
    if let Some(s) = ver.as_str() {
        return Some(s.to_string());
    }
    if ver.get("workspace").and_then(|w| w.as_bool()) == Some(true) {
        let mut d = crate_dir.parent();
        while let Some(cur) = d {
            if let Ok(t) = fs::read_to_string(cur.join("Cargo.toml")) {
                if let Ok(w) = t.parse::<toml::Value>() {
                    if let Some(s) = w.get("workspace").and_then(|w| w.get("package")).and_then(|p| p.get("version")).and_then(|v| v.as_str()) {
                        return Some(s.to_string());
                    }
                }
            }
            d = cur.parent();
        }
    }
    None
}

impl Index {
    pub fn build(root: &Path, paths: &[PathBuf], opts: &Options, verbose: bool) -> Index {
        let mut ix = Index {
            root: root.to_path_buf(),
            files: vec![],
            aids: vec![],
            fns: vec![],
            types: vec![],
            ifaces: vec![],
            consts: vec![],
            builtin_names: vec![],
            file_fns: vec![],
            file_types: vec![],
            file_ifaces: vec![],
            builtin_methods: HashMap::new(),
            warnings: vec![],
        };
        let mut dir_aid: BTreeMap<PathBuf, usize> = BTreeMap::new();
        for p in paths {
            let Ok(src) = fs::read_to_string(p) else {
                ix.warnings.push(format!("{}: unreadable", p.display()));
                continue;
            };
            let dir = p.parent().unwrap_or(root).to_path_buf();
            let aid = *dir_aid.entry(dir.clone()).or_insert_with(|| {
                let (name, krate) = module_name(root, &dir);
                let version = opts.version.clone().or_else(|| krate.as_deref().and_then(cargo_version)).unwrap_or_else(|| "0.0.0".into());
                ix.aids.push(AidModule { name, dir: rel_path(root, &dir), version, files: vec![] });
                ix.aids.len() - 1
            });
            let parsed = parse::parse(lex::lex(&src));
            let rel = rel_path(root, p);
            if verbose {
                eprintln!("  {rel}: {} fns, {} types", parsed.funcs.len(), parsed.types.len());
            }
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            ix.aids[aid].files.push(ix.files.len());
            ix.files.push(SrcFile { rel, stem, aid, p: parsed, visible: vec![], imports: vec![], group: vec![] });
        }
        // Two directories can map to one name only through odd layouts
        // (`<crate>/shaders` for both the crate root and `shaders/`).
        let mut seen: HashMap<String, usize> = HashMap::new();
        for a in 0..ix.aids.len() {
            let n = ix.aids[a].name.clone();
            if let Some(&prev) = seen.get(&n) {
                let alt = format!("{n}/{}", ix.aids[a].dir.rsplit('/').next().unwrap_or("x"));
                ix.warnings.push(format!("module name {n} used by {} and {}; renamed the second to {alt}", ix.aids[prev].dir, ix.aids[a].dir));
                ix.aids[a].name = alt;
            } else {
                seen.insert(n, a);
            }
        }
        ix.resolve_files(&opts.include_dirs);
        ix.build_tables();
        ix
    }

    fn find_file(&self, from: FileId, rel: &str, include_dirs: &[PathBuf]) -> Option<FileId> {
        let from_dir = Path::new(&self.files[from].rel).parent().map(Path::to_path_buf).unwrap_or_default();
        let candidates: Vec<String> = {
            let mut c = vec![rel.to_string()];
            if rel.contains('_') {
                c.push(rel.replace('_', "-"));
            }
            c
        };
        for cand in &candidates {
            let local = normalize(&from_dir.join(cand));
            if let Some(f) = self.files.iter().position(|f| f.rel == local) {
                return Some(f);
            }
            for d in include_dirs {
                let abs = if d.is_absolute() { d.join(cand) } else { self.root.join(d).join(cand) };
                let r = normalize(Path::new(&rel_path(&self.root, &abs)));
                if let Some(f) = self.files.iter().position(|f| f.rel == r) {
                    return Some(f);
                }
            }
        }
        // Search paths are set by the build, which we don't see: fall back to
        // the file with this path suffix, nearest to the importing file.
        for cand in &candidates {
            let suffix = format!("/{cand}");
            let mut hits: Vec<FileId> = (0..self.files.len()).filter(|&f| self.files[f].rel == *cand || self.files[f].rel.ends_with(&suffix)).collect();
            if hits.is_empty() {
                continue;
            }
            let from_rel = &self.files[from].rel;
            hits.sort_by_key(|&f| std::cmp::Reverse(common_prefix(from_rel, &self.files[f].rel)));
            return Some(hits[0]);
        }
        None
    }

    fn resolve_files(&mut self, include_dirs: &[PathBuf]) {
        let n = self.files.len();
        // Module groups.
        let mut module_file: HashMap<String, FileId> = HashMap::new();
        for f in 0..n {
            if let Some(m) = &self.files[f].p.module {
                module_file.insert(m.clone(), f);
            }
        }
        let mut groups: Vec<Vec<FileId>> = (0..n).map(|f| vec![f]).collect();
        for f in 0..n {
            let incs = self.files[f].p.mod_includes.clone();
            for inc in incs {
                let rel = if inc.ends_with(".slang") { inc.clone() } else { format!("{}.slang", inc.replace('.', "/")) };
                if let Some(g) = self.find_file(f, &rel, include_dirs) {
                    groups[f].push(g);
                    groups[g].push(f);
                }
            }
            if let Some(m) = self.files[f].p.implementing.clone() {
                let owner = module_file.get(&m).copied().or_else(|| self.find_file(f, &format!("{}.slang", m.replace('.', "/")), include_dirs));
                if let Some(o) = owner {
                    groups[f].push(o);
                    groups[o].push(f);
                }
            }
        }
        // Close groups transitively.
        for f in 0..n {
            let mut seen: HashSet<FileId> = HashSet::new();
            let mut stack = vec![f];
            while let Some(x) = stack.pop() {
                if seen.insert(x) {
                    stack.extend(groups[x].iter().copied());
                }
            }
            let mut g: Vec<FileId> = seen.into_iter().collect();
            g.sort();
            g.retain(|&x| x != f);
            g.insert(0, f);
            self.files[f].group = g;
        }
        // Imports and #includes.
        let mut imports: Vec<Vec<(FileId, bool)>> = vec![vec![]; n];
        let mut includes: Vec<Vec<FileId>> = vec![vec![]; n];
        for f in 0..n {
            for imp in self.files[f].p.imports.clone() {
                let rel = if imp.name.ends_with(".slang") { imp.name.clone() } else { format!("{}.slang", imp.name.replace('.', "/")) };
                match self.find_file(f, &rel, include_dirs) {
                    Some(t) => imports[f].push((t, imp.exported)),
                    None => {} // a library module (slang's own, or outside the project)
                }
            }
            for inc in self.files[f].p.pp_includes.clone() {
                if let Some(t) = self.find_file(f, &inc, include_dirs) {
                    includes[f].push(t);
                }
            }
        }
        for f in 0..n {
            self.files[f].imports = imports[f].iter().map(|x| x.0).collect();
        }
        // visible(F) = group(F) + #included files (and what they see) +
        // imported modules' groups + their `__exported import`s.
        for f in 0..n {
            let mut vis: Vec<FileId> = Vec::new();
            let mut seen: HashSet<FileId> = HashSet::new();
            let mut push = |x: FileId, vis: &mut Vec<FileId>| {
                if seen.insert(x) {
                    vis.push(x);
                    true
                } else {
                    false
                }
            };
            let group = self.files[f].group.clone();
            // Textual scope: the group plus #includes, transitively.
            let mut textual: Vec<FileId> = Vec::new();
            let mut stack: Vec<FileId> = group.clone();
            stack.reverse();
            while let Some(x) = stack.pop() {
                if push(x, &mut vis) {
                    textual.push(x);
                    for &i in includes[x].iter().rev() {
                        stack.push(i);
                    }
                }
            }
            // Imports of anything in the textual scope.
            let mut queue: Vec<FileId> = Vec::new();
            for &x in &textual {
                for &(t, _) in &imports[x] {
                    queue.push(t);
                }
            }
            let mut k = 0;
            while k < queue.len() {
                let t = queue[k];
                k += 1;
                for &g in &self.files[t].group.clone() {
                    if push(g, &mut vis) {
                        for &i in &includes[g] {
                            queue.push(i);
                        }
                        for &(t2, exported) in &imports[g] {
                            if exported {
                                queue.push(t2);
                            }
                        }
                    }
                }
            }
            self.files[f].visible = vis;
        }
    }

    fn build_tables(&mut self) {
        let n = self.files.len();
        self.file_fns = vec![HashMap::new(); n];
        self.file_types = vec![HashMap::new(); n];
        self.file_ifaces = vec![HashMap::new(); n];
        for f in 0..n {
            for (k, t) in self.files[f].p.types.iter().enumerate() {
                if self.file_types[f].contains_key(&t.name) {
                    continue;
                }
                self.file_types[f].insert(t.name.clone(), self.types.len());
                self.types.push(TypeInfo { file: f, idx: k, aid_name: String::new(), methods: vec![], implements: vec![] });
            }
            for (k, t) in self.files[f].p.ifaces.iter().enumerate() {
                if self.file_ifaces[f].contains_key(&t.name) {
                    continue;
                }
                self.file_ifaces[f].insert(t.name.clone(), self.ifaces.len());
                self.ifaces.push(IfaceInfo { file: f, idx: k, aid_name: String::new(), methods: vec![], implementors: vec![] });
            }
        }
        // Functions and methods.
        for f in 0..n {
            for k in 0..self.files[f].p.funcs.len() {
                let func = &self.files[f].p.funcs[k];
                let owner = match &func.owner {
                    None => Owner::Free,
                    Some(o) => match self.lookup_type(f, o) {
                        Some(TyRef::Type(t)) => Owner::Type(t),
                        Some(TyRef::Iface(i)) => Owner::Iface(i),
                        _ => {
                            let b = match self.builtin_names.iter().position(|b| b == o) {
                                Some(b) => b,
                                None => {
                                    self.builtin_names.push(o.clone());
                                    self.builtin_names.len() - 1
                                }
                            };
                            Owner::Builtin(b)
                        }
                    },
                };
                let id = self.fns.len();
                let name = func.name.clone();
                self.fns.push(FnInfo { file: f, idx: k, owner, aid_name: String::new(), calls: vec![] });
                match owner {
                    Owner::Free => self.file_fns[f].entry(name).or_default().push(id),
                    Owner::Type(t) => self.types[t].methods.push(id),
                    Owner::Iface(i) => self.ifaces[i].methods.push(id),
                    Owner::Builtin(b) => self.builtin_methods.entry(self.builtin_names[b].clone()).or_default().push(id),
                }
            }
        }
        // Conformances: `struct A : IFoo` and `extension A : IFoo`.
        for t in 0..self.types.len() {
            let (f, k) = (self.types[t].file, self.types[t].idx);
            let td = &self.files[f].p.types[k];
            if td.kind != TypeKind::Struct {
                continue;
            }
            let bases: Vec<String> = td.bases.iter().map(|b| b.name.clone()).collect();
            let tname = td.name.clone();
            for b in bases {
                self.add_conformance(f, t, &tname, &b);
            }
        }
        for f in 0..n {
            for (target, bases) in self.files[f].p.extensions.clone() {
                if let Some(TyRef::Type(t)) = self.lookup_type(f, &target) {
                    for b in &bases {
                        self.add_conformance(f, t, &target, &b.name);
                    }
                }
            }
        }
        // Constants: `static const` globals and object-like #defines.
        for f in 0..n {
            let in_module = self.files[f].p.module.is_some() || self.files[f].p.implementing.is_some();
            let globals = self.files[f].p.globals.clone();
            for g in globals.iter().filter(|g| g.is_const()) {
                let name = match &g.owner {
                    Some(o) => format!("{o}.{}", g.name),
                    None => g.name.clone(),
                };
                if self.consts.iter().any(|c| c.file == f && c.name == name) {
                    continue;
                }
                self.consts.push(ConstInfo {
                    file: f,
                    name,
                    aid_name: String::new(),
                    ty: crate::emit::render_ty(&g.ty),
                    value: g.value.clone(),
                    line: g.line,
                    doc: g.doc.clone(),
                    public: !in_module || g.mods.iter().any(|m| m == "public"),
                });
            }
            for d in self.files[f].p.defines.clone() {
                if d.value.is_empty() || self.consts.iter().any(|c| c.file == f && c.name == d.name) {
                    continue; // include guards and feature switches
                }
                self.consts.push(ConstInfo { file: f, name: d.name.clone(), aid_name: String::new(), ty: literal_type(&d.value).into(), value: Some(d.value.clone()), line: d.line, doc: d.doc.clone(), public: true });
            }
        }
        self.assign_aid_names();
    }

    fn add_conformance(&mut self, f: FileId, t: usize, tname: &str, base: &str) {
        if !self.types[t].implements.iter().any(|x| x == base) {
            self.types[t].implements.push(base.to_string());
        }
        if let Some(TyRef::Iface(i)) = self.lookup_type(f, base) {
            if !self.ifaces[i].implementors.iter().any(|x| x == tname) {
                self.ifaces[i].implementors.push(tname.to_string());
            }
        }
    }

    /// Names that two files of one directory both define are qualified by
    /// the file stem: `gather::Push`, `temporal::Push`.
    fn assign_aid_names(&mut self) {
        for a in 0..self.aids.len() {
            let mut count: HashMap<String, HashSet<FileId>> = HashMap::new();
            for &f in &self.aids[a].files {
                let p = &self.files[f].p;
                let names = p
                    .funcs
                    .iter()
                    .filter(|x| x.owner.is_none())
                    .map(|x| x.name.clone())
                    .chain(p.types.iter().map(|t| t.name.clone()))
                    .chain(p.ifaces.iter().map(|t| t.name.clone()))
                    .chain(self.consts.iter().filter(|c| c.file == f).map(|c| c.name.clone()))
                    .chain(p.funcs.iter().filter_map(|x| x.owner.as_ref().filter(|o| self.lookup_type(f, o).is_none()).map(|o| format!("{o}.{}", x.name))));
                for n in names {
                    count.entry(n).or_default().insert(f);
                }
            }
            let qual = |f: FileId, n: &str, files: &[SrcFile]| -> String {
                if count.get(n).is_some_and(|s| s.len() > 1) {
                    format!("{}::{n}", files[f].stem)
                } else {
                    n.to_string()
                }
            };
            for t in 0..self.types.len() {
                let f = self.types[t].file;
                if self.files[f].aid == a {
                    self.types[t].aid_name = qual(f, &self.files[f].p.types[self.types[t].idx].name, &self.files);
                }
            }
            for t in 0..self.ifaces.len() {
                let f = self.ifaces[t].file;
                if self.files[f].aid == a {
                    self.ifaces[t].aid_name = qual(f, &self.files[f].p.ifaces[self.ifaces[t].idx].name, &self.files);
                }
            }
            for c in 0..self.consts.len() {
                let f = self.consts[c].file;
                if self.files[f].aid == a {
                    self.consts[c].aid_name = qual(f, &self.consts[c].name.clone(), &self.files);
                }
            }
            for k in 0..self.fns.len() {
                let f = self.fns[k].file;
                if self.files[f].aid != a {
                    continue;
                }
                let name = self.files[f].p.funcs[self.fns[k].idx].name.clone();
                self.fns[k].aid_name = match self.fns[k].owner {
                    Owner::Free => qual(f, &name, &self.files),
                    Owner::Builtin(b) => qual(f, &format!("{}.{name}", self.builtin_names[b]), &self.files),
                    _ => String::new(), // after types are named (below)
                };
            }
        }
        for k in 0..self.fns.len() {
            let f = self.fns[k].file;
            let name = self.files[f].p.funcs[self.fns[k].idx].name.clone();
            match self.fns[k].owner {
                Owner::Type(t) => {
                    // A method defined in another directory (an extension)
                    // keeps the type's unqualified name.
                    let tn = if self.files[self.types[t].file].aid == self.files[f].aid { self.types[t].aid_name.clone() } else { self.type_src_name(t) };
                    self.fns[k].aid_name = format!("{tn}.{name}");
                }
                Owner::Iface(i) => {
                    self.fns[k].aid_name = format!("{}.{name}", self.ifaces[i].aid_name);
                }
                _ => {}
            }
        }
    }

    pub fn type_src_name(&self, t: usize) -> String {
        self.files[self.types[t].file].p.types[self.types[t].idx].name.clone()
    }

    pub fn lookup_type(&self, f: FileId, name: &str) -> Option<TyRef> {
        let name = name.rsplit('.').next().unwrap_or(name);
        for &v in &self.files[f].visible {
            if let Some(&t) = self.file_types.get(v).and_then(|m| m.get(name)) {
                return Some(TyRef::Type(t));
            }
            if let Some(&i) = self.file_ifaces.get(v).and_then(|m| m.get(name)) {
                return Some(TyRef::Iface(i));
            }
        }
        None
    }

    pub fn lookup_fn(&self, f: FileId, name: &str) -> Vec<usize> {
        for &v in &self.files[f].visible {
            if let Some(ids) = self.file_fns[v].get(name) {
                return ids.clone();
            }
        }
        vec![]
    }

    pub fn lookup_global(&self, f: FileId, name: &str) -> Option<(FileId, Ty)> {
        for &v in &self.files[f].visible {
            if let Some(g) = self.files[v].p.globals.iter().find(|g| g.name == name && g.owner.is_none()) {
                return Some((v, g.ty.clone()));
            }
        }
        None
    }

    pub fn func(&self, id: usize) -> &parse::Func {
        &self.files[self.fns[id].file].p.funcs[self.fns[id].idx]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TyRef {
    Type(usize),
    Iface(usize),
}

fn literal_type(v: &str) -> &'static str {
    let v = v.trim().trim_start_matches('(').trim_end_matches(')').trim_start_matches('-');
    if v == "true" || v == "false" {
        return "bool";
    }
    if v.starts_with('"') {
        return "str";
    }
    let lower = v.to_ascii_lowercase();
    if lower.starts_with("0x") {
        return if lower.ends_with('u') { "uint" } else { "int" };
    }
    if !v.is_empty() && v.chars().next().unwrap().is_ascii_digit() || v.starts_with('.') {
        if v.chars().all(|c| c.is_ascii_digit()) {
            return "int";
        }
        if lower.ends_with('u') && lower[..lower.len() - 1].chars().all(|c| c.is_ascii_digit()) {
            return "uint";
        }
        if lower.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'f' | 'h' | '+' | '-')) {
            return if lower.ends_with('h') { "half" } else { "float" };
        }
    }
    "macro"
}

fn normalize(p: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                parts.pop();
            }
            std::path::Component::CurDir => {}
            other => parts.push(other.as_os_str().to_string_lossy().to_string()),
        }
    }
    parts.join("/")
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).count()
}
