<!-- guidance -->
### C# focus

Read method bodies, class/record/struct definitions, and interfaces. Look especially for:

- Exception contracts: which exceptions public methods throw, which are caught and swallowed, and exceptions used for control flow.
- Disposal: `IDisposable`/`IAsyncDisposable` ownership, `using` coverage, and who disposes injected dependencies.
- Async correctness: `async void`, `.Result`/`.Wait()` deadlocks, missing `CancellationToken` propagation, and `ConfigureAwait` assumptions.
- Event subscriptions: `+=` without a matching `-=`, which keeps subscribers alive (memory leaks).
- Nullability: `!` suppressions and nullable reference warnings that hide real nulls.
- Deferred execution: LINQ queries enumerated several times or after the source has changed.
- Dependency-injection lifetimes: scoped services captured by singletons.

<!-- error_map -->
### @error_map format (C#)

If the module defines exception types or throws well-defined exceptions, add @error_map blocks:

```
@error_map <name>
@purpose <what this exception group covers>
@entries
  <ExceptionType> — <when it is thrown> | <classification> | <metric> | <caller_behavior> [src: file:LINE]
```

Classification values: retriable, fatal, fatal_for_batch, silent_drop, logged_only

<!-- concurrency -->
### @lock format (C#)

Document `lock` statements, `SemaphoreSlim`, `Monitor`, `ReaderWriterLockSlim`, `Interlocked` operations, and concurrent collections that protect shared state.

```
@lock <LockName>
@kind <lock | SemaphoreSlim | Monitor | ReaderWriterLockSlim | Interlocked | ConcurrentDictionary>
@purpose <what data/invariant this lock protects>
@protects <specific fields or state guarded>
@acquired_by [<Class.Method1>, <Class.Method2>]
@ordering <lock ordering constraints>
@source_file <relative/path>
@source_line <line number>
```
