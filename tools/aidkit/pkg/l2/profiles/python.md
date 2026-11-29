<!-- guidance -->
### Python focus

Read function bodies, class definitions, and module-level code (it runs at import time). Look especially for:

- Exception contracts: which exceptions each public function raises, which are caught and swallowed, and broad `except Exception` blocks that hide failures.
- Import-time side effects: module-level I/O, registration, or global state created on import; import-order dependencies.
- Mutable shared state: mutable default arguments, class attributes used as instance state, module globals mutated by several callers.
- Async correctness: blocking calls inside `async def`, un-awaited coroutines, tasks created without being kept or awaited.
- Resource handling: files, sessions, and connections closed via `with`/`finally` — or not.
- Typing gaps: `Optional` values used without a `None` check, duck-typed arguments with implicit requirements.
- Generators and iterators consumed twice, or exhausted silently.

<!-- error_map -->
### @error_map format (Python)

If the module defines exception classes or raises well-defined exceptions, add @error_map blocks:

```
@error_map <name>
@purpose <what this exception group covers>
@entries
  <ExceptionClass> — <when it is raised> | <classification> | <metric> | <caller_behavior> [src: file:LINE]
```

Classification values: retriable, fatal, fatal_for_batch, silent_drop, logged_only

<!-- concurrency -->
### @lock format (Python)

Document `threading.Lock`/`RLock`/`Condition`, `asyncio.Lock`/`Semaphore`, and state shared with threads, processes, or executor pools. The GIL does not make compound operations atomic — note read-modify-write sequences that need a lock.

```
@lock <LockName>
@kind <threading.Lock | threading.RLock | asyncio.Lock | asyncio.Semaphore | multiprocessing.Lock | queue>
@purpose <what data/invariant this lock protects>
@protects <specific attributes or state guarded>
@acquired_by [<function1>, <Class.method>]
@ordering <lock ordering constraints>
@source_file <relative/path>
@source_line <line number>
```
