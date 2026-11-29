<!-- guidance -->
### TypeScript focus

Read function bodies, class and interface definitions, and exported module state. Look especially for:

- Async contracts: promises that can reject, rejections that go unhandled, missing `await` (floating promises), and work that races across `await` points on shared state.
- `null`/`undefined` handling: non-null assertions (`!`), optional chaining that silently skips work, and `any`/`as` casts that defeat type checking.
- `this` binding: methods passed as callbacks without binding, and arrow vs function semantics.
- Listener and subscription lifetimes: `addEventListener`, `on(...)`, observables, and timers that are never removed or cleared.
- Shared mutable objects passed by reference and mutated by several modules.
- Module-level state and side effects at import time.

<!-- error_map -->
### @error_map format (TypeScript)

If the module throws custom `Error` subclasses, rejects promises with known errors, or returns result/error unions, add @error_map blocks:

```
@error_map <name>
@purpose <what this error group covers>
@entries
  <ErrorClass or result variant> — <when it occurs> | <classification> | <metric> | <caller_behavior> [src: file:LINE]
```

Classification values: retriable, fatal, fatal_for_batch, silent_drop, logged_only

<!-- concurrency -->
### @lock format (TypeScript)

JavaScript is single-threaded per event loop, but state is still shared across `await` points, Web Workers/worker threads, and `SharedArrayBuffer`/`Atomics`. Document mutexes, queues, or "in-flight" flags that serialize async work.

```
@lock <LockName>
@kind <Mutex library | Atomics | in-flight flag | serial queue | Worker message passing>
@purpose <what data/invariant this protects>
@protects <specific state guarded>
@acquired_by [<function1>, <Class.method>]
@ordering <ordering constraints>
@source_file <relative/path>
@source_line <line number>
```
