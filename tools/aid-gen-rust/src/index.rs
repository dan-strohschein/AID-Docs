//! Pass 1: parse every source file and build a workspace-wide symbol index.
//!
//! The index mirrors Rust's module tree (crate → modules → items) closely
//! enough to resolve paths, `use` imports, glob imports and re-exports, and
//! records every type, trait, function, method and constant together with the
//! syntax needed later for signatures and call-graph inference.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use syn::{Attribute, Item, UseTree, Visibility};

use crate::workspace::{skip_dir, CrateInfo};

pub type ModId = usize;
pub type TypeId = usize;
pub type TraitId = usize;
pub type FnId = usize;
pub type ConstId = usize;
pub type AidId = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Def {
    Mod(ModId),
    Type(TypeId),
    Trait(TraitId),
    Fn(FnId),
    Const(ConstId),
}

#[derive(Debug, Clone)]
pub struct UsePath {
    pub segs: Vec<String>,
    pub leading_colon: bool,
}

pub struct Module {
    pub krate: usize,
    pub path: Vec<String>,
    pub parent: Option<ModId>,
    pub aid: AidId,
    pub defs: HashMap<String, Vec<Def>>,
    pub uses: HashMap<String, Vec<UsePath>>,
    pub globs: Vec<UsePath>,
    pub purpose: Option<String>,
    /// File that defines this module (`a.rs`, `a/mod.rs`, or the file holding an inline `mod a {}`).
    pub file: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeKind {
    Struct,
    Enum,
    Union,
    Alias,
}

pub struct TypeInfo {
    pub name: String,
    pub module: ModId,
    pub aid: AidId,
    pub aid_name: String,
    pub kind: TypeKind,
    pub public: bool,
    pub purpose: Option<String>,
    pub deprecated: Option<String>,
    pub file: usize,
    pub line: usize,
    pub generics: syn::Generics,
    /// Struct/union fields. Tuple-struct fields are named "0", "1", …
    pub fields: Vec<FieldInfo>,
    pub tuple: bool,
    pub variants: Vec<syn::Variant>,
    pub alias: Option<syn::Type>,
    pub derives: Vec<String>,
    pub methods: Vec<FnId>,
    pub method_by_name: HashMap<String, FnId>,
    /// Traits implemented via `impl Trait for Type` (resolved id when local).
    pub traits: Vec<(Option<TraitId>, String)>,
    pub emitted: bool,
}

pub struct FieldInfo {
    pub name: String,
    pub ty: syn::Type,
    pub purpose: Option<String>,
    pub public: bool,
}

pub struct TraitInfo {
    pub name: String,
    pub module: ModId,
    pub aid: AidId,
    pub aid_name: String,
    pub public: bool,
    pub purpose: Option<String>,
    pub deprecated: Option<String>,
    pub file: usize,
    pub line: usize,
    pub generics: syn::Generics,
    pub supertraits: Vec<syn::TypeParamBound>,
    pub super_ids: Vec<TraitId>,
    pub methods: Vec<FnId>,
    pub method_by_name: HashMap<String, FnId>,
    pub implementors: Vec<String>,
    pub emitted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Free,
    Type(TypeId),
    Trait(TraitId),
}

pub struct FnInfo {
    pub name: String,
    pub module: ModId,
    pub aid: AidId,
    pub aid_name: String,
    pub owner: Owner,
    /// For methods in `impl Trait for Type`: the trait as written.
    pub trait_impl: Option<String>,
    pub sig: syn::Signature,
    pub body: Option<syn::Block>,
    /// Generic parameters of the enclosing impl/trait (bounds used for inference).
    pub outer_generics: syn::Generics,
    pub public: bool,
    pub purpose: Option<String>,
    pub deprecated: Option<String>,
    pub file: usize,
    pub line: usize,
    pub emitted: bool,
    pub calls: Vec<FnId>,
    pub env: Vec<String>,
    /// `"x.slang", "entry"` string pairs in calls (see `shaders.rs`).
    pub shader_refs: Vec<(String, String)>,
    /// Those refs resolved to qualified shader entries.
    pub shader_calls: Vec<String>,
}

pub struct ConstInfo {
    pub name: String,
    pub module: ModId,
    pub aid: AidId,
    pub aid_name: String,
    pub ty: syn::Type,
    pub value: Option<String>,
    pub is_static: bool,
    pub mutable: bool,
    pub public: bool,
    pub purpose: Option<String>,
    pub file: usize,
    pub line: usize,
    pub emitted: bool,
}

pub struct AidModule {
    pub name: String,
    pub krate: usize,
    /// Rust module path (within the crate) of the directory this AID module covers.
    pub dir_path: Vec<String>,
    /// Directory relative to the workspace root.
    #[allow(dead_code)]
    pub rel_dir: String,
    pub purpose: Option<String>,
}

pub struct SourceFile {
    pub rel: String,
    pub text: String,
}

pub struct Index {
    pub root: PathBuf,
    pub crates: Vec<CrateInfo>,
    pub crate_root: Vec<ModId>,
    pub crate_by_ident: HashMap<String, usize>,
    pub modules: Vec<Module>,
    pub mod_by_key: HashMap<(usize, Vec<String>), ModId>,
    pub types: Vec<TypeInfo>,
    pub traits: Vec<TraitInfo>,
    pub fns: Vec<FnInfo>,
    pub consts: Vec<ConstInfo>,
    pub aids: Vec<AidModule>,
    pub aid_by_key: HashMap<(usize, Vec<String>), AidId>,
    pub files: Vec<SourceFile>,
    pub warnings: Vec<String>,
}

pub struct Options {
    pub include_internal: bool,
}

struct ParsedFile {
    krate: usize,
    mod_path: Vec<String>,
    dir_path: Vec<String>,
    file_idx: usize,
    ast: syn::File,
}

impl Index {
    pub fn build(root: &Path, crates: Vec<CrateInfo>, verbose: bool) -> Index {
        let mut ix = Index {
            root: root.to_path_buf(),
            crate_by_ident: crates.iter().enumerate().map(|(i, c)| (c.ident.clone(), i)).collect(),
            crates,
            crate_root: vec![],
            modules: vec![],
            mod_by_key: HashMap::new(),
            types: vec![],
            traits: vec![],
            fns: vec![],
            consts: vec![],
            aids: vec![],
            aid_by_key: HashMap::new(),
            files: vec![],
            warnings: vec![],
        };

        // Parse everything first so `#[cfg(test)] mod x;` can exclude files.
        let mut parsed: Vec<ParsedFile> = Vec::new();
        for ci in 0..ix.crates.len() {
            let src = ix.crates[ci].dir.join("src");
            let mut files = Vec::new();
            collect_rs(&src, &mut files);
            files.sort();
            if verbose {
                eprintln!("Parsing crate {} ({} files)", ix.crates[ci].name, files.len());
            }
            for path in files {
                let Ok(text) = fs::read_to_string(&path) else { continue };
                let rel_src = path.strip_prefix(&src).unwrap().to_path_buf();
                let (mod_path, dir_path) = module_path_for(&rel_src);
                let rel = rel_to(root, &path);
                let ast = match syn::parse_file(&text) {
                    Ok(a) => a,
                    Err(e) => {
                        let lc = e.span().start();
                        ix.warnings.push(format!("{rel}:{}: parse error: {e} (file skipped)", lc.line));
                        continue;
                    }
                };
                let file_idx = ix.files.len();
                ix.files.push(SourceFile { rel, text });
                parsed.push(ParsedFile { krate: ci, mod_path, dir_path, file_idx, ast });
            }
        }

        // Modules declared `#[cfg(test)] mod x;` (and their children) are tests.
        let mut test_mods: HashSet<(usize, Vec<String>)> = HashSet::new();
        for pf in &parsed {
            for item in &pf.ast.items {
                if let Item::Mod(m) = item {
                    if m.content.is_none() && is_test_attrs(&m.attrs) {
                        let mut p = pf.mod_path.clone();
                        p.push(m.ident.to_string());
                        test_mods.insert((pf.krate, p));
                    }
                }
            }
        }
        let is_test_path = |k: usize, p: &[String]| (1..=p.len()).any(|n| test_mods.contains(&(k, p[..n].to_vec())));

        for ci in 0..ix.crates.len() {
            let aid = ix.aid_for(ci, &[]);
            let m = ix.new_module(ci, vec![], None, aid);
            ix.crate_root.push(m);
        }

        let mut pending_impls: Vec<(ModId, syn::ItemImpl, usize)> = Vec::new();
        for pf in parsed {
            // Every source directory gets an AID module, even one holding only tests.
            let aid = ix.aid_for(pf.krate, &pf.dir_path);
            if is_test_path(pf.krate, &pf.mod_path) {
                continue;
            }
            let m = ix.module(pf.krate, &pf.mod_path, aid);
            ix.modules[m].aid = aid;
            ix.modules[m].file = Some(pf.file_idx);
            if let Some(p) = doc_purpose(&pf.ast.attrs) {
                ix.modules[m].purpose = Some(p);
            }
            ix.collect_items(m, aid, pf.file_idx, &pf.ast.items, &mut pending_impls);
        }

        for (m, imp, file) in pending_impls {
            ix.add_impl(m, &imp, file);
        }
        // Supertraits.
        for t in 0..ix.traits.len() {
            let m = ix.traits[t].module;
            let bounds = ix.traits[t].supertraits.clone();
            let ids: Vec<TraitId> = bounds
                .iter()
                .filter_map(|b| match b {
                    syn::TypeParamBound::Trait(tb) => ix.resolve_trait_path(m, &tb.path),
                    _ => None,
                })
                .collect();
            ix.traits[t].super_ids = ids;
        }
        // Module purposes on AID modules: the doc of the module the directory represents.
        for a in 0..ix.aids.len() {
            let key = (ix.aids[a].krate, ix.aids[a].dir_path.clone());
            if let Some(&m) = ix.mod_by_key.get(&key) {
                ix.aids[a].purpose = ix.modules[m].purpose.clone();
            }
        }
        ix
    }

    fn aid_for(&mut self, krate: usize, dir_path: &[String]) -> AidId {
        let key = (krate, dir_path.to_vec());
        if let Some(&a) = self.aid_by_key.get(&key) {
            return a;
        }
        let c = &self.crates[krate];
        let name = if dir_path.is_empty() {
            c.name.clone()
        } else {
            format!("{}/{}", c.name, dir_path.join("/"))
        };
        let mut dir = c.dir.join("src");
        for s in dir_path {
            dir.push(s);
        }
        let rel_dir = rel_to(&self.root, &dir);
        self.aids.push(AidModule { name, krate, dir_path: dir_path.to_vec(), rel_dir, purpose: None });
        self.aid_by_key.insert(key, self.aids.len() - 1);
        self.aids.len() - 1
    }

    fn new_module(&mut self, krate: usize, path: Vec<String>, parent: Option<ModId>, aid: AidId) -> ModId {
        let id = self.modules.len();
        self.mod_by_key.insert((krate, path.clone()), id);
        if let (Some(p), Some(name)) = (parent, path.last()) {
            self.modules[p].defs.entry(name.clone()).or_default().push(Def::Mod(id));
        }
        self.modules.push(Module {
            krate,
            path,
            parent,
            aid,
            defs: HashMap::new(),
            uses: HashMap::new(),
            globs: vec![],
            purpose: None,
            file: None,
        });
        id
    }

    /// Get or create the module at `path`, creating missing parents.
    fn module(&mut self, krate: usize, path: &[String], aid: AidId) -> ModId {
        if let Some(&m) = self.mod_by_key.get(&(krate, path.to_vec())) {
            return m;
        }
        let parent = if path.is_empty() {
            None
        } else {
            let pa = self.modules[self.crate_root[krate]].aid;
            Some(self.module(krate, &path[..path.len() - 1], pa))
        };
        self.new_module(krate, path.to_vec(), parent, aid)
    }

    fn add_def(&mut self, m: ModId, name: &str, d: Def) {
        self.modules[m].defs.entry(name.to_string()).or_default().push(d);
    }

    fn collect_items(&mut self, m: ModId, aid: AidId, file: usize, items: &[Item], impls: &mut Vec<(ModId, syn::ItemImpl, usize)>) {
        for item in items {
            match item {
                Item::Fn(f) => {
                    if is_test_attrs(&f.attrs) {
                        continue;
                    }
                    let id = self.push_fn(FnInfo {
                        name: f.sig.ident.to_string(),
                        module: m,
                        aid,
                        aid_name: String::new(),
                        owner: Owner::Free,
                        trait_impl: None,
                        sig: f.sig.clone(),
                        body: Some((*f.block).clone()),
                        outer_generics: syn::Generics::default(),
                        public: is_pub(&f.vis),
                        purpose: doc_purpose(&f.attrs),
                        deprecated: deprecated(&f.attrs),
                        file,
                        line: f.sig.ident.span().start().line,
                        emitted: false,
                        calls: vec![],
                        env: vec![],
                        shader_refs: vec![],
                        shader_calls: vec![],
                    });
                    self.add_def(m, &f.sig.ident.to_string(), Def::Fn(id));
                }
                Item::Struct(s) => {
                    if is_test_attrs(&s.attrs) {
                        continue;
                    }
                    let (fields, tuple) = fields_of(&s.fields);
                    let id = self.push_type(m, aid, file, &s.ident, &s.vis, &s.attrs, &s.generics, TypeKind::Struct);
                    self.types[id].fields = fields;
                    self.types[id].tuple = tuple;
                }
                Item::Enum(e) => {
                    if is_test_attrs(&e.attrs) {
                        continue;
                    }
                    let id = self.push_type(m, aid, file, &e.ident, &e.vis, &e.attrs, &e.generics, TypeKind::Enum);
                    self.types[id].variants = e.variants.iter().cloned().collect();
                }
                Item::Union(u) => {
                    let id = self.push_type(m, aid, file, &u.ident, &u.vis, &u.attrs, &u.generics, TypeKind::Union);
                    self.types[id].fields = fields_of(&syn::Fields::Named(u.fields.clone())).0;
                }
                Item::Type(t) => {
                    if is_test_attrs(&t.attrs) {
                        continue;
                    }
                    let id = self.push_type(m, aid, file, &t.ident, &t.vis, &t.attrs, &t.generics, TypeKind::Alias);
                    self.types[id].alias = Some((*t.ty).clone());
                }
                Item::Trait(t) => {
                    if is_test_attrs(&t.attrs) {
                        continue;
                    }
                    let tid = self.traits.len();
                    self.traits.push(TraitInfo {
                        name: t.ident.to_string(),
                        module: m,
                        aid,
                        aid_name: String::new(),
                        public: is_pub(&t.vis),
                        purpose: doc_purpose(&t.attrs),
                        deprecated: deprecated(&t.attrs),
                        file,
                        line: t.ident.span().start().line,
                        generics: t.generics.clone(),
                        supertraits: t.supertraits.iter().cloned().collect(),
                        super_ids: vec![],
                        methods: vec![],
                        method_by_name: HashMap::new(),
                        implementors: vec![],
                        emitted: false,
                    });
                    self.add_def(m, &t.ident.to_string(), Def::Trait(tid));
                    for ti in &t.items {
                        if let syn::TraitItem::Fn(tf) = ti {
                            let fid = self.push_fn(FnInfo {
                                name: tf.sig.ident.to_string(),
                                module: m,
                                aid,
                                aid_name: String::new(),
                                owner: Owner::Trait(tid),
                                trait_impl: None,
                                sig: tf.sig.clone(),
                                body: tf.default.clone(),
                                outer_generics: t.generics.clone(),
                                public: is_pub(&t.vis),
                                purpose: doc_purpose(&tf.attrs),
                                deprecated: deprecated(&tf.attrs),
                                file,
                                line: tf.sig.ident.span().start().line,
                                emitted: false,
                                calls: vec![],
                                env: vec![],
                                shader_refs: vec![],
                                shader_calls: vec![],
                            });
                            self.traits[tid].methods.push(fid);
                            self.traits[tid].method_by_name.insert(tf.sig.ident.to_string(), fid);
                        }
                    }
                }
                Item::Impl(imp) => {
                    if !is_test_attrs(&imp.attrs) {
                        impls.push((m, imp.clone(), file));
                    }
                }
                Item::Const(c) => {
                    if is_test_attrs(&c.attrs) {
                        continue;
                    }
                    let value = self.span_text(file, &c.expr);
                    let id = self.push_const(ConstInfo {
                        name: c.ident.to_string(),
                        module: m,
                        aid,
                        aid_name: String::new(),
                        ty: (*c.ty).clone(),
                        value,
                        is_static: false,
                        mutable: false,
                        public: is_pub(&c.vis),
                        purpose: doc_purpose(&c.attrs),
                        file,
                        line: c.ident.span().start().line,
                        emitted: false,
                    });
                    self.add_def(m, &c.ident.to_string(), Def::Const(id));
                }
                Item::Static(s) => {
                    if is_test_attrs(&s.attrs) {
                        continue;
                    }
                    let value = self.span_text(file, &s.expr);
                    let id = self.push_const(ConstInfo {
                        name: s.ident.to_string(),
                        module: m,
                        aid,
                        aid_name: String::new(),
                        ty: (*s.ty).clone(),
                        value,
                        is_static: true,
                        mutable: matches!(s.mutability, syn::StaticMutability::Mut(_)),
                        public: is_pub(&s.vis),
                        purpose: doc_purpose(&s.attrs),
                        file,
                        line: s.ident.span().start().line,
                        emitted: false,
                    });
                    self.add_def(m, &s.ident.to_string(), Def::Const(id));
                }
                Item::Mod(md) => {
                    if is_test_attrs(&md.attrs) {
                        continue;
                    }
                    if let Some((_, inner)) = &md.content {
                        let mut p = self.modules[m].path.clone();
                        p.push(md.ident.to_string());
                        let k = self.modules[m].krate;
                        let child = self.module(k, &p, aid);
                        self.modules[child].aid = aid;
                        self.modules[child].file = Some(file);
                        if let Some(pp) = doc_purpose(&md.attrs) {
                            self.modules[child].purpose = Some(pp);
                        }
                        self.collect_items(child, aid, file, inner, impls);
                    } else if let Some(pp) = doc_purpose(&md.attrs) {
                        // `/// doc` on `mod x;` documents module x.
                        let mut p = self.modules[m].path.clone();
                        p.push(md.ident.to_string());
                        let k = self.modules[m].krate;
                        if let Some(&child) = self.mod_by_key.get(&(k, p)) {
                            self.modules[child].purpose.get_or_insert(pp);
                        }
                    }
                }
                Item::Use(u) => {
                    if is_test_attrs(&u.attrs) {
                        continue;
                    }
                    let mut prefix = Vec::new();
                    self.flatten_use(m, &u.tree, &mut prefix, u.leading_colon.is_some());
                }
                _ => {}
            }
        }
    }

    fn flatten_use(&mut self, m: ModId, tree: &UseTree, prefix: &mut Vec<String>, lc: bool) {
        match tree {
            UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                self.flatten_use(m, &p.tree, prefix, lc);
                prefix.pop();
            }
            UseTree::Name(n) => {
                let ident = n.ident.to_string();
                if ident == "self" {
                    if let Some(last) = prefix.last().cloned() {
                        self.modules[m].uses.entry(last).or_default().push(UsePath { segs: prefix.clone(), leading_colon: lc });
                    }
                } else {
                    let mut segs = prefix.clone();
                    segs.push(ident.clone());
                    self.modules[m].uses.entry(ident).or_default().push(UsePath { segs, leading_colon: lc });
                }
            }
            UseTree::Rename(r) => {
                let alias = r.rename.to_string();
                if alias == "_" {
                    return;
                }
                let mut segs = prefix.clone();
                if r.ident != "self" {
                    segs.push(r.ident.to_string());
                }
                self.modules[m].uses.entry(alias).or_default().push(UsePath { segs, leading_colon: lc });
            }
            UseTree::Glob(_) => {
                self.modules[m].globs.push(UsePath { segs: prefix.clone(), leading_colon: lc });
            }
            UseTree::Group(g) => {
                for t in &g.items {
                    self.flatten_use(m, t, prefix, lc);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_type(
        &mut self,
        m: ModId,
        aid: AidId,
        file: usize,
        ident: &syn::Ident,
        vis: &Visibility,
        attrs: &[Attribute],
        generics: &syn::Generics,
        kind: TypeKind,
    ) -> TypeId {
        let id = self.types.len();
        self.types.push(TypeInfo {
            name: ident.to_string(),
            module: m,
            aid,
            aid_name: String::new(),
            kind,
            public: is_pub(vis),
            purpose: doc_purpose(attrs),
            deprecated: deprecated(attrs),
            file,
            line: ident.span().start().line,
            generics: generics.clone(),
            fields: vec![],
            tuple: false,
            variants: vec![],
            alias: None,
            derives: derives(attrs),
            methods: vec![],
            method_by_name: HashMap::new(),
            traits: vec![],
            emitted: false,
        });
        self.add_def(m, &ident.to_string(), Def::Type(id));
        id
    }

    fn push_fn(&mut self, f: FnInfo) -> FnId {
        self.fns.push(f);
        self.fns.len() - 1
    }

    fn push_const(&mut self, c: ConstInfo) -> ConstId {
        self.consts.push(c);
        self.consts.len() - 1
    }

    fn add_impl(&mut self, m: ModId, imp: &syn::ItemImpl, file: usize) {
        let Some(tid) = self.resolve_self_type(m, &imp.self_ty) else {
            return; // impl on a foreign or generic type: no local entry to attach to
        };
        let trait_info = imp.trait_.as_ref().map(|(_, path, _)| {
            let r = crate::types::Render { self_name: None };
            (self.resolve_trait_path(m, path), r.path(path))
        });
        if let Some((trait_id, name)) = &trait_info {
            if !self.types[tid].traits.iter().any(|(_, n)| n == name) {
                self.types[tid].traits.push((*trait_id, name.clone()));
            }
            if let Some(t) = trait_id {
                let tn = self.types[tid].name.clone();
                if !self.traits[*t].implementors.contains(&tn) {
                    self.traits[*t].implementors.push(tn);
                }
            }
        }
        let aid = self.modules[m].aid;
        for it in &imp.items {
            let syn::ImplItem::Fn(f) = it else { continue };
            if is_test_attrs(&f.attrs) {
                continue;
            }
            let name = f.sig.ident.to_string();
            let fid = self.push_fn(FnInfo {
                name: name.clone(),
                module: m,
                aid,
                aid_name: String::new(),
                owner: Owner::Type(tid),
                trait_impl: trait_info.as_ref().map(|(_, n)| n.clone()),
                sig: f.sig.clone(),
                body: Some(f.block.clone()),
                outer_generics: imp.generics.clone(),
                public: is_pub(&f.vis) || trait_info.is_some(),
                purpose: doc_purpose(&f.attrs),
                deprecated: deprecated(&f.attrs),
                file,
                line: f.sig.ident.span().start().line,
                emitted: false,
                calls: vec![],
                env: vec![],
                shader_refs: vec![],
                shader_calls: vec![],
            });
            let t = &mut self.types[tid];
            t.methods.push(fid);
            // Inherent methods win over trait methods for `x.name()` lookup.
            if trait_info.is_none() || !t.method_by_name.contains_key(&name) {
                t.method_by_name.insert(name, fid);
            }
        }
    }

    /// Source text of a short, single-line expression (for `@value`).
    fn span_text(&self, file: usize, e: &syn::Expr) -> Option<String> {
        use syn::spanned::Spanned;
        let span = e.span();
        let (s, en) = (span.start(), span.end());
        if s.line != en.line || s.line == 0 {
            return None;
        }
        let line = self.files[file].text.lines().nth(s.line - 1)?;
        let chars: Vec<char> = line.chars().collect();
        if en.column > chars.len() || s.column >= en.column {
            return None;
        }
        let text: String = chars[s.column..en.column].iter().collect();
        if text.len() > 100 {
            return None;
        }
        Some(text)
    }

    /// Mark what will be emitted and assign unique AID entry names.
    pub fn finalize(&mut self, opts: &Options) {
        let inc = opts.include_internal;
        for t in &mut self.types {
            t.emitted = t.public || inc;
        }
        for t in &mut self.traits {
            t.emitted = t.public || inc;
        }
        for c in &mut self.consts {
            c.emitted = c.public || inc;
        }
        for i in 0..self.fns.len() {
            let f = &self.fns[i];
            let e = match f.owner {
                Owner::Free => f.public || inc,
                Owner::Type(t) => self.types[t].emitted && (f.public || inc),
                Owner::Trait(t) => self.traits[t].emitted,
            };
            self.fns[i].emitted = e;
        }

        // Top-level names per AID module; qualify by sub-module only on collision.
        let mut buckets: HashMap<(AidId, String), Vec<(Def, ModId)>> = HashMap::new();
        for (i, t) in self.types.iter().enumerate() {
            buckets.entry((t.aid, t.name.clone())).or_default().push((Def::Type(i), t.module));
        }
        for (i, t) in self.traits.iter().enumerate() {
            buckets.entry((t.aid, t.name.clone())).or_default().push((Def::Trait(i), t.module));
        }
        for (i, f) in self.fns.iter().enumerate() {
            if f.owner == Owner::Free {
                buckets.entry((f.aid, f.name.clone())).or_default().push((Def::Fn(i), f.module));
            }
        }
        for (i, c) in self.consts.iter().enumerate() {
            buckets.entry((c.aid, c.name.clone())).or_default().push((Def::Const(i), c.module));
        }
        for ((aid, name), defs) in buckets {
            let distinct: HashSet<ModId> = defs.iter().map(|(_, m)| *m).collect();
            for (d, m) in defs {
                let aid_name = if distinct.len() > 1 {
                    let dir = &self.aids[aid].dir_path;
                    let rel = &self.modules[m].path[dir.len().min(self.modules[m].path.len())..];
                    if rel.is_empty() {
                        name.clone()
                    } else {
                        format!("{}::{}", rel.join("::"), name)
                    }
                } else {
                    name.clone()
                };
                match d {
                    Def::Type(i) => self.types[i].aid_name = aid_name,
                    Def::Trait(i) => self.traits[i].aid_name = aid_name,
                    Def::Fn(i) => self.fns[i].aid_name = aid_name,
                    Def::Const(i) => self.consts[i].aid_name = aid_name,
                    Def::Mod(_) => {}
                }
            }
        }
        for i in 0..self.fns.len() {
            let owner_name = match self.fns[i].owner {
                Owner::Free => continue,
                Owner::Type(t) => self.types[t].aid_name.clone(),
                Owner::Trait(t) => self.traits[t].aid_name.clone(),
            };
            self.fns[i].aid_name = format!("{owner_name}.{}", self.fns[i].name);
        }
    }
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.filter_map(|e| e.ok()) {
        let p = e.path();
        if p.is_dir() {
            if !skip_dir(&p) {
                collect_rs(&p, out);
            }
        } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// Rust module path and directory module path for a file relative to `src/`.
/// `lib.rs`/`main.rs` → crate root; `a/mod.rs` → `a`; `a/b.rs` → `a::b`.
/// The directory path is the module the file's directory represents.
pub fn module_path_for(rel: &Path) -> (Vec<String>, Vec<String>) {
    let comps: Vec<String> = rel.iter().map(|c| c.to_string_lossy().to_string()).collect();
    let dir: Vec<String> = comps[..comps.len() - 1].to_vec();
    let file = comps.last().unwrap().trim_end_matches(".rs").to_string();
    let mut path = dir.clone();
    let at_root = dir.is_empty();
    if !(file == "mod" || (at_root && (file == "lib" || file == "main"))) {
        path.push(file);
    }
    (path, dir)
}

pub fn rel_to(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

fn fields_of(f: &syn::Fields) -> (Vec<FieldInfo>, bool) {
    match f {
        syn::Fields::Named(n) => (
            n.named
                .iter()
                .map(|f| FieldInfo {
                    name: f.ident.as_ref().unwrap().to_string(),
                    ty: f.ty.clone(),
                    purpose: doc_purpose(&f.attrs),
                    public: is_pub(&f.vis),
                })
                .collect(),
            false,
        ),
        syn::Fields::Unnamed(u) => (
            u.unnamed
                .iter()
                .enumerate()
                .map(|(i, f)| FieldInfo { name: i.to_string(), ty: f.ty.clone(), purpose: doc_purpose(&f.attrs), public: is_pub(&f.vis) })
                .collect(),
            true,
        ),
        syn::Fields::Unit => (vec![], false),
    }
}

/// `pub` only — `pub(crate)`/`pub(super)` count as internal.
pub fn is_pub(v: &Visibility) -> bool {
    matches!(v, Visibility::Public(_))
}

pub fn is_test_attrs(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        let p = a.path();
        if p.is_ident("test") || p.segments.last().is_some_and(|s| s.ident == "test" && p.segments.len() > 1) {
            return true;
        }
        if p.is_ident("cfg") {
            if let syn::Meta::List(l) = &a.meta {
                let s = l.tokens.to_string();
                return s == "test" || (s.contains("test") && !s.contains("not") && s.starts_with("all"));
            }
        }
        false
    })
}

fn doc_lines(attrs: &[Attribute]) -> Vec<String> {
    let mut out = Vec::new();
    for a in attrs {
        if !a.path().is_ident("doc") {
            continue;
        }
        if let syn::Meta::NameValue(nv) = &a.meta {
            if let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &nv.value {
                for l in s.value().lines() {
                    out.push(l.trim().to_string());
                }
            }
        }
    }
    out
}

/// First sentence of the doc comment, at most 120 chars.
pub fn doc_purpose(attrs: &[Attribute]) -> Option<String> {
    let lines = doc_lines(attrs);
    let mut para = Vec::new();
    for l in lines {
        if l.is_empty() {
            if para.is_empty() {
                continue;
            }
            break;
        }
        if l.starts_with('#') || l.starts_with("```") {
            if para.is_empty() {
                continue;
            }
            break;
        }
        para.push(l);
    }
    if para.is_empty() {
        return None;
    }
    let text = para.join(" ");
    first_sentence(&text)
}

fn first_sentence(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut end = chars.len();
    let mut depth = 0i32;
    for i in 0..chars.len() {
        match chars[i] {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth <= 0 && chars[i] == '.' && (i + 1 == chars.len() || chars[i + 1] == ' ') {
            // Skip "e.g." / "i.e." / "etc." style abbreviations.
            let mut word: Vec<char> = chars[..i].iter().rev().take_while(|c| !c.is_whitespace()).copied().collect();
            word.reverse();
            let word: String = word.into_iter().collect();
            if word.contains('.') || matches!(word.as_str(), "etc" | "vs" | "al" | "cf") {
                continue;
            }
            end = i;
            break;
        }
    }
    let mut s: String = chars[..end].iter().collect::<String>().trim().to_string();
    if s.chars().count() > 120 {
        let cut: String = s.chars().take(117).collect();
        let cut = match cut.rfind(' ') {
            Some(i) if i > 60 => cut[..i].to_string(),
            _ => cut,
        };
        s = format!("{cut}...");
    }
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn deprecated(attrs: &[Attribute]) -> Option<String> {
    for a in attrs {
        if !a.path().is_ident("deprecated") {
            continue;
        }
        let mut note = String::from("Deprecated.");
        match &a.meta {
            syn::Meta::NameValue(nv) => {
                if let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &nv.value {
                    note = s.value();
                }
            }
            syn::Meta::List(_) => {
                let _ = a.parse_nested_meta(|meta| {
                    if meta.path.is_ident("note") {
                        let s: syn::LitStr = meta.value()?.parse()?;
                        note = s.value();
                    } else if meta.path.is_ident("since") {
                        let _: syn::LitStr = meta.value()?.parse()?;
                    }
                    Ok(())
                });
            }
            syn::Meta::Path(_) => {}
        }
        return Some(note);
    }
    None
}

fn derives(attrs: &[Attribute]) -> Vec<String> {
    let mut out = Vec::new();
    for a in attrs {
        if !a.path().is_ident("derive") {
            continue;
        }
        let _ = a.parse_nested_meta(|meta| {
            if let Some(last) = meta.path.segments.last() {
                out.push(last.ident.to_string());
            }
            Ok(())
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_paths() {
        let p = |s: &str| module_path_for(Path::new(s));
        assert_eq!(p("lib.rs"), (vec![], vec![]));
        assert_eq!(p("foo.rs").0, vec!["foo"]);
        assert_eq!(p("foo/mod.rs"), (vec!["foo".to_string()], vec!["foo".to_string()]));
        assert_eq!(p("foo/bar.rs").0, vec!["foo", "bar"]);
        assert_eq!(p("bin/tool.rs").0, vec!["bin", "tool"]);
    }

    #[test]
    fn sentences() {
        assert_eq!(first_sentence("Builds a BVH. Then more.").unwrap(), "Builds a BVH");
        assert_eq!(first_sentence("Uses e.g. SAH splits. More.").unwrap(), "Uses e.g. SAH splits");
        assert_eq!(first_sentence("Version 1.2 of it").unwrap(), "Version 1.2 of it");
        assert_eq!(first_sentence("Probe GI (DDGI: Majercik et al. 2019). More.").unwrap(), "Probe GI (DDGI: Majercik et al. 2019)");
    }
}
