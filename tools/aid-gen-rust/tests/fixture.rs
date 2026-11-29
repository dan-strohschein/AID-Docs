//! End-to-end tests over the `testdata/ws` workspace.
//! Regenerate the golden file with `UPDATE_GOLDEN=1 cargo test`.

use std::process::Command;

fn run(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_aid-gen-rust"))
        .args(args)
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/ws"))
        .output()
        .expect("run aid-gen-rust");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn golden_internal() {
    let got = run(&["--stdout", "--internal"]);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/ws.internal.aid");
    if std::env::var("UPDATE_GOLDEN").is_ok() {
        std::fs::write(path, &got).unwrap();
    }
    let want = std::fs::read_to_string(path).expect("golden file; run with UPDATE_GOLDEN=1");
    assert_eq!(got, want);
}

#[test]
fn call_graph() {
    let got = run(&["--stdout", "--internal"]);
    for needle in [
        // cross-crate, through a renamed dependency and a re-export
        "@calls [demo-core/geom.Vec3.new, demo-core/geom.Vec3.normalized, demo-core/geom.Vec3.length, demo-core.World.new, App.tick, demo-core.Step.run]",
        // Arc<Mutex<World>>.lock().unwrap() receiver
        "@calls [demo-core.World.total_energy]",
        // closure param of iter().map, for-loop element, if-let on Option, Result alias + unwrap
        "@calls [Body.energy, demo-core/geom.Shape.center, demo-core/geom.Vec3.length, World.body, helper]",
        // generic bound and dyn Trait
        "@sig [S: Step](s: S) -> None\n@calls [Step.run]",
        "@sig (s: dyn Step) -> None\n@calls [Step.step]",
        // enum variant payload in match
        "@fn Shape.center\n@sig (self) -> Vec3\n@calls [Vec3.normalized]",
        // Result<T> alias resolved to its error type
        "@sig (self, id: u32) -> Body ! CoreError",
        // overloaded trait impls merge into one entry
        "@sig (a: [f32; 3]) -> Vec3\n@sig (t: (f32, f32, f32)) -> Vec3",
        // name collision in one directory is qualified by sub-module
        "@type shape::Config",
        "@type vec::Config",
        "WORLD_DEBUG: str — read by World.old_energy",
    ] {
        assert!(got.contains(needle), "missing:\n{needle}\n\nin:\n{got}");
    }
    assert!(!got.contains("fn t"), "cfg(test) items must be skipped");
}

#[test]
fn public_only() {
    let got = run(&["--stdout"]);
    assert!(!got.contains("@fn helper"), "private fn leaked");
    assert!(!got.contains("@type App"), "private type leaked");
    assert!(got.contains("@fields_visibility partial\n@fields\n  shape: Shape\n"), "pub(crate) field should be hidden");
    assert!(got.contains("@fields_visibility private"), "World's private fields");
    // Calls to private functions are not listed when those aren't emitted.
    assert!(got.contains("@calls [Body.energy, demo-core/geom.Shape.center, demo-core/geom.Vec3.length, World.body]\n"));
}
