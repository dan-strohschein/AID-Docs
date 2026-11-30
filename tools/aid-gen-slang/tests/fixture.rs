//! End-to-end tests over `testdata/proj`.
//! Regenerate the golden file with `UPDATE_GOLDEN=1 cargo test`.

use std::process::Command;

fn run(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_aid-gen-slang"))
        .args(args)
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/proj"))
        .output()
        .expect("run aid-gen-slang");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn golden() {
    let got = run(&["--stdout"]);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/proj.aid");
    if std::env::var("UPDATE_GOLDEN").is_ok() {
        std::fs::write(path, &got).unwrap();
    }
    let want = std::fs::read_to_string(path).expect("golden file; run with UPDATE_GOLDEN=1");
    assert_eq!(got, want);
}

#[test]
fn extraction() {
    let got = run(&["--stdout"]);
    for needle in [
        // module naming: <crate>/<dir> inside a Cargo package, Cargo version through the workspace
        "@module gfx/shaders-slang\n@lang slang\n@version 2.1.0\n@depends [shared/lib]",
        "@module shared/lib",
        // entry point: stage, thread group, semantics; the line of the declaration, not its attributes
        "@shader_stage compute\n@numthreads 64, 1, 1\n@semantics id: SV_DispatchThreadID\n@source_file crates/gfx/shaders/kernel.slang\n@source_line 27",
        // calls: extension method on a local, #include'd fn, constructor via `let`, generic, method on a typed local,
        // and a function from a module re-exported with `__exported import`
        "@calls [Ray.at, weight, Flat.__init, shade, Flat.sample, shared/lib.hash]",
        // generic bound dispatches to the interface entry
        "@sig [S: ISampler](s: S, uv: float2) -> float4\n@calls [ISampler.sample_lod]",
        // interface default method calling a required one
        "@fn ISampler.sample_lod\n@sig (uv: float2, lod: float) -> float4\n@calls [ISampler.sample]",
        "@implementors [Flat]",
        // a name defined in two files of one directory is qualified by file
        "@type kernel::Push",
        "@type blit::Push",
        // globals with bindings
        "g_out: RWStructuredBuffer[float4] — shader parameter, binding 0 set 1 (kernel.slang:10)",
        "s_tile: [float; TILE] — groupshared (kernel.slang:11)",
        // object-like #defines with a value; include guards dropped
        "@const MAX_BOUNCES\n@purpose Maximum bounces.\n@type int\n@value 4",
        "rays: *float3",
        "@semantics return: SV_Target",
        // mesh-shader parameter modifiers and stacked attributes
        "@sig (out indices triangles: [uint3; 1], out vertices vertices: [MeshVertex; 3]) -> None\n@calls [Ray.at]\n@shader_stage mesh\n@numthreads 1, 1, 1\n@attributes [outputtopology(triangle)]",
        // balanced #ifdef: calls from both branches
        "@fn pick\n@purpose Both branches are balanced, so the calls of each are kept.\n@sig (x: float) -> float\n@calls [sq, weight]",
    ] {
        assert!(got.contains(needle), "missing:\n{needle}\n\nin:\n{got}");
    }
    assert!(!got.contains("DEFS_SLANGH"), "include guard leaked");
    assert!(!got.contains("dead"), "#if 0 code must be skipped");
    assert!(!got.contains("skipped"), "tests/ must be skipped");
    assert!(!got.contains("vendored"), "third_party/ must be skipped");
    // `#ifdef` variants that open a body differently: the first one is kept.
    assert!(got.contains("@fn weight\n@sig (x: float, y: float) -> float\n@calls [sq]"));
}

#[test]
fn list() {
    let got = run(&["--list"]);
    // crates/gfx/src/shaders/*.rs is aid-gen-rust's `gfx/shaders`, so the shader directory gets `-slang`.
    assert_eq!(got, "crates/gfx/shaders\tgfx/shaders-slang\tgfx.shaders-slang.aid\nshared/lib\tshared/lib\tshared.lib.aid\n");
}

#[test]
fn version_override() {
    let got = run(&["--stdout", "--version", "9.9.9"]);
    assert!(got.contains("@module gfx/shaders-slang\n@lang slang\n@version 9.9.9"));
}

#[test]
fn never_overwrites_other_languages() {
    let dir = std::env::temp_dir().join(format!("aid-gen-slang-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rust = "@module shared/lib\n@lang rust\n@version 1.0.0\n@aid_version 0.2\n";
    std::fs::write(dir.join("shared.lib.aid"), rust).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_aid-gen-slang"))
        .args(["--output", dir.to_str().unwrap()])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/proj"))
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not overwriting"));
    assert_eq!(std::fs::read_to_string(dir.join("shared.lib.aid")).unwrap(), rust);
    assert!(std::fs::read_to_string(dir.join("gfx.shaders-slang.aid")).unwrap().contains("@lang slang"));
    std::fs::remove_dir_all(&dir).unwrap();
}
