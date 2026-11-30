//! aid-gen-slang — Layer 1 AID generator for Slang (and HLSL) shaders.
//!
//! Finds every `.slang`/`.slangh`/`.hlsl`/`.hlsli` file under a directory,
//! parses declarations with a tolerant hand-written parser, resolves
//! `import`s, `#include`s and the call graph across files, and writes one
//! `.aid` file per source directory.

mod calls;
mod emit;
mod index;
mod lex;
mod parse;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: aid-gen-slang [flags] <project-dir>

Generate Layer 1 AID files from Slang/HLSL shader source.

Flags:
  --output <dir>     Output directory for .aid files (default .aidocs)
  --stdout           Print to stdout instead of writing files
  --list             Print one line per module: <dir>\\t<module>\\t<file>.aid, then exit
  --version <v>      @version for every file (default: the enclosing Cargo crate's version, else 0.0.0)
  --include <dir>    Extra import/#include search directory (repeatable; relative to <project-dir>)
  --exclude <glob>   Skip files or directories matching this name or path (repeatable; * wildcards)
  -v                 Verbose progress on stderr
  -h, --help         Show this help

Skipped: hidden directories, target/, node_modules/, third_party/, vendor/,
external/, tests/, benches/, examples/, build/, out/.
Flags may be written with one or two dashes.";

struct Args {
    output: PathBuf,
    stdout: bool,
    list: bool,
    version: Option<String>,
    include: Vec<PathBuf>,
    exclude: Vec<String>,
    verbose: bool,
    path: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args { output: PathBuf::from(".aidocs"), stdout: false, list: false, version: None, include: vec![], exclude: vec![], verbose: false, path: None };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        if !arg.starts_with('-') {
            if a.path.is_some() {
                return Err("only one source directory may be given".into());
            }
            a.path = Some(PathBuf::from(arg));
            continue;
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (arg.clone(), None),
        };
        let name = flag.trim_start_matches('-');
        let mut value = |n: &str| inline.clone().or_else(|| it.next()).ok_or(format!("--{n} needs a value"));
        match name {
            "output" | "o" => a.output = PathBuf::from(value("output")?),
            "stdout" => a.stdout = true,
            "list" => a.list = true,
            "version" => a.version = Some(value("version")?),
            "include" | "I" => a.include.push(PathBuf::from(value("include")?)),
            "exclude" => a.exclude.push(value("exclude")?),
            // Accepted for symmetry with the other generators; shaders have no
            // useful public/private split, so everything is always included.
            "internal" => {}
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
            eprintln!("aid-gen-slang: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Some(path) = args.path.clone() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let path = PathBuf::from(path.to_string_lossy().trim_end_matches("/...").to_string());
    let root = match fs::canonicalize(&path) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("aid-gen-slang: {}: {e}", path.display());
            return ExitCode::from(1);
        }
    };
    let files = index::discover(&root, &args.exclude);
    let opts = index::Options { version: args.version.clone(), include_dirs: args.include.clone() };
    let mut ix = index::Index::build(&root, &files, &opts, args.verbose && !args.list);
    if args.list {
        for am in &ix.aids {
            let dir = if am.dir.is_empty() { "." } else { am.dir.as_str() };
            println!("{dir}\t{}\t{}.aid", am.name, aid_file_stem(&am.name));
        }
        return ExitCode::SUCCESS;
    }
    calls::resolve_all(&mut ix);
    for w in &ix.warnings {
        eprintln!("warning: {w}");
    }
    if !args.stdout {
        if let Err(e) = fs::create_dir_all(&args.output) {
            eprintln!("aid-gen-slang: create {}: {e}", args.output.display());
            return ExitCode::from(1);
        }
    }
    let mut written = 0;
    for a in 0..ix.aids.len() {
        let text = emit::emit_module(&ix, a);
        if args.stdout {
            print!("{text}");
            println!();
            continue;
        }
        let out = args.output.join(format!("{}.aid", aid_file_stem(&ix.aids[a].name)));
        // Never overwrite another generator's file (a Rust module of the same name).
        if let Some(lang) = existing_lang(&out) {
            if lang != "slang" {
                eprintln!("aid-gen-slang: not overwriting {} (@lang {lang}); module {} skipped", out.display(), ix.aids[a].name);
                continue;
            }
        }
        if let Err(e) = fs::write(&out, text) {
            eprintln!("aid-gen-slang: write {}: {e}", out.display());
            return ExitCode::from(1);
        }
        written += 1;
        if args.verbose {
            eprintln!("  → {}", out.display());
        }
    }
    let n_calls: usize = ix.fns.iter().map(|f| f.calls.len()).sum();
    if args.verbose || !args.stdout {
        eprintln!("aid-gen-slang: {written} AID files, {} files parsed, {} functions, {n_calls} resolved call edges", ix.files.len(), ix.fns.len());
    }
    ExitCode::SUCCESS
}

/// `@lang` of an existing .aid file.
fn existing_lang(p: &std::path::Path) -> Option<String> {
    let text = fs::read_to_string(p).ok()?;
    text.lines().take(40).find_map(|l| l.strip_prefix("@lang ").map(|v| v.trim().to_string()))
}

/// `concordia-render/shaders` → `concordia-render.shaders` (as aid-gen-rust).
pub fn aid_file_stem(module: &str) -> String {
    module.replace('/', ".")
}

pub fn glob(pat: &str, s: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some(b'*') => (0..=t.len()).any(|i| go(&p[1..], &t[i..])),
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    go(pat.as_bytes(), s.as_bytes())
}
