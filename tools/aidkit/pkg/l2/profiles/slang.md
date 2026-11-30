<!-- guidance -->
### Slang / HLSL focus

Each L1 module is one directory of shaders (`<crate>/<dir>` inside a Cargo package). `@source_file` paths are relative to the project root. Entries named `file::Name` were qualified because two files in the directory define the same name; Slang's own modules are per file (`module x;` / `import x;`), and `@depends` lists the directories they import from. Entry points carry `@shader_stage`, `@numthreads`, `@semantics` and `@attributes`; the header's `@global_state` lists shader parameters with their bindings. `@calls` from host code (Rust) into an entry point already exist in the host's AID files, so describe the CPU/GPU contract here, from the shader's side. A shader has no exceptions and few visible failures, so spend effort on what silently produces wrong pixels or hangs the GPU:

- **The host contract.** For each entry point: what the dispatch or draw must look like (thread-group count derived from `@numthreads`, vertex count for fullscreen passes, indirect arguments), what each `uniform` push-constant field means, and which buffers/textures it reads and writes. Name the host function that builds the pipeline when `@calls` from host modules points here.
- **Layout agreement.** Struct layouts shared with the CPU: field order, `float3` padding to 16 bytes, std430/std140/scalar rules, push-constant size limits, and the CPU-side type that must match (`#[repr(C)]` struct, `bytemuck` type). A mismatch is silent; flag any struct whose size or alignment depends on the target.
- **Bounds and validity.** The early `if (id.x >= count) return;` guards (and their absence), indices into bindless tables (`g_buffers.ptr[i]`) and who guarantees they are valid, sentinel values (`0xffffffff` for "none", negative distances), and out-of-range reads that return zero on one backend and fault on another. Put these in `@pre`.
- **Numerics.** Division by zero, `normalize` of a zero vector, `sqrt`/`log` of negatives, NaN/Inf propagation, half-precision ranges, and fp32 precision of world-space positions far from the origin. Units and spaces: world/view/clip/NDC/UV, linear vs sRGB, radians, premultiplied alpha, handedness and the depth convention (reversed Z, 0..1 vs -1..1).
- **Synchronization.** `groupshared` memory and the `GroupMemoryBarrierWithGroupSync` calls that order it, atomics on buffers (and whether results depend on scheduling order), wave intrinsics that assume a wave size or full occupancy, and ordering between passes that the host must enforce with barriers.
- **Permutations.** `#ifdef` / `#if` variants and `[ForceInline]`/specialization constants: which defines the host sets, how behaviour differs, and code that only compiles on one backend (SPIR-V vs Metal vs D3D).
- **Generics and interfaces.** What implementors of each `@trait` (Slang `interface`) must guarantee, and which concrete types the host specializes them with.
- **Cost.** Per-thread loops and their bounds, divergent branches, texture fetches in loops, register pressure (large local arrays), and `@complexity` per invocation.

For `@workflow` blocks, prefer the GPU pipeline as the host runs it: the sequence of passes in one frame (which entry point writes a buffer and which later one reads it), the data that flows between them, and where the host inserts barriers.

<!-- error_map -->
### @error_map format (Slang)

Shaders signal failure through data, not exceptions: sentinel values, status fields written to buffers, discarded fragments, early returns, NaNs, and outputs left unwritten. Map those, and the host code that reads them.

```
@error_map <area>
@purpose <what this group of failure signals covers>
@entries
  <signal: sentinel value | discard | early return | NaN | unwritten output> — <when it occurs> | <classification> | <who observes it: next pass / host readback / nobody> | <caller_behavior> [src: file:LINE]
```

Classification values: expected (a normal "miss"/"none" result), silent_corruption, device_lost (hang, out-of-bounds fault), debug_only

<!-- concurrency -->
### @lock format (Slang)

Document synchronization inside and across dispatches: `groupshared` arrays with their barriers, buffer atomics (`InterlockedAdd`, `atomicAdd`) and what they count, wave operations (`WaveActiveSum`, `WavePrefixSum`) and their assumptions, and read/write hazards between passes that the host must separate with barriers.

```
@lock <name>
@kind <groupshared+barrier | atomic | wave_op | inter_pass_barrier>
@purpose <what data/invariant this protects>
@protects <buffer, array or field guarded>
@acquired_by [<entry point>, <function>]
@ordering <barrier placement, atomic ordering, or which pass must finish first>
@source_file <relative/path>
@source_line <line number>
```
