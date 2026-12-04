//! Rust type syntax → AID universal type notation.
//!
//! | Rust                                   | AID              |
//! |----------------------------------------|------------------|
//! | `String`, `str`, `&str`, `Cow<str>`    | `str`            |
//! | `Vec<T>`, `&[T]`, `VecDeque<T>`        | `[T]`            |
//! | `Vec<u8>`, `&[u8]`                     | `bytes`          |
//! | `[T; N]`                               | `[T; N]`         |
//! | `Vec<[T; N]>`                          | `[[T; N]]`       |
//! | `SmallVec<[T; N]>`, `ArrayVec<[T; N]>` | `[T]`            |
//! | `HashMap<K, V>`, `BTreeMap<K, V>`      | `dict[K, V]`     |
//! | `HashSet<T>`, `BTreeSet<T>`            | `set[T]`         |
//! | `Option<T>`                            | `T?`             |
//! | `()`                                   | `None`           |
//! | `&T`, `&mut T`, `Box<T>`               | `T`              |
//! | `(A, B)`                               | `(A, B)`         |
//! | `fn(A) -> B`, `impl Fn(A) -> B`        | `fn(A) -> B`     |
//! | `Foo<A, B>`                            | `Foo[A, B]`      |
//! | `dyn Trait` / `impl Trait`             | `dyn Trait` / `impl Trait` |
//!
//! `Result<T, E>` is only special in return position (`-> T ! E`, see
//! `render_return`); elsewhere it renders as `Result[T, E]`.

use quote::ToTokens;
use syn::{GenericArgument, PathArguments, ReturnType, Type, TypeParamBound};

/// Renders types; `self_name` replaces `Self`.
pub struct Render<'a> {
    pub self_name: Option<&'a str>,
}

impl Render<'_> {
    pub fn ty(&self, ty: &Type) -> String {
        match ty {
            Type::Reference(r) => {
                // &[u8] / &str handled by the inner type.
                self.ty(&r.elem)
            }
            Type::Ptr(p) => format!("*{}", self.ty(&p.elem)),
            Type::Paren(p) => self.ty(&p.elem),
            Type::Group(g) => self.ty(&g.elem),
            Type::Slice(s) => self.list(&s.elem),
            Type::Array(a) => {
                let len = a.len.to_token_stream().to_string().replace(' ', "");
                format!("[{}; {}]", self.ty(&a.elem), len)
            }
            Type::Tuple(t) => {
                if t.elems.is_empty() {
                    "None".into()
                } else {
                    let parts: Vec<String> = t.elems.iter().map(|e| self.ty(e)).collect();
                    format!("({})", parts.join(", "))
                }
            }
            Type::Never(_) => "Never".into(),
            Type::Infer(_) => "_".into(),
            Type::BareFn(f) => {
                let ins: Vec<String> = f.inputs.iter().map(|a| self.ty(&a.ty)).collect();
                format!("fn({}) -> {}", ins.join(", "), self.ret_plain(&f.output))
            }
            Type::TraitObject(t) => format!("dyn {}", self.bounds(t.bounds.iter())),
            Type::ImplTrait(t) => {
                // impl Fn(A) -> B reads best as a plain function type.
                let b = self.bounds(t.bounds.iter());
                if b.starts_with("fn(") {
                    b
                } else {
                    format!("impl {b}")
                }
            }
            Type::Path(p) => {
                if let Some(q) = &p.qself {
                    // <T as Trait>::Assoc → T::Assoc
                    let base = self.ty(&q.ty);
                    let rest: Vec<String> = p
                        .path
                        .segments
                        .iter()
                        .skip(q.position)
                        .map(|s| s.ident.to_string())
                        .collect();
                    return format!("{base}::{}", rest.join("::"));
                }
                self.path(&p.path)
            }
            other => other.to_token_stream().to_string(),
        }
    }

    fn list(&self, elem: &Type) -> String {
        let e = self.ty(elem);
        if e == "u8" {
            "bytes".into()
        } else {
            format!("[{e}]")
        }
    }

    fn args(&self, args: &PathArguments) -> Vec<String> {
        match args {
            PathArguments::AngleBracketed(a) => a
                .args
                .iter()
                .filter_map(|g| match g {
                    GenericArgument::Type(t) => Some(self.ty(t)),
                    GenericArgument::AssocType(at) => Some(format!("{}={}", at.ident, self.ty(&at.ty))),
                    GenericArgument::Const(c) => Some(c.to_token_stream().to_string()),
                    _ => None, // lifetimes
                })
                .collect(),
            _ => vec![],
        }
    }

    pub fn path(&self, path: &syn::Path) -> String {
        let Some(last) = path.segments.last() else { return "any".into() };
        let name = last.ident.to_string();
        let args = self.args(&last.arguments);
        let arg = |i: usize| args.get(i).cloned().unwrap_or_else(|| "any".into());
        match name.as_str() {
            "Self" => self.self_name.unwrap_or("Self").to_string(),
            "String" | "str" | "OsString" | "OsStr" | "CString" | "CStr" | "SmolStr" | "CompactString" => "str".into(),
            "Cow" => arg(0),
            "Box" => arg(0),
            "Vec" | "VecDeque" | "LinkedList" | "BinaryHeap" | "ThinVec" => {
                match first_type_arg(&last.arguments) {
                    Some(t) => self.list(t),
                    None => "[any]".into(),
                }
            }
            // Inline-storage vectors name their backing array:
            // SmallVec<[T; N]> → [T]. The const-generic form
            // (ArrayVec<T, N>) has T itself as the argument.
            "SmallVec" | "ArrayVec" | "TinyVec" => match first_type_arg(&last.arguments) {
                Some(Type::Array(a)) => self.list(&a.elem),
                Some(t) => self.list(t),
                None => "[any]".into(),
            },
            "HashMap" | "BTreeMap" | "IndexMap" | "FxHashMap" | "AHashMap" | "DashMap" | "SlotMap" | "SecondaryMap" | "HopSlotMap" | "DenseSlotMap"
                if args.len() >= 2 =>
            {
                format!("dict[{}, {}]", args[0], args[1])
            }
            "HashSet" | "BTreeSet" | "IndexSet" | "FxHashSet" | "AHashSet" => format!("set[{}]", arg(0)),
            "Option" => format!("{}?", arg(0)),
            "PhantomData" => format!("PhantomData[{}]", arg(0)),
            _ => {
                let mut base = name.clone();
                // Keep one qualifier on the generic std names that are
                // otherwise ambiguous: io::Error, fmt::Result, mpsc::Sender.
                if path.segments.len() >= 2 && matches!(name.as_str(), "Error" | "Result") {
                    let q = path.segments[path.segments.len() - 2].ident.to_string();
                    if q != "result" && q != "error" {
                        base = format!("{q}.{name}");
                    }
                }
                if args.is_empty() {
                    base
                } else {
                    format!("{base}[{}]", args.join(", "))
                }
            }
        }
    }

    pub fn bounds<'b>(&self, bounds: impl Iterator<Item = &'b TypeParamBound>) -> String {
        let parts: Vec<String> = bounds.filter_map(|b| self.bound(b)).collect();
        parts.join(" + ")
    }

    pub fn bound(&self, b: &TypeParamBound) -> Option<String> {
        match b {
            TypeParamBound::Trait(t) => {
                let maybe = matches!(t.modifier, syn::TraitBoundModifier::Maybe(_));
                let last = t.path.segments.last()?;
                let s = if let PathArguments::Parenthesized(p) = &last.arguments {
                    // Fn(A, B) -> C
                    let ins: Vec<String> = p.inputs.iter().map(|t| self.ty(t)).collect();
                    format!("fn({}) -> {}", ins.join(", "), self.ret_plain(&p.output))
                } else {
                    self.path(&t.path)
                };
                Some(if maybe { format!("?{s}") } else { s })
            }
            _ => None, // lifetimes, precise captures
        }
    }

    /// Return type without Result/Option special-casing.
    pub fn ret_plain(&self, r: &ReturnType) -> String {
        match r {
            ReturnType::Default => "None".into(),
            ReturnType::Type(_, t) => self.ty(t),
        }
    }
}

/// The first type argument of `Foo<T, ..>`, skipping lifetimes.
fn first_type_arg(args: &PathArguments) -> Option<&Type> {
    let PathArguments::AngleBracketed(a) = args else {
        return None;
    };
    a.args.iter().find_map(|g| {
        if let GenericArgument::Type(t) = g {
            Some(t)
        } else {
            None
        }
    })
}

/// Splits `Result<T, E>` into (T, Some(E)). For a one-argument `Result<T>`
/// alias, `alias_err` supplies the error type when the alias is known.
pub fn split_result<'t>(ty: &'t Type) -> Option<(&'t Type, Option<&'t Type>, &'t syn::Path)> {
    let Type::Path(p) = ty else { return None };
    if p.qself.is_some() {
        return None;
    }
    let last = p.path.segments.last()?;
    if last.ident != "Result" {
        return None;
    }
    let PathArguments::AngleBracketed(a) = &last.arguments else { return None };
    let tys: Vec<&Type> = a
        .args
        .iter()
        .filter_map(|g| if let GenericArgument::Type(t) = g { Some(t) } else { None })
        .collect();
    match tys.len() {
        1 => Some((tys[0], None, &p.path)),
        2 => Some((tys[0], Some(tys[1]), &p.path)),
        _ => None,
    }
}

/// Generic parameters and where-clause bounds as `[T: A + B, const N: usize]`.
/// Returns "" when there are no type/const parameters.
pub fn render_generics(g: &syn::Generics, r: &Render) -> String {
    use std::collections::BTreeMap;
    let mut extra: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(w) = &g.where_clause {
        for pred in &w.predicates {
            if let syn::WherePredicate::Type(pt) = pred {
                let name = pt.bounded_ty.to_token_stream().to_string();
                let b = r.bounds(pt.bounds.iter());
                if !b.is_empty() {
                    extra.entry(name).or_default().push(b);
                }
            }
        }
    }
    let mut parts = Vec::new();
    for p in &g.params {
        match p {
            syn::GenericParam::Type(tp) => {
                let name = tp.ident.to_string();
                let mut bs: Vec<String> = Vec::new();
                let own = r.bounds(tp.bounds.iter());
                if !own.is_empty() {
                    bs.push(own);
                }
                if let Some(more) = extra.remove(&name) {
                    bs.extend(more);
                }
                if bs.is_empty() {
                    parts.push(name);
                } else {
                    parts.push(format!("{name}: {}", bs.join(" + ")));
                }
            }
            syn::GenericParam::Const(c) => {
                parts.push(format!("const {}: {}", c.ident, r.ty(&c.ty)));
            }
            syn::GenericParam::Lifetime(_) => {}
        }
    }
    // Where-clause bounds on things other than the declared params
    // (e.g. `Vec<T>: Debug`) are appended as-is.
    for (name, bs) in extra {
        parts.push(format!("{}: {}", name.replace(' ', ""), bs.join(" + ")));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("[{}]", parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> String {
        let ty: Type = syn::parse_str(s).unwrap();
        Render { self_name: Some("Me") }.ty(&ty)
    }

    #[test]
    fn mapping() {
        assert_eq!(t("String"), "str");
        assert_eq!(t("&'a str"), "str");
        assert_eq!(t("Vec<u8>"), "bytes");
        assert_eq!(t("&[u8]"), "bytes");
        assert_eq!(t("&mut [f32]"), "[f32]");
        assert_eq!(t("[f32; 3]"), "[f32; 3]");
        assert_eq!(t("Option<Box<Node>>"), "Node?");
        assert_eq!(t("std::collections::HashMap<String, Vec<Entity>>"), "dict[str, [Entity]]");
        assert_eq!(t("HashSet<u32>"), "set[u32]");
        assert_eq!(t("()"), "None");
        assert_eq!(t("(i32, f32)"), "(i32, f32)");
        assert_eq!(t("Self"), "Me");
        assert_eq!(t("Arc<Mutex<World>>"), "Arc[Mutex[World]]");
        assert_eq!(t("fn(u32) -> bool"), "fn(u32) -> bool");
        assert_eq!(t("impl Fn(&str) -> bool + Send"), "fn(str) -> bool + Send");
        assert_eq!(t("Box<dyn Error + Send>"), "dyn Error + Send");
        assert_eq!(t("std::io::Error"), "io.Error");
        assert_eq!(t("<T as Iterator>::Item"), "T::Item");
        assert_eq!(t("SmallVec<[u32; 4]>"), "[u32]");
    }

    #[test]
    fn arrays_in_containers() {
        // Vec<[T; N]> keeps the array element; only inline-storage vectors unwrap it.
        assert_eq!(t("Vec<[u32; 3]>"), "[[u32; 3]]");
        assert_eq!(t("VecDeque<[f32; 2]>"), "[[f32; 2]]");
        assert_eq!(t("Vec<[u8; 4]>"), "[[u8; 4]]");
        assert_eq!(t("Vec<Vec<[f32; 2]>>"), "[[[f32; 2]]]");
        assert_eq!(t("&[[u32; 3]]"), "[[u32; 3]]");
        assert_eq!(t("[[u8; 4]; 2]"), "[[u8; 4]; 2]");
        assert_eq!(t("Option<[f32; 6]>"), "[f32; 6]?");
        assert_eq!(t("Box<[u32]>"), "[u32]");
        assert_eq!(t("Box<[u8]>"), "bytes");
        assert_eq!(t("HashMap<String, [u32; 3]>"), "dict[str, [u32; 3]]");
        assert_eq!(t("Vec<(u32, [u16; 2])>"), "[(u32, [u16; 2])]");
        // Inline-storage vectors: the backing array gives the element type.
        assert_eq!(t("SmallVec<[u8; 16]>"), "bytes");
        assert_eq!(t("SmallVec<[[f32; 3]; 4]>"), "[[f32; 3]]");
        assert_eq!(t("ArrayVec<[u32; 8]>"), "[u32]");
        assert_eq!(t("ArrayVec<u32, 8>"), "[u32]");
        assert_eq!(t("TinyVec<[u32; 8]>"), "[u32]");
    }

    #[test]
    fn generics() {
        let f: syn::ItemFn = syn::parse_str("fn f<'a, T: Clone, U, const N: usize>(x: T) where U: Into<String> {}").unwrap();
        let r = Render { self_name: None };
        assert_eq!(render_generics(&f.sig.generics, &r), "[T: Clone, U: Into[str], const N: usize]");
    }
}
