<!-- guidance -->
### GDScript (Godot 4) focus

Each `@type` is a script class; `@source_file` paths are relative to the project root (`res://`). L1 already records `@signals`, `@emits`, `@autoload`, `@preloads`, and exported `@fields` — use them to see how scripts talk to each other. Behaviour in a Godot game lives as much in *when* engine callbacks run as in what the code says, so look especially for:

- **Lifecycle ordering.** `_init` → `_enter_tree` → `_ready` (children before parents) → `_process`/`_physics_process`. Flag state read before it exists: `@onready` vars or `get_node()` used before `_ready`, work in `_init` that needs the tree, and logic that depends on sibling `_ready` order.
- **Node lifetime.** `queue_free()` is deferred; references kept after free; missing `is_instance_valid()` checks on stored nodes, signal targets, and targets of timers/tweens.
- **Coroutines.** Functions that `await` (`@sig async …`) resume frames later — the node may be freed, the scene changed, or the same function re-entered meanwhile. Document re-entrancy guards and what must still hold after each `await`.
- **Signals.** For each important signal: who emits it, who connects, where it is disconnected, and handler-order assumptions. Watch for connections made in `_ready` without a matching disconnect, double connections, `CONNECT_ONE_SHOT`/`CONNECT_DEFERRED` semantics, and emitting while the emitter is being freed.
- **Global state.** Autoloads are process-wide singletons: what state they own, who mutates it, and the autoload initialization order from `project.godot` when one reads another during `_ready`.
- **Shared Resources.** `.tres`/preloaded `Resource` instances are shared by every user unless `duplicate()`d or `resource_local_to_scene` — mutating one changes it everywhere.
- **Physics vs idle frames.** Physics-state changes inside physics callbacks (e.g. `body_entered`) usually need `call_deferred`/`set_deferred`; mixing `_process` and `_physics_process` for the same state.
- **Scene coupling.** `$Path`/`get_node("…")` and `%Unique` lookups tie a script to a `.tscn` layout; note which scenes a script expects to be attached to and what breaks if nodes are renamed or moved.
- **Typing pitfalls.** Untyped `Variant` flows, integer division, float equality, `null` returned where a typed value is expected.
- **Gameplay rules as invariants.** Balance and tuning relationships between constants/exports (cooldowns, damage formulas, caps) that other code assumes — state them as `@invariants` with the constants' `[src:]`.

For `@workflow` blocks, prefer the game's real flows: input → action → effect, damage/health pipelines, spawning and despawning, save/load, scene and level transitions, UI ↔ game-state sync.

<!-- error_map -->
### @error_map format (GDScript)

GDScript has no exceptions. Errors surface as `Error` return codes (`OK`, `ERR_*`), `null`/sentinel returns, `push_error`/`push_warning` logging, and `assert()` — which is **stripped from release exports**, so any check that must hold in shipped builds cannot rely on it. Map how each failure is signalled and what callers do with it:

```
@error_map <name>
@purpose <what this group of failures covers>
@entries
  <ERR_* code, null return, or condition> — <when it occurs> | <classification> | <signal: return code / null / push_error / assert> | <caller_behavior> [src: file:LINE]
```

Classification values: recoverable, fatal, silent_drop, logged_only, debug_only (assert)

<!-- concurrency -->
### @lock format (GDScript)

Document `Mutex`/`Semaphore` use and any data shared with `Thread` or `WorkerThreadPool` tasks. Most of the scene tree is not thread-safe: note any node access from a worker thread and how results return to the main thread (`call_deferred`, signals, polling).

```
@lock <LockName>
@kind <Mutex | Semaphore | Thread | WorkerThreadPool | call_deferred handoff>
@purpose <what data/invariant this protects>
@protects <specific vars or state guarded>
@acquired_by [<Class.method>, <Class.method>]
@ordering <lock ordering or main-thread handoff constraints>
@source_file <relative/path>
@source_line <line number>
```
