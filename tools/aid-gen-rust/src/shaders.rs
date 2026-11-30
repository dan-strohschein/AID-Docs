//! Calls from Rust into shaders.
//!
//! Engines name a shader entry point with two string literals in one call:
//! `compute_pipeline(device, compiler, "gather.slang", "gather_rays")`.
//! `calls.rs` records those pairs; here they are matched against the Slang
//! `.aid` files that `aid-gen-slang` already wrote (normally into the same
//! output directory), and become `@calls` edges such as
//! `concordia-render/shaders.gather_rays`. The AID files are the interface,
//! so this generator doesn't need to know how Slang modules are named.
//! Without those files (or with `--shaders` pointing nowhere) nothing is added.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

const SHADER_EXTS: &[&str] = &[".slang", ".hlsl", ".slangh", ".hlsli"];

pub fn is_shader_file(s: &str) -> bool {
    SHADER_EXTS.iter().any(|e| s.ends_with(e)) && !s.contains(char::is_whitespace)
}

pub fn is_entry_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !s.starts_with(|c: char| c.is_ascii_digit())
}

struct Entry {
    module: String,
    aid_name: String,
    source_file: String,
}

#[derive(Default)]
pub struct ShaderIndex {
    /// Free-function short name → candidates.
    by_name: HashMap<String, Vec<Entry>>,
}

impl ShaderIndex {
    /// Reads every `@lang slang` / `@lang hlsl` file in `dir`.
    pub fn load(dir: &Path) -> ShaderIndex {
        let mut ix = ShaderIndex::default();
        let Ok(rd) = fs::read_dir(dir) else { return ix };
        let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "aid")).collect();
        paths.sort();
        for p in paths {
            let Ok(text) = fs::read_to_string(&p) else { continue };
            let mut module = None;
            let mut lang_ok = false;
            let mut cur: Option<String> = None;
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("@module ") {
                    module = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("@lang ") {
                    lang_ok = matches!(v.trim(), "slang" | "hlsl");
                    if !lang_ok {
                        break;
                    }
                } else if line == "---" {
                    cur = None;
                } else if let Some(v) = line.strip_prefix("@fn ") {
                    let v = v.trim();
                    // Methods (`Type.m`) are never entry points.
                    cur = (!v.contains('.')).then(|| v.to_string());
                } else if let (true, Some(v), Some(name), Some(m)) = (lang_ok, line.strip_prefix("@source_file "), &cur, &module) {
                    let short = name.rsplit("::").next().unwrap_or(name).to_string();
                    ix.by_name.entry(short).or_default().push(Entry { module: m.clone(), aid_name: name.clone(), source_file: v.trim().to_string() });
                    cur = None;
                }
            }
        }
        ix
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    /// `"gi/gather.slang", "gather_rays"` from a function of `krate` →
    /// `concordia-render/shaders.gather_rays`. Ambiguous matches (the same
    /// file name and entry in two crates, neither of them `krate`) are dropped.
    pub fn resolve(&self, file: &str, entry: &str, krate: &str) -> Option<String> {
        let cands = self.by_name.get(entry)?;
        let file = file.trim_start_matches("./");
        let matches: Vec<&Entry> = cands.iter().filter(|e| e.source_file == file || e.source_file.ends_with(&format!("/{file}"))).collect();
        let pick = match matches.len() {
            0 => return None,
            1 => matches[0],
            _ => {
                let own: Vec<&&Entry> = matches.iter().filter(|e| e.module == krate || e.module.starts_with(&format!("{krate}/"))).collect();
                if own.len() != 1 {
                    return None;
                }
                own[0]
            }
        };
        Some(format!("{}.{}", pick.module, pick.aid_name))
    }
}
