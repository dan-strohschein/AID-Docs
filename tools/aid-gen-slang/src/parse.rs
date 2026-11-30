//! Declaration-level parser for Slang (and HLSL, which is mostly a subset).
//!
//! It reads the structure L1 needs (modules and imports, types, interfaces,
//! extensions, functions with their signatures, globals, constants) and
//! records each function body as a token range; `calls.rs` scans bodies for
//! call sites. Expressions are never parsed in full, and anything it doesn't
//! recognise is skipped up to the next `;` or balanced `{ }` block, so newer
//! Slang syntax degrades to a missing entry rather than a failed file.

use crate::lex::{Kind, Token};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ty {
    /// `float4`, `RWStructuredBuffer`, `Foo.Bar`, or an expression for
    /// value-generic arguments (`3`, `RAY_FLAG_NONE`).
    pub name: String,
    pub args: Vec<Ty>,
    pub ptr: u8,
    /// Array dimensions, outermost first; `""` for unsized.
    pub arrays: Vec<String>,
}

impl Ty {
    pub fn named(n: &str) -> Ty {
        Ty { name: n.to_string(), ..Default::default() }
    }
    pub fn is_void(&self) -> bool {
        self.name == "void" && self.ptr == 0 && self.arrays.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Attr {
    pub name: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Generic {
    pub name: String,
    pub bounds: Vec<String>,
    /// `let N : int` value parameter: its type.
    pub value_ty: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
    pub mods: Vec<String>,
    pub semantic: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Func {
    pub name: String,
    /// Struct, interface or extended type the function belongs to.
    pub owner: Option<String>,
    pub params: Vec<Param>,
    pub ret: Ty,
    pub ret_semantic: Option<String>,
    pub generics: Vec<Generic>,
    pub attrs: Vec<Attr>,
    pub mods: Vec<String>,
    /// Token range of the body, exclusive of the braces.
    pub body: Option<(usize, usize)>,
    pub line: usize,
    pub doc: Option<Vec<String>>,
    pub is_ctor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TypeKind {
    Struct,
    Enum,
    Alias,
    CBuffer,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
    pub doc: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    pub value: Option<String>,
    pub doc: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct TypeDef {
    pub name: String,
    pub kind: TypeKind,
    pub generics: Vec<Generic>,
    pub bases: Vec<Ty>,
    pub fields: Vec<Field>,
    pub variants: Vec<Variant>,
    pub alias: Option<Ty>,
    pub line: usize,
    pub doc: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct Iface {
    pub name: String,
    pub generics: Vec<Generic>,
    pub bases: Vec<Ty>,
    pub line: usize,
    pub doc: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct Global {
    pub name: String,
    pub ty: Ty,
    pub mods: Vec<String>,
    pub attrs: Vec<Attr>,
    /// `: register(t0, space1)`, `: packoffset(...)` or a semantic.
    pub register: Option<String>,
    pub value: Option<String>,
    pub owner: Option<String>,
    pub line: usize,
    pub doc: Option<Vec<String>>,
}

impl Global {
    pub fn is_const(&self) -> bool {
        self.mods.iter().any(|m| m == "const") && (self.mods.iter().any(|m| m == "static") || self.value.is_some())
    }
}

#[derive(Clone, Debug)]
pub struct Import {
    pub name: String,
    pub exported: bool,
}

#[derive(Clone, Debug)]
pub struct Define {
    pub name: String,
    pub value: String,
    pub line: usize,
    pub doc: Option<Vec<String>>,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub tokens: Vec<Token>,
    pub module: Option<String>,
    pub implementing: Option<String>,
    /// `__include x;` / `include x;` (files of the same Slang module).
    pub mod_includes: Vec<String>,
    pub imports: Vec<Import>,
    /// `#include "x"`.
    pub pp_includes: Vec<String>,
    pub funcs: Vec<Func>,
    pub types: Vec<TypeDef>,
    pub ifaces: Vec<Iface>,
    /// `extension T : I` → (T, [I]).
    pub extensions: Vec<(String, Vec<Ty>)>,
    pub globals: Vec<Global>,
    pub defines: Vec<Define>,
}

const DECL_MODS: &[&str] = &[
    "public", "private", "internal", "protected", "static", "const", "uniform", "groupshared", "export", "extern", "inline", "precise",
    "nointerpolation", "noperspective", "linear", "centroid", "sample", "row_major", "column_major", "volatile", "shared", "__exported",
    "override", "virtual", "mutating", "globallycoherent", "coherent", "snorm", "unorm", "no_diff", "__global", "nonuniform", "dyn",
];
const PARAM_MODS: &[&str] = &[
    "in", "out", "inout", "ref", "constref", "uniform", "const", "indices", "vertices", "primitives", "payload", "point", "line", "triangle",
    "lineadj", "triangleadj", "nointerpolation", "noperspective", "linear", "centroid", "sample", "precise", "no_diff", "borrow",
];
/// Words that can't start a type.
const NOT_TYPES: &[&str] = &["return", "if", "else", "for", "while", "do", "switch", "case", "break", "continue", "discard", "default", "goto", "operator", "sizeof", "throw", "try", "catch"];

/// Parses a type starting at `t[i]`; returns it and the index after it.
pub fn type_at(t: &[Token], i: usize) -> Option<(Ty, usize)> {
    if i >= t.len() {
        return None;
    }
    let end = (i + 48).min(t.len());
    let mut p = P { t: t[i..end].to_vec(), i: 0, out: Parsed::default() };
    let ty = p.ty()?;
    Some((ty, i + p.i))
}

pub fn parse(tokens: Vec<Token>) -> Parsed {
    let mut p = P { t: tokens, i: 0, out: Parsed::default() };
    p.decls(None, Owner::None);
    let P { t, mut out, .. } = p;
    out.tokens = t;
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Owner {
    None,
    Struct,
    Interface,
    Extension,
}

struct P {
    t: Vec<Token>,
    i: usize,
    out: Parsed,
}

impl P {
    fn peek(&self, k: usize) -> Option<&Token> {
        self.t.get(self.i + k)
    }
    fn at(&self, s: &str) -> bool {
        self.peek(0).is_some_and(|t| t.is(s))
    }
    fn at_off(&self, k: usize, s: &str) -> bool {
        self.peek(k).is_some_and(|t| t.is(s))
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.at(s) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn ident(&mut self) -> Option<String> {
        let t = self.peek(0)?;
        if t.kind == Kind::Ident {
            let s = t.text.clone();
            self.i += 1;
            Some(s)
        } else {
            None
        }
    }
    fn line(&self) -> usize {
        self.peek(0).map(|t| t.line).unwrap_or(0)
    }

    /// Index just past the bracket that closes the one at `i`.
    fn matching(&self, i: usize) -> usize {
        let (open, close) = match self.t[i].text.as_str() {
            "(" => ("(", ")"),
            "[" => ("[", "]"),
            "{" => ("{", "}"),
            "<" => ("<", ">"),
            _ => return i + 1,
        };
        let mut d = 0;
        let mut j = i;
        while j < self.t.len() {
            let tk = &self.t[j];
            if tk.kind == Kind::Punct {
                if tk.text == open {
                    d += 1;
                } else if tk.text == close {
                    d -= 1;
                    if d == 0 {
                        return j + 1;
                    }
                } else if open == "<" && (tk.text == ";" || tk.text == "{" || tk.text == "}") {
                    return j; // not a generic list after all
                }
            }
            j += 1;
        }
        self.t.len()
    }

    fn text(&self, a: usize, b: usize) -> String {
        join_tokens(&self.t[a..b.min(self.t.len())])
    }

    /// Skips the rest of a declaration: through the next `;` at depth 0, or a
    /// balanced `{ }` block (and a `;` after it). Stops before a `}` that
    /// closes the enclosing body.
    fn recover(&mut self) {
        while let Some(t) = self.peek(0) {
            match t.text.as_str() {
                ";" if t.kind == Kind::Punct => {
                    self.i += 1;
                    return;
                }
                "{" if t.kind == Kind::Punct => {
                    self.i = self.matching(self.i);
                    self.eat(";");
                    return;
                }
                "(" | "[" if t.kind == Kind::Punct => self.i = self.matching(self.i),
                "}" if t.kind == Kind::Punct => return,
                _ => self.i += 1,
            }
        }
    }

    fn decls(&mut self, owner: Option<&str>, kind: Owner) {
        let mut pending_generics: Vec<Generic> = Vec::new();
        while let Some(t) = self.peek(0) {
            if t.is("}") {
                if owner.is_some() || kind != Owner::None {
                    return;
                }
                self.i += 1;
                continue;
            }
            if t.is(";") {
                self.i += 1;
                continue;
            }
            match &t.kind {
                Kind::Define { name, value } => {
                    let d = Define { name: name.clone(), value: value.clone(), line: t.line, doc: t.doc.clone() };
                    self.out.defines.push(d);
                    self.i += 1;
                    continue;
                }
                Kind::Include(p) => {
                    let p = p.clone();
                    self.out.pp_includes.push(p);
                    self.i += 1;
                    continue;
                }
                _ => {}
            }
            let start = self.i;
            let doc = t.doc.clone();
            let line = t.line;
            let attrs = self.attrs();
            let mut mods = Vec::new();
            while let Some(w) = self.peek(0).and_then(|t| t.ident()) {
                if DECL_MODS.contains(&w) && !self.at_off(1, "(") && !self.at_off(1, ";") {
                    mods.push(w.to_string());
                    self.i += 1;
                } else {
                    break;
                }
            }
            let line = if self.at("__generic") { line } else { self.line().max(line) };
            let Some(kw) = self.peek(0).and_then(|t| t.ident()).map(str::to_string) else {
                self.recover();
                continue;
            };
            let doc = doc.or_else(|| self.t.get(start).and_then(|t| t.doc.clone()));
            match kw.as_str() {
                "module" | "implementing" if owner.is_none() => {
                    self.i += 1;
                    let n = self.dotted();
                    if kw == "module" {
                        self.out.module = Some(n);
                    } else {
                        self.out.implementing = Some(n);
                    }
                    self.recover();
                }
                "__include" | "include" if owner.is_none() && !self.at_off(1, "(") => {
                    self.i += 1;
                    let n = self.dotted();
                    self.out.mod_includes.push(n);
                    self.recover();
                }
                "import" => {
                    self.i += 1;
                    let n = self.dotted();
                    let exported = mods.iter().any(|m| m == "__exported");
                    self.out.imports.push(Import { name: n, exported });
                    self.recover();
                }
                "namespace" => {
                    self.i += 1;
                    self.dotted();
                    if self.at("{") {
                        self.i += 1;
                        self.decls(None, Owner::Extension);
                        self.eat("}");
                    } else {
                        self.recover();
                    }
                }
                "struct" | "class" | "cbuffer" | "tbuffer" => self.struct_decl(&kw, line, doc, owner),
                "interface" => self.iface_decl(line, doc),
                "extension" => self.extension_decl(),
                "enum" => self.enum_decl(line, doc),
                "typealias" => {
                    self.i += 1;
                    let name = self.ident().unwrap_or_default();
                    let generics = if self.at("<") { self.generic_params() } else { vec![] };
                    if self.eat("=") {
                        if let Some(ty) = self.ty() {
                            self.out.types.push(TypeDef { name, kind: TypeKind::Alias, generics, bases: vec![], fields: vec![], variants: vec![], alias: Some(ty), line, doc });
                        }
                    }
                    self.recover();
                }
                "typedef" => {
                    self.i += 1;
                    if let Some(ty) = self.ty() {
                        if let Some(name) = self.ident() {
                            self.out.types.push(TypeDef { name, kind: TypeKind::Alias, generics: vec![], bases: vec![], fields: vec![], variants: vec![], alias: Some(ty), line, doc });
                        }
                    }
                    self.recover();
                }
                "__generic" => {
                    self.i += 1;
                    if self.at("<") {
                        pending_generics = self.generic_params();
                    }
                    continue;
                }
                "__init" => {
                    self.i += 1;
                    let mut f = Func { name: "__init".into(), owner: owner.map(str::to_string), ret: Ty::named(owner.unwrap_or("void")), line, doc, attrs, mods, is_ctor: true, ..Default::default() };
                    f.generics = std::mem::take(&mut pending_generics);
                    if self.at("<") {
                        f.generics.extend(self.generic_params());
                    }
                    self.func_rest(&mut f);
                    self.out.funcs.push(f);
                }
                "func" => {
                    self.i += 1;
                    let Some(name) = self.ident() else {
                        self.recover();
                        continue;
                    };
                    let mut f = Func { name, owner: owner.map(str::to_string), ret: Ty::named("void"), line, doc, attrs, mods, ..Default::default() };
                    f.generics = std::mem::take(&mut pending_generics);
                    if self.at("<") {
                        f.generics.extend(self.generic_params());
                    }
                    if !self.at("(") {
                        self.recover();
                        continue;
                    }
                    self.func_rest(&mut f);
                    self.out.funcs.push(f);
                }
                "let" | "var" => {
                    self.i += 1;
                    let Some(name) = self.ident() else {
                        self.recover();
                        continue;
                    };
                    let ty = if self.eat(":") { self.ty().unwrap_or_default() } else { Ty::default() };
                    let value = if self.eat("=") { Some(self.until_end_of_init()) } else { None };
                    let mut m = mods.clone();
                    if kw == "let" {
                        m.push("const".into());
                        m.push("static".into());
                    }
                    self.push_var(owner, kind, Global { name, ty, mods: m, attrs, register: None, value, owner: owner.map(str::to_string), line, doc });
                    self.recover();
                }
                "associatedtype" | "property" | "__subscript" | "static_assert" | "using" | "__intrinsic_type" | "__magic_type" | "syntax" | "attribute_syntax" => {
                    self.recover();
                }
                _ if NOT_TYPES.contains(&kw.as_str()) => self.recover(),
                _ => {
                    // C++-style constructor `Name(...)` inside its struct.
                    if owner == Some(kw.as_str()) && self.at_off(1, "(") {
                        self.i += 1;
                        let mut f = Func { name: "__init".into(), owner: owner.map(str::to_string), ret: Ty::named(&kw), line, doc, attrs, mods, is_ctor: true, ..Default::default() };
                        self.func_rest(&mut f);
                        self.out.funcs.push(f);
                        continue;
                    }
                    let save = self.i;
                    let Some(ty) = self.ty() else {
                        self.i = save;
                        self.recover();
                        continue;
                    };
                    if self.peek(0).is_some_and(|t| t.is("operator")) {
                        self.recover();
                        continue;
                    }
                    let Some(name) = self.ident() else {
                        self.recover();
                        continue;
                    };
                    let mut generics = std::mem::take(&mut pending_generics);
                    if self.at("<") {
                        generics.extend(self.generic_params());
                    }
                    if self.at("(") {
                        let mut f = Func { name, owner: owner.map(str::to_string), ret: ty, line, doc, attrs, mods, generics, ..Default::default() };
                        self.func_rest(&mut f);
                        self.out.funcs.push(f);
                        continue;
                    }
                    // Variables: `T a[4] : register(t0) = x, b;`
                    let mut name = name;
                    loop {
                        let mut vty = ty.clone();
                        vty.arrays.extend(self.array_suffix());
                        let mut register = None;
                        if self.eat(":") {
                            let s = self.i;
                            while self.peek(0).is_some_and(|t| !(t.is("=") || t.is(";") || t.is(",") || t.is("{"))) {
                                if self.at("(") {
                                    self.i = self.matching(self.i);
                                } else {
                                    self.i += 1;
                                }
                            }
                            register = Some(self.text(s, self.i));
                        }
                        let value = if self.eat("=") { Some(self.until_end_of_init()) } else { None };
                        self.push_var(owner, kind, Global { name: name.clone(), ty: vty, mods: mods.clone(), attrs: attrs.clone(), register, value, owner: owner.map(str::to_string), line, doc: doc.clone() });
                        if self.eat(",") {
                            while self.eat("*") {}
                            match self.ident() {
                                Some(n) => name = n,
                                None => break,
                            }
                        } else {
                            break;
                        }
                    }
                    self.recover();
                }
            }
        }
    }

    fn push_var(&mut self, owner: Option<&str>, kind: Owner, g: Global) {
        match kind {
            Owner::Struct if !(g.mods.iter().any(|m| m == "static")) => {
                if let Some(o) = owner {
                    if let Some(t) = self.out.types.iter_mut().rev().find(|t| t.name == o) {
                        t.fields.push(Field { name: g.name, ty: g.ty, doc: g.doc });
                    }
                }
            }
            Owner::Interface => {}
            _ => self.out.globals.push(g),
        }
    }

    /// Initializer text up to the `,` or `;` that ends it.
    fn until_end_of_init(&mut self) -> String {
        let s = self.i;
        while let Some(t) = self.peek(0) {
            if t.kind == Kind::Punct {
                match t.text.as_str() {
                    "," | ";" | "}" => break,
                    "(" | "[" | "{" => {
                        self.i = self.matching(self.i);
                        continue;
                    }
                    _ => {}
                }
            }
            self.i += 1;
        }
        self.text(s, self.i)
    }

    fn dotted(&mut self) -> String {
        if let Some(t) = self.peek(0) {
            if t.kind == Kind::Str {
                let s = t.text.clone();
                self.i += 1;
                return s;
            }
        }
        let mut s = String::new();
        while let Some(t) = self.peek(0) {
            match t.kind {
                Kind::Ident => s.push_str(&t.text),
                Kind::Punct if t.text == "." || t.text == "-" => s.push_str(&t.text),
                _ => break,
            }
            self.i += 1;
        }
        s
    }

    fn attrs(&mut self) -> Vec<Attr> {
        let mut out = Vec::new();
        while self.at("[") {
            let end = self.matching(self.i);
            let mut a = self.i + 1;
            let mut b = end - 1;
            if self.t.get(a).is_some_and(|t| t.is("[")) {
                a += 1;
                b = b.saturating_sub(1);
            }
            // `[A(x), B]`
            let mut s = a;
            let mut d = 0;
            for j in a..=b.min(self.t.len()) {
                let tk = self.t.get(j);
                let split = j == b || tk.is_some_and(|t| t.is(",") && d == 0);
                if let Some(tk) = tk {
                    if tk.is("(") {
                        d += 1;
                    } else if tk.is(")") {
                        d -= 1;
                    }
                }
                if split {
                    if s < j {
                        out.push(self.attr(s, j));
                    }
                    s = j + 1;
                }
            }
            self.i = end;
        }
        out
    }

    fn attr(&self, a: usize, b: usize) -> Attr {
        let mut name = String::new();
        let mut j = a;
        while j < b && !self.t[j].is("(") {
            name.push_str(&self.t[j].text);
            j += 1;
        }
        let mut args = Vec::new();
        if j < b {
            let close = self.matching(j).min(b + 1);
            let mut s = j + 1;
            let mut d = 0;
            for k in j + 1..close {
                let tk = &self.t[k];
                if tk.is("(") {
                    d += 1;
                } else if tk.is(")") {
                    if d == 0 {
                        if s < k {
                            args.push(self.arg_text(s, k));
                        }
                        break;
                    }
                    d -= 1;
                } else if tk.is(",") && d == 0 {
                    args.push(self.arg_text(s, k));
                    s = k + 1;
                }
            }
        }
        Attr { name, args }
    }

    fn arg_text(&self, a: usize, b: usize) -> String {
        if b == a + 1 && self.t[a].kind == Kind::Str {
            return self.t[a].text.clone();
        }
        self.text(a, b)
    }

    /// `[N][M]` after a declarator.
    fn array_suffix(&mut self) -> Vec<String> {
        let mut dims = Vec::new();
        while self.at("[") {
            let end = self.matching(self.i);
            dims.push(self.text(self.i + 1, end - 1));
            self.i = end;
        }
        dims
    }

    pub fn ty(&mut self) -> Option<Ty> {
        while let Some(w) = self.peek(0).and_then(|t| t.ident()) {
            if matches!(w, "const" | "volatile" | "struct" | "class" | "typename" | "row_major" | "column_major" | "inline" | "precise" | "globallycoherent" | "coherent") {
                self.i += 1;
            } else {
                break;
            }
        }
        let first = self.peek(0)?;
        let first = first.ident()?;
        if NOT_TYPES.contains(&first) {
            return None;
        }
        let mut name = first.to_string();
        self.i += 1;
        if matches!(name.as_str(), "unsigned" | "signed") {
            if let Some(n) = self.peek(0).and_then(|t| t.ident()) {
                if matches!(n, "int" | "short" | "char" | "long") {
                    name = format!("{name} {n}");
                    self.i += 1;
                }
            }
        }
        while (self.at("::") || self.at(".")) && self.peek(1).is_some_and(|t| t.kind == Kind::Ident) {
            self.i += 1;
            name.push('.');
            name.push_str(&self.ident().unwrap());
        }
        let mut ty = Ty::named(&name);
        if self.at("<") {
            let end = self.matching(self.i);
            if end <= self.t.len() && self.t.get(end - 1).is_some_and(|t| t.is(">")) {
                ty.args = self.generic_args(self.i + 1, end - 1);
                self.i = end;
            }
        }
        loop {
            if self.eat("*") {
                ty.ptr += 1;
            } else if self.eat("&") {
            } else {
                break;
            }
        }
        // `int[4] x`
        ty.arrays.extend(self.array_suffix());
        Some(ty)
    }

    fn generic_args(&self, a: usize, b: usize) -> Vec<Ty> {
        let mut out = Vec::new();
        for (s, e) in split_commas(&self.t, a, b) {
            let mut sub = P { t: self.t[s..e].to_vec(), i: 0, out: Parsed::default() };
            match sub.ty() {
                Some(t) if sub.i == sub.t.len() => out.push(t),
                _ => out.push(Ty::named(&self.text(s, e))),
            }
        }
        out
    }

    /// `<T : IFoo, let N : int, U = float>`
    fn generic_params(&mut self) -> Vec<Generic> {
        let end = self.matching(self.i);
        let mut out = Vec::new();
        for (s, e) in split_commas(&self.t, self.i + 1, end.saturating_sub(1)) {
            let toks = &self.t[s..e];
            let mut k = 0;
            let mut value = false;
            while k < toks.len() && matches!(toks[k].text.as_str(), "let" | "typename" | "class" | "each") {
                value |= toks[k].text == "let";
                k += 1;
            }
            let Some(name) = toks.get(k).and_then(|t| t.ident()) else { continue };
            let mut g = Generic { name: name.to_string(), ..Default::default() };
            if toks.get(k + 1).is_some_and(|t| t.is(":")) {
                let mut j = k + 2;
                let bs = j;
                while j < toks.len() && !toks[j].is("=") {
                    j += 1;
                }
                let b = join_tokens(&toks[bs..j]);
                if value {
                    g.value_ty = Some(b);
                } else {
                    g.bounds = b.split('&').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                }
            } else if value {
                g.value_ty = Some("int".into());
            }
            out.push(g);
        }
        self.i = end;
        out
    }

    /// Parameters, return semantic, `-> T`, `where` clause and body.
    fn func_rest(&mut self, f: &mut Func) {
        let close = self.matching(self.i);
        f.params = split_commas(&self.t, self.i + 1, close - 1).into_iter().filter_map(|(s, e)| self.param(s, e)).collect();
        self.i = close;
        loop {
            if self.eat("->") {
                if let Some(t) = self.ty() {
                    f.ret = t;
                }
            } else if self.at(":") && self.peek(1).is_some_and(|t| t.kind == Kind::Ident) {
                self.i += 1;
                f.ret_semantic = self.ident();
            } else if self.at("throws") {
                self.i += 1;
                self.ty();
            } else if self.at("where") {
                self.i += 1;
                while let Some(n) = self.ident() {
                    let optional = n == "optional";
                    let n = if optional { self.ident().unwrap_or_default() } else { n };
                    if !self.eat(":") {
                        break;
                    }
                    let b = self.ty().map(|t| t.name).unwrap_or_default();
                    match f.generics.iter_mut().find(|g| g.name == n) {
                        Some(g) => g.bounds.push(b),
                        None => f.generics.push(Generic { name: n, bounds: vec![b], value_ty: None }),
                    }
                    if !self.eat(",") {
                        if !self.eat("where") {
                            break;
                        }
                    }
                }
            } else if self.at("const") || self.at("override") || self.at("noexcept") {
                self.i += 1;
            } else {
                break;
            }
        }
        if self.at("{") {
            let end = self.matching(self.i);
            f.body = Some((self.i + 1, end.saturating_sub(1)));
            self.i = end;
        } else {
            self.recover();
        }
    }

    fn param(&self, s: usize, e: usize) -> Option<Param> {
        let toks = &self.t[s..e];
        let mut sub = P { t: toks.to_vec(), i: 0, out: Parsed::default() };
        sub.attrs();
        // The name is the last identifier before `:`, `=` or `[` at depth 0.
        let mut end = sub.t.len();
        let mut d = 0;
        for (k, t) in sub.t.iter().enumerate().skip(sub.i) {
            if t.is("<") {
                d += 1;
            } else if t.is(">") {
                d -= 1;
            } else if d == 0 && (t.is(":") || t.is("=") || (t.is("[") && k > sub.i && sub.t[k - 1].kind == Kind::Ident && k >= 2)) {
                end = k;
                break;
            }
        }
        let name_idx = (sub.i..end).rev().find(|&k| sub.t[k].kind == Kind::Ident)?;
        let mut mods = Vec::new();
        while sub.i + 1 < name_idx {
            let w = sub.t[sub.i].text.as_str();
            if sub.t[sub.i].kind == Kind::Ident && PARAM_MODS.contains(&w) {
                mods.push(w.to_string());
                sub.i += 1;
            } else {
                break;
            }
        }
        let name = sub.t[name_idx].text.clone();
        let mut ty = if sub.i < name_idx {
            let mut tsub = P { t: sub.t[sub.i..name_idx].to_vec(), i: 0, out: Parsed::default() };
            tsub.ty().unwrap_or_else(|| Ty::named(&join_tokens(&sub.t[sub.i..name_idx])))
        } else {
            // Unnamed parameter: `float4`.
            return Some(Param { name: "_".into(), ty: Ty::named(&name), mods, semantic: None });
        };
        sub.i = name_idx + 1;
        ty.arrays.extend(sub.array_suffix());
        let mut semantic = None;
        if sub.eat(":") {
            let a = sub.i;
            while sub.i < sub.t.len() && !sub.at("=") {
                sub.i += 1;
            }
            semantic = Some(join_tokens(&sub.t[a..sub.i]));
        }
        Some(Param { name, ty, mods, semantic })
    }

    fn bases(&mut self) -> Vec<Ty> {
        let mut out = Vec::new();
        if self.eat(":") {
            loop {
                while self.at("public") || self.at("private") || self.at("virtual") {
                    self.i += 1;
                }
                match self.ty() {
                    Some(t) => out.push(t),
                    None => break,
                }
                if !self.eat(",") {
                    break;
                }
            }
        }
        // `where` clauses on types: skip to the body.
        if self.at("where") {
            while self.peek(0).is_some_and(|t| !t.is("{") && !t.is(";")) {
                self.i += 1;
            }
        }
        out
    }

    fn struct_decl(&mut self, kw: &str, line: usize, doc: Option<Vec<String>>, owner: Option<&str>) {
        self.i += 1;
        // `struct` used as a type keyword: `struct Foo x;`
        let Some(name) = self.ident() else {
            self.recover();
            return;
        };
        let generics = if self.at("<") { self.generic_params() } else { vec![] };
        let mut bases = self.bases();
        if (kw == "cbuffer" || kw == "tbuffer") && bases.len() == 1 && bases[0].name.starts_with("register") {
            bases.clear();
        }
        if !self.at("{") {
            // forward declaration or variable
            self.recover();
            return;
        }
        let kind = if kw == "cbuffer" || kw == "tbuffer" { TypeKind::CBuffer } else { TypeKind::Struct };
        // Re-declarations (two `#ifdef` variants) merge into the first.
        let dup = self.out.types.iter().any(|t| t.name == name && t.kind == kind);
        if !dup {
            self.out.types.push(TypeDef { name: name.clone(), kind, generics, bases, fields: vec![], variants: vec![], alias: None, line, doc });
        }
        let _ = owner;
        self.i += 1;
        self.decls(Some(&name), Owner::Struct);
        if dup {
            // Both variants' fields landed on the first; keep each name once.
            if let Some(t) = self.out.types.iter_mut().find(|t| t.name == name && t.kind == kind) {
                t.fields = dedup_fields(std::mem::take(&mut t.fields));
            }
        }
        self.eat("}");
        // `struct A {...} a;`
        if let Some(n) = self.peek(0).and_then(|t| t.ident()).map(str::to_string) {
            if self.at_off(1, ";") {
                self.i += 1;
                let line = self.line();
                self.out.globals.push(Global { name: n, ty: Ty::named(&name), mods: vec![], attrs: vec![], register: None, value: None, owner: None, line, doc: None });
            }
        }
        self.eat(";");
    }

    fn iface_decl(&mut self, line: usize, doc: Option<Vec<String>>) {
        self.i += 1;
        let Some(name) = self.ident() else {
            self.recover();
            return;
        };
        let generics = if self.at("<") { self.generic_params() } else { vec![] };
        let bases = self.bases();
        if !self.at("{") {
            self.recover();
            return;
        }
        self.out.ifaces.push(Iface { name: name.clone(), generics, bases, line, doc });
        self.i += 1;
        self.decls(Some(&name), Owner::Interface);
        self.eat("}");
        self.eat(";");
    }

    fn extension_decl(&mut self) {
        self.i += 1;
        let generics = if self.at("<") { self.generic_params() } else { vec![] };
        let Some(target) = self.ty() else {
            self.recover();
            return;
        };
        let bases = self.bases();
        if !self.at("{") {
            self.recover();
            return;
        }
        self.out.extensions.push((target.name.clone(), bases));
        self.i += 1;
        let first = self.out.funcs.len();
        self.decls(Some(&target.name), Owner::Extension);
        for f in &mut self.out.funcs[first..] {
            let mut g = generics.clone();
            g.extend(std::mem::take(&mut f.generics));
            f.generics = g;
        }
        self.eat("}");
        self.eat(";");
    }

    fn enum_decl(&mut self, line: usize, doc: Option<Vec<String>>) {
        self.i += 1;
        self.eat("class");
        self.eat("struct");
        let Some(name) = self.ident() else {
            self.recover();
            return;
        };
        let bases = self.bases();
        if !self.at("{") {
            self.recover();
            return;
        }
        let end = self.matching(self.i);
        let mut variants = Vec::new();
        for (s, e) in split_commas(&self.t, self.i + 1, end - 1) {
            let Some(n) = self.t[s].ident() else { continue };
            let value = (e > s + 2 && self.t[s + 1].is("=")).then(|| self.text(s + 2, e));
            variants.push(Variant { name: n.to_string(), value, doc: self.t[s].doc.clone() });
        }
        self.i = end;
        self.eat(";");
        self.out.types.push(TypeDef { name, kind: TypeKind::Enum, generics: vec![], bases, fields: vec![], variants, alias: None, line, doc });
    }
}

fn dedup_fields(v: Vec<Field>) -> Vec<Field> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|f| seen.insert(f.name.clone())).collect()
}

/// Comma-separated ranges in `t[a..b]`, at bracket depth 0.
pub fn split_commas(t: &[Token], a: usize, b: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut d = 0i32;
    let mut angle = 0i32;
    let mut s = a;
    let b = b.min(t.len());
    for k in a..b {
        let tk = &t[k];
        if tk.kind != Kind::Punct {
            continue;
        }
        match tk.text.as_str() {
            "(" | "[" | "{" => d += 1,
            ")" | "]" | "}" => d -= 1,
            "<" if k > a && t[k - 1].kind == Kind::Ident => angle += 1,
            ">" if angle > 0 => angle -= 1,
            "," if d == 0 && angle == 0 => {
                if s < k {
                    out.push((s, k));
                }
                s = k + 1;
            }
            _ => {}
        }
    }
    if s < b {
        out.push((s, b));
    }
    out
}

/// Source-like text of a token run.
pub fn join_tokens(t: &[Token]) -> String {
    let mut s = String::new();
    for (k, tk) in t.iter().enumerate() {
        let text = if tk.kind == Kind::Str { format!("\"{}\"", tk.text) } else { tk.text.clone() };
        if k > 0 {
            let prev = &t[k - 1];
            let word = |t: &Token| matches!(t.kind, Kind::Ident | Kind::Num | Kind::Str);
            let tight_after = ["(", "[", ".", "::", "->", "!", "~"];
            let tight_before = [")", "]", ",", ".", "::", "->", "(", "[", ";"];
            let space = (word(prev) && word(tk))
                || !(tight_after.contains(&prev.text.as_str()) || tight_before.contains(&tk.text.as_str()) || (prev.text == "<" || tk.text == ">" || tk.text == "<" && word(prev)))
                    && !(prev.kind == Kind::Ident && tk.text == "(")
                    && !(prev.text == "-" && k >= 2 && t[k - 2].kind == Kind::Punct);
            if space || prev.text == "," {
                s.push(' ');
            }
        }
        s.push_str(&text);
    }
    s
}
