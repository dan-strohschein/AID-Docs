# aid-gen-slang

Generates Layer 1 AID files from [Slang](https://shader-slang.org) and HLSL shaders (`.slang`, `.slangh`, `.hlsl`, `.hlsli`). It parses declarations with its own tolerant parser, so it needs neither `slangc` nor shaders that compile, and it reads every `#ifdef` permutation.

```bash
# install (needs a Rust toolchain; puts the binary in ~/.cargo/bin)
cargo install --git https://github.com/dan-strohschein/AID-Docs aid-gen-slang
# or, from a checkout of this repo
cargo install --path tools/aid-gen-slang

aid-gen-slang --output .aidocs /path/to/project
```

squire versions with extra-generator support run it automatically after detecting shader files (`squire init` / `squire generate`), as long as `aid-gen-slang` is on `PATH`, in `~/.cargo/bin`, or in `~/go/bin`.

## Flags

| Flag | Default | Meaning |
|------|---------|---------|
| `--output <dir>` | `.aidocs` | Where to write the `.aid` files |
| `--stdout` | off | Print everything to stdout instead |
| `--list` | off | Print `<dir>\t<module>\t<file>.aid` per module and exit (used by squire) |
| `--version <v>` | crate version | `@version` in every header (default: the enclosing Cargo crate's version, resolving `version.workspace = true`; `0.0.0` outside Cargo) |
| `--include <dir>` | none | Extra `import`/`#include` search directory, relative to the project (repeatable) |
| `--exclude <glob>` | none | Skip files or directories whose name or project-relative path matches (repeatable, `*` wildcards) |
| `-v` | off | Progress output |

Hidden directories and `target/`, `node_modules/`, `third_party/`, `thirdparty/`, `vendor/`, `external/`, `tests/`, `benches/`, `examples/`, `build/` and `out/` are skipped.

## Modules

Every directory of shaders becomes one AID module, written as `<module with / → .>.aid`:

| Source | `@module` | File |
|--------|-----------|------|
| `crates/concordia-render/shaders/*.slang` | `concordia-render/shaders` | `concordia-render.shaders.aid` |
| `crates/concordia-rhi-vulkan/src/spike/*.slang` | `concordia-rhi-vulkan/src/spike` | `concordia-rhi-vulkan.src.spike.aid` |
| `crates/concordia-rhi/conformance/*.slang` (next to `src/conformance/*.rs`) | `concordia-rhi/conformance-slang` | `concordia-rhi.conformance-slang.aid` |
| `shaders/post/*.hlsl` (no Cargo package) | `shaders/post` | `shaders.post.aid` |

Inside a Cargo package the name is `<crate>/<path from the crate root>`. aid-gen-rust names `src/<dir>` as `<crate>/<dir>`, so when the crate also has Rust files in `src/<same path>`, the shader module gets a `-slang` suffix. As a safety net, the generator never overwrites an existing `.aid` file whose `@lang` isn't `slang`: it warns and skips that module. When two files in one directory define the same name (`gather.slang` and `temporal.slang` both have `Push`), each is qualified by its file stem: `gather::Push`, `temporal::Push`.

The mapping from Slang to AID fields is in [spec/generation.md §2.5](../../spec/generation.md#25-slang-and-hlsl-shaders). In short:

```
@fn trace_hw
@sig (id: uint3, uniform push: TracePush) -> None
@calls [trace_hits, trace_ray, trace_miss, trace_hit]
@shader_stage compute
@numthreads 64, 1, 1
@semantics id: SV_DispatchThreadID
@source_file crates/concordia-render/shaders/trace_hw.slang
@source_line 12
```

Shader parameters and `groupshared` memory go in the header's `@global_state` with their bindings. `static const`s and valued `#define`s become `@const` entries. `interface`s become `@trait` entries with `@implementors`. Methods from `extension` blocks become `@fn Type.m` entries.

## Call graph

`@calls` resolves against what each file can see: its Slang module (`module`/`implementing`/`__include`), `#include`d files, imported modules, and their `__exported import`s. Imports resolve the way `slangc` does (`import a.b;` → `a/b.slang` next to the importer or in `--include` directories). The build's search paths aren't visible, so the generator then falls back to the matching path suffix anywhere in the project. Method receivers are typed from parameters, locals, globals, `this`, field chains, indexing (arrays, pointers, `StructuredBuffer<T>`, `ParameterBlock<T>`), casts and return types. A call through a generic `T : IFoo` goes to `IFoo`'s method entry. Intrinsics and swizzles are left out.

On Concordia's shaders (53 files, about 7K lines) it writes 8 files with 433 functions and 692 call edges in well under a second. Every call to a function the project defines resolves. Cartograph follows 97% of the edges; the rest point at overloads that AID merges into one entry.

### Calls from host code

[`aid-gen-rust`](../aid-gen-rust#calls-into-shaders) links `"gather.slang", "gather_rays"` literals in Rust calls to these entry points when it finds the Slang `.aid` files in its output directory. So run `aid-gen-slang` first:

```bash
aid-gen-slang --output .aidocs .
aid-gen-rust --internal --output .aidocs .
```

## Layer 2

aidkit versions with a `slang` language profile (`tools/aidkit/pkg/l2/profiles/slang.md`) steer `aid-gen-l2` toward the host contract (dispatch sizes, push constants, buffer layouts shared with the CPU), bounds and sentinel values, numerics and coordinate spaces, `groupshared`/atomic synchronization, and `#ifdef` permutations:

```bash
aid-gen-l2 generate --l1 .aidocs/concordia-render.shaders.aid --source . > prompt.txt
```

## Limits

- Expressions aren't parsed in full, so a call's target comes from the receiver's declared type. Calls through values whose type can't be traced (results of unresolved intrinsics, `auto`-like `let` bindings initialized from those) are left out.
- When an `#if` branch opens a body differently from its `#else` (two headers for one body), only the first branch is used.
- Function-like macros aren't expanded.
- Unknown syntax skips one declaration (to the next `;` or balanced `{ }`), not the file.

## Tests

```bash
cargo test
```

`testdata/proj` is a small Cargo workspace with two shader directories. It covers Slang modules, `__exported import`, `#include`, interfaces with default methods, generic dispatch, extensions, constructors, name collisions, mesh-shader parameters, `#ifdef` variants, `#if 0`, bindings, and skipped `tests/` and `third_party/` directories. `testdata/proj.aid` is the golden output; regenerate it with `UPDATE_GOLDEN=1 cargo test`.
