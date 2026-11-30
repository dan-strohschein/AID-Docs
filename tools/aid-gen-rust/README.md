# aid-gen-rust

Generates Layer 1 AID files from Rust: a single crate or a whole Cargo workspace. It parses with [`syn`](https://docs.rs/syn) and needs neither a compile nor `rustc` metadata, so it works on code that doesn't build yet.

```bash
# install (needs a Rust toolchain; puts the binary in ~/.cargo/bin)
cargo install --git https://github.com/dan-strohschein/AID-Docs aid-gen-rust
# or, from a checkout of this repo
cargo install --path tools/aid-gen-rust

aid-gen-rust --internal --output .aidocs /path/to/workspace
```

squire versions with Rust support run it automatically (`squire init` / `squire generate`) for any directory with a `Cargo.toml`, as long as `aid-gen-rust` is on `PATH`, in `~/.cargo/bin`, or in `~/go/bin`.

## Flags

| Flag | Default | Meaning |
|------|---------|---------|
| `--output <dir>` | `.aidocs` | Where to write the `.aid` files |
| `--stdout` | off | Print everything to stdout instead |
| `--version <v>` | crate version | `@version` in every header (default: each crate's Cargo version, resolving `version.workspace = true`) |
| `--internal` | off | Include private items: functions, types and fields. Recommended: private functions carry most of a crate's call graph. |
| `--crate <name>` | all | Only write modules of this crate (repeatable, `*` wildcards) |
| `--exclude <name>` | none | Skip this crate (repeatable, `*` wildcards) |
| `--shaders <dir>` | the `--output` dir | Slang `.aid` files to link shader-name literals to (see [Calls into shaders](#calls-into-shaders)) |
| `-v` | off | Progress output |

Flags take one or two dashes. A trailing `/...` on the path is accepted, as in `aid-gen-go`.

## What gets documented

The path may be a workspace root (its `members` globs are expanded and `exclude` is honored), a single crate, or a directory containing crates. Only `src/` is read: `tests/`, `benches/`, `examples/` of a crate, `build.rs`, `target/`, and hidden directories are skipped, as are `#[cfg(test)]` items, `#[test]` functions, and files declared `#[cfg(test)] mod x;`.

Every source directory becomes one AID module, written as `<module with / → .>.aid`:

| Source | `@module` | File |
|--------|-----------|------|
| `crates/concordia-render/src/*.rs` | `concordia-render` | `concordia-render.aid` |
| `crates/concordia-render/src/gi/*.rs` | `concordia-render/gi` | `concordia-render.gi.aid` |
| `crates/concordia-render/src/gi/photon/*.rs` | `concordia-render/gi/photon` | `concordia-render.gi.photon.aid` |

`@source_file` paths are relative to the path you pass (normally the workspace root), so give the same root to `aid-gen-l2 generate --source` and `--project-root`.

When two files in one directory define the same name (`shape.rs` and `vec.rs` both have `Config`), each is qualified by its sub-module: `shape::Config`, `vec::Config`.

The mapping from Rust to AID fields is in [spec/generation.md §2.4](../../spec/generation.md#24-rust).

## Call graph

`@calls` is resolved across the whole workspace in a second pass, after every crate is indexed. A call into another module is written as its qualified name (`concordia-rhi.Device.wait_idle`), which cartograph matches exactly. The resolver follows `use` imports (renames, re-exports, globs), `crate::`/`super::` paths, renamed dependencies, trait dispatch through generic bounds and `dyn Trait`, and infers receiver types through fields, return types, `?`, `unwrap`, `Arc`/`Box`/lock guards, indexing, `for` loops, iterator closures, and `match`/`if let` bindings. Calls whose target it can't determine (closures stored in variables, macro-generated code, methods of external crates) are left out rather than guessed.

On Concordia (≈300K lines, 60 crates) it writes 96 files with 7,646 functions and 12,796 call edges in under a second. Cartograph resolves 99.5% of those edges, and the rest are cross-module names that are ambiguous to cartograph.

### Calls into shaders

Engines name a shader entry point with string literals: `compute_pipeline(device, compiler, "gather.slang", "gather_rays")`. When the output directory already holds Slang AID files from [`aid-gen-slang`](../aid-gen-slang), each such pair (a `.slang`/`.hlsl` file literal followed by entry-name literals, in one call, method call or macro) becomes an edge to the entry point:

```
@fn Gather.new
@calls [concordia-render.compute_pipeline, concordia-render/shaders.gather_rays, concordia-render/shaders.gather_resolve, concordia-render/shaders.gather_filter]
```

Matching uses the `@fn` name and `@source_file` of the Slang files. A path in the literal (`"post/blur.slang"`) must match the end of `@source_file`. When two crates have the same file and entry name, the caller's own crate wins, and if that's still ambiguous no edge is added. So generate shaders first:

```bash
aid-gen-slang --output .aidocs .
aid-gen-rust --internal --output .aidocs .
```

squire does this order itself. With `--stdout`, pass `--shaders <dir>` to link. Entry names held in variables (`compute_pipeline(.., "x.slang", entry)`) can't be linked. On Concordia, all 48 such references outside `#[cfg(test)]` code link to their entry points.

## Rust-specific fields

| Field | On | Meaning |
|-------|----|---------|
| `@trait_impl` | `@fn` | The trait(s) a method implements |
| `@unsafe true` | `@fn` | `unsafe fn` |
| `@const_fn true` | `@fn` | `const fn` |

These are documented in [spec/fields.md](../../spec/fields.md). Parsers ignore unknown fields, so other AID tools are unaffected.

## Layer 2

`aid-gen-l2` works on these files as on any other L1 output. aidkit versions with a `rust` language profile (`tools/aidkit/pkg/l2/profiles/rust.md`) steer the generator toward panics, `Result` contracts, ownership and `Drop` order, `unsafe`/FFI safety contracts, and engine invariants (handles, units, coordinate spaces); older ones fall back to the generic profile:

```bash
aid-gen-l2 generate --l1 .aidocs/concordia-core.aid --source . > prompt.txt
aid-gen-l2 review --draft .aidocs/concordia-core.aid --project-root .
```

## Tests

```bash
cargo test
```

`testdata/ws` is a two-crate workspace covering re-exports, a renamed dependency, a `Result<T>` alias, traits with default methods, generic and `dyn` dispatch, `Arc<Mutex<T>>` receivers, enum payload bindings, overloaded `From` impls, a name collision, `cfg(test)` and `@env`. `testdata/ws.internal.aid` is the golden output; regenerate it with `UPDATE_GOLDEN=1 cargo test`.
