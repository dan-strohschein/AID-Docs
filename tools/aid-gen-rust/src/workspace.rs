//! Cargo workspace and crate discovery.
//!
//! Reads `Cargo.toml` files to find every crate that should be documented:
//! the members of a `[workspace]` (glob patterns expanded, `exclude` honored),
//! a single `[package]`, or — for a directory that is neither — every crate
//! found below it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// A crate to extract.
#[derive(Debug, Clone)]
pub struct CrateInfo {
    /// Package name as written in Cargo.toml (e.g. `concordia-render`).
    pub name: String,
    /// Name the crate is referred to by in code (e.g. `concordia_render`,
    /// or the `[lib] name` when set).
    pub ident: String,
    /// Crate directory (contains Cargo.toml).
    pub dir: PathBuf,
    /// Package version (resolves `version.workspace = true`).
    pub version: String,
    /// Dependencies: name used in code → package name.
    pub deps: BTreeMap<String, String>,
}

/// Find all crates under `root`.
pub fn discover(root: &Path) -> Result<Vec<CrateInfo>, String> {
    let manifest = root.join("Cargo.toml");
    let mut crates = Vec::new();
    if manifest.is_file() {
        let doc = read_toml(&manifest)?;
        let ws_version = doc
            .get("workspace")
            .and_then(|w| w.get("package"))
            .and_then(|p| p.get("version"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        if let Some(ws) = doc.get("workspace") {
            let members = str_list(ws.get("members"));
            let excludes: Vec<PathBuf> = str_list(ws.get("exclude"))
                .iter()
                .flat_map(|p| expand_glob(root, p))
                .collect();
            let mut seen = std::collections::HashSet::new();
            for pat in &members {
                for dir in expand_glob(root, pat) {
                    if excludes.iter().any(|e| dir.starts_with(e)) || !seen.insert(dir.clone()) {
                        continue;
                    }
                    if let Ok(Some(c)) = read_crate(&dir, ws_version.as_deref()) {
                        crates.push(c);
                    }
                }
            }
        }
        if doc.get("package").is_some() {
            if let Some(c) = read_crate(root, ws_version.as_deref())? {
                if !crates.iter().any(|x| x.dir == c.dir) {
                    crates.push(c);
                }
            }
        }
        if !crates.is_empty() {
            crates.sort_by(|a, b| a.dir.cmp(&b.dir));
            return Ok(crates);
        }
    }
    // Not a crate or workspace: look for crates below.
    walk_for_crates(root, &mut crates, 0);
    crates.sort_by(|a, b| a.dir.cmp(&b.dir));
    if crates.is_empty() {
        return Err(format!("no Cargo.toml crates found in {}", root.display()));
    }
    Ok(crates)
}

fn walk_for_crates(dir: &Path, out: &mut Vec<CrateInfo>, depth: usize) {
    if depth > 6 {
        return;
    }
    let manifest = dir.join("Cargo.toml");
    if manifest.is_file() {
        if let Ok(Some(c)) = read_crate(dir, None) {
            out.push(c);
            return;
        }
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut subdirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !skip_dir(p))
        .collect();
    subdirs.sort();
    for d in subdirs {
        walk_for_crates(&d, out, depth + 1);
    }
}

/// Directories never searched: hidden, build output, vendored code.
pub fn skip_dir(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.starts_with('.') || name == "target" || name == "node_modules" || name == "vendor"
}

fn read_toml(path: &Path) -> Result<toml::Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.parse::<toml::Value>().map_err(|e| format!("{}: {e}", path.display()))
}

fn str_list(v: Option<&toml::Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn read_crate(dir: &Path, ws_version: Option<&str>) -> Result<Option<CrateInfo>, String> {
    let manifest = dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Ok(None);
    }
    let doc = read_toml(&manifest)?;
    let Some(pkg) = doc.get("package") else { return Ok(None) };
    let Some(name) = pkg.get("name").and_then(|n| n.as_str()) else { return Ok(None) };
    let version = match pkg.get("version") {
        Some(toml::Value::String(s)) => s.clone(),
        Some(toml::Value::Table(t)) if t.get("workspace").and_then(|w| w.as_bool()) == Some(true) => {
            ws_version.unwrap_or("0.0.0").to_string()
        }
        _ => "0.0.0".to_string(),
    };
    let ident = doc
        .get("lib")
        .and_then(|l| l.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or(name)
        .replace('-', "_");
    let mut deps = BTreeMap::new();
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(t) = doc.get(section).and_then(|d| d.as_table()) {
            for (key, val) in t {
                let pkg_name = val
                    .get("package")
                    .and_then(|p| p.as_str())
                    .unwrap_or(key)
                    .to_string();
                deps.insert(key.replace('-', "_"), pkg_name);
            }
        }
    }
    Ok(Some(CrateInfo {
        name: name.to_string(),
        ident,
        dir: dir.to_path_buf(),
        version,
        deps,
    }))
}

/// Expand a Cargo member pattern (`crates/*`, `examples/*/scripts/*`).
/// Supports `*` and `?` within path segments, which is what Cargo members use
/// in practice.
pub fn expand_glob(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut current = vec![root.to_path_buf()];
    for seg in pattern.split('/').filter(|s| !s.is_empty() && *s != ".") {
        let mut next = Vec::new();
        for base in &current {
            if seg.contains('*') || seg.contains('?') {
                let Ok(entries) = fs::read_dir(base) else { continue };
                let mut found: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok())
                    .filter(|e| e.path().is_dir())
                    .filter(|e| wildcard_match(seg, &e.file_name().to_string_lossy()))
                    .map(|e| e.path())
                    .collect();
                found.sort();
                next.extend(found);
            } else {
                let p = base.join(seg);
                if p.exists() {
                    next.push(p);
                }
            }
        }
        current = next;
    }
    current
}

fn wildcard_match(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    fn go(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => (0..=t.len()).any(|i| go(&p[1..], &t[i..])),
            Some('?') => !t.is_empty() && go(&p[1..], &t[1..]),
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    go(&p, &t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard() {
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("concordia-*", "concordia-render"));
        assert!(!wildcard_match("concordia-*", "jolt-sys"));
        assert!(wildcard_match("a?c", "abc"));
    }
}
