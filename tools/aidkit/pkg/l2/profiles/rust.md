<!-- guidance -->
### Rust focus

`@source_file` paths are relative to the Cargo workspace root. Each L1 module is one source directory of one crate (`<crate>` for `src/`, `<crate>/<dir>` for `src/<dir>/`). Entries named `a::Name` were qualified by sub-module because two files in the directory define the same name. L1 already records `@calls` (resolved across crates, including trait dispatch through generic bounds and `dyn Trait`), `@implements` (derives and `impl Trait for`), `@trait_impl` on trait-method entries, `@unsafe`, and `@global_state` for `static`s. The compiler already enforces types and lifetimes, so spend effort on what it can't check:

- **Panics.** `unwrap()`/`expect()`, indexing and slicing out of range, integer overflow in debug builds, `RefCell` double borrows, `unreachable!`/`todo!`, and explicit `panic!`/`assert!`. A panic is an error path: put the condition in `@pre` or `@errors`. Note `debug_assert!` checks that release builds skip.
- **Error contracts.** For each `Result`, list the variants a function can return, and where it uses `?` say which callee each one comes from (`[from: Callee]`). Look for errors that are logged and dropped (`let _ =`, `.ok()`), and for `From` impls that convert errors silently.
- **Ownership and lifetimes in the API.** Methods that consume `self`, borrows that must outlive a call (handles, guards, `&mut` views), `Drop` impls with side effects (GPU/OS resource release, flushing), and the order those must run in. `Clone` may be cheap (a shared `Arc` handle) or a deep copy: say which.
- **`unsafe` and FFI.** For every `@unsafe` entry and every `unsafe` block behind a safe API, give the safety contract as `@pre`: aliasing, alignment, initialization, thread affinity, lifetime of raw pointers, and who frees memory across the FFI boundary (`*-sys` crates).
- **Invariants that types don't encode.** Index/handle validity (generational IDs, slot maps), "must call `init`/`begin` first" ordering, units (meters vs pixels, radians vs degrees, linear vs sRGB), coordinate spaces and handedness, normalized vectors, and capacity limits from constants.
- **Generic and trait contracts.** What implementors of each `@trait` must guarantee beyond the signature, default-method behaviour that implementors rely on, and blanket impls that change which method a call reaches.
- **Feature flags and `cfg`.** Behaviour that differs by `#[cfg(feature = ...)]`, target OS or architecture (`@platform`).
- **Hot paths.** Allocation in per-frame or per-element code, `@complexity` of the main algorithms, and work that must stay off the main or render thread.

For `@workflow` blocks, prefer the crate's real lifecycles: construct → configure → run/step → shutdown; resource create → use → drop; and the per-frame order across modules (input → simulation → extraction → rendering), as `@calls` shows it.

<!-- error_map -->
### @error_map format (Rust)

Map the module's error enums and how each failure is signalled: an `Err` variant, `None`, a panic, or a logged-and-ignored failure. For enum variants, use `Enum::Variant` names.

```
@error_map <ErrorEnum or area>
@purpose <what this group of failures covers>
@entries
  <Enum::Variant | None | panic: condition> — <when it occurs> | <classification> | <propagation: ? / map_err / From / logged / dropped> | <caller_behavior> [src: file:LINE]
```

Classification values: recoverable, fatal, panic, silent_drop, logged_only, debug_only (debug_assert)

<!-- concurrency -->
### @lock format (Rust)

Document architecturally significant synchronization: `Mutex`/`RwLock` (std or parking_lot), atomics with their `Ordering`, channels, `Arc` shared state, `thread_local!`, and `Send`/`Sync` bounds or `unsafe impl Send/Sync` that the design relies on. Note which values must stay on one thread (GPU contexts, windowing, `Rc`), and lock ordering that prevents deadlock. Note where holding a guard across `.await` or a long call would block.

```
@lock <LockName>
@kind <Mutex | RwLock | Atomic(Ordering) | channel | Arc<…> | thread_local | unsafe impl Send/Sync>
@purpose <what data/invariant this protects>
@protects <specific fields or state guarded>
@acquired_by [<Type.method>, <Type.method>]
@ordering <lock ordering or memory-ordering constraints>
@source_file <relative/path>
@source_line <line number>
```
