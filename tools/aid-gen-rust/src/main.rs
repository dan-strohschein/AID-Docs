//! aid-gen-rust — Layer 1 AID generator for Rust.
//!
//! Parses every crate of a Cargo workspace (or a single crate) with `syn`,
//! builds a workspace-wide symbol index, resolves the call graph, and writes
//! one `.aid` file per source directory (`<crate>` for `src/`,
//! `<crate>/<dir>` for `src/<dir>/`).

mod calls;
mod emit;
mod index;
mod resolve;
mod shaders;
mod types;
mod workspace;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: aid-gen-rust [flags] <workspace-or-crate-dir>

Generate Layer 1 AID files from Rust source.

Flags:
  --output <dir>     Output directory for .aid files (default .aidocs)
  --stdout           Print to stdout instead of writing files
  --version <v>      @version for every file (default: each crate's Cargo version)
  --internal         Include private items (fns, types, fields) — recommended for call graphs
  --crate <name>     Only generate for this crate (repeatable; package name, * wildcards ok)
  --exclude <name>   Skip this crate (repeatable; * wildcards ok)
  --shaders <dir>    Slang .aid files that 'x.slang', 'entry' call arguments link to
                     (default: the --output dir; run aid-gen-slang first)
  -v                 Verbose progress on stderr
  -h, --help         Show this help

Flags may be written with one or two dashes.";

struct Args {
    output: PathBuf,
    stdout: bool,
    version: Option<String>,
    internal: bool,
    only: Vec<String>,
    exclude: Vec<String>,
    shaders: Option<PathBuf>,
    verbose: bool,
    path: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args { output: PathBuf::from(".aidocs"), stdout: false, version: None, internal: false, only: vec![], exclude: vec![], shaders: None, verbose: false, path: None };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if arg.starts_with('-') => (f.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let name = flag.trim_start_matches('-');
        let mut value = |n: &str| inline.clone().or_else(|| it.next()).ok_or(format!("--{n} needs a value"));
        if !arg.starts_with('-') {
            if a.path.is_some() {
                return Err("only one source directory may be given".into());
            }
            a.path = Some(PathBuf::from(arg));
            continue;
        }
        match name {
            "output" | "o" => a.output = PathBuf::from(value("output")?),
            "stdout" => a.stdout = true,
            "version" => a.version = Some(value("version")?),
            "internal" => a.internal = true,
            "crate" => a.only.push(value("crate")?),
            "exclude" => a.exclude.push(value("exclude")?),
            "shaders" => a.shaders = Some(PathBuf::from(value("shaders")?)),
            "v" | "verbose" => a.verbose = true,
            "h" | "help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return Err(format!("unknown flag {arg}")),
        }
    }
    Ok(a)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("aid-gen-rust: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Some(path) = args.path.clone() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    // Accept `dir/...` like the Go generator.
    let path = PathBuf::from(path.to_string_lossy().trim_end_matches("/...").to_string());
    let root = match fs::canonicalize(&path) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("aid-gen-rust: {}: {e}", path.display());
            return ExitCode::from(1);
        }
    };
    let crates = match workspace::discover(&root) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("aid-gen-rust: {e}");
            return ExitCode::from(1);
        }
    };
    // Paths in @source_file are relative to the workspace root.
    let root = if root.join("Cargo.toml").is_file() { root } else { root.clone() };
    let mut ix = index::Index::build(&root, crates, args.verbose);
    ix.finalize(&index::Options { include_internal: args.internal });
    calls::resolve_all(&mut ix);
    let shader_dir = args.shaders.clone().or_else(|| (!args.stdout).then(|| args.output.clone()));
    let mut n_shader = 0;
    if let Some(dir) = shader_dir {
        let si = shaders::ShaderIndex::load(&dir);
        if !si.is_empty() {
            for f in 0..ix.fns.len() {
                let krate = ix.crates[ix.aids[ix.fns[f].aid].krate].name.clone();
                let resolved: Vec<String> = ix.fns[f].shader_refs.iter().filter_map(|(file, entry)| si.resolve(file, entry, &krate)).collect();
                n_shader += resolved.len();
                ix.fns[f].shader_calls = resolved;
            }
        }
    }

    for w in &ix.warnings {
        eprintln!("warning: {w}");
    }

    let selected = |name: &str| {
        (args.only.is_empty() || args.only.iter().any(|p| glob(p, name))) && !args.exclude.iter().any(|p| glob(p, name))
    };
    if !args.stdout {
        if let Err(e) = fs::create_dir_all(&args.output) {
            eprintln!("aid-gen-rust: create {}: {e}", args.output.display());
            return ExitCode::from(1);
        }
    }
    let mut written = 0;
    let (mut n_fns, mut n_calls) = (0, 0);
    for a in 0..ix.aids.len() {
        let krate = &ix.crates[ix.aids[a].krate];
        if !selected(&krate.name) {
            continue;
        }
        let version = args.version.clone().unwrap_or_else(|| krate.version.clone());
        let Some(text) = emit::emit_module(&ix, a, &version, args.internal) else { continue };
        n_fns += ix.fns.iter().filter(|f| f.aid == a && f.emitted).count();
        n_calls += ix.fns.iter().filter(|f| f.aid == a && f.emitted).map(|f| f.calls.len()).sum::<usize>();
        if args.stdout {
            print!("{text}");
            println!();
            continue;
        }
        let file = format!("{}.aid", aid_file_stem(&ix.aids[a].name));
        let out = args.output.join(&file);
        if let Err(e) = fs::write(&out, text) {
            eprintln!("aid-gen-rust: write {}: {e}", out.display());
            return ExitCode::from(1);
        }
        written += 1;
        if args.verbose {
            eprintln!("  → {}", out.display());
        }
    }
    if args.verbose || !args.stdout {
        let shader = if n_shader > 0 { format!(", {n_shader} into shaders") } else { String::new() };
        eprintln!("aid-gen-rust: {written} AID files, {n_fns} functions, {n_calls} resolved call edges{shader}");
    }
    ExitCode::SUCCESS
}

/// `concordia-render/gi/photon` → `concordia-render.gi.photon`. A `.` keeps
/// directory modules from colliding with crates whose names contain `-`.
pub fn aid_file_stem(module: &str) -> String {
    module.replace('/', ".")
}

fn glob(pat: &str, s: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some(b'*') => (0..=t.len()).any(|i| go(&p[1..], &t[i..])),
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    go(pat.as_bytes(), s.as_bytes())
}
