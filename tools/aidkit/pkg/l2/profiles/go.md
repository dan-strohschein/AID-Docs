<!-- guidance -->
### Go focus

Read function bodies, type definitions, and error sentinels (`var ErrX = errors.New(...)`). Look especially for:

- Error handling contracts: which errors are wrapped vs returned bare, which callers check `errors.Is`, and errors that get silently dropped.
- Goroutine lifetimes: what starts a goroutine, what stops it (context cancellation, closed channel), and leaks on early return.
- Resource ownership: who must call `Close()`/`Stop()`, and defer ordering.
- Nil-safety: nil maps written to, nil interfaces holding typed nil pointers, zero-value structs that must not be used.
- Context propagation: functions that should take or honor `ctx` but don't.

<!-- error_map -->
### @error_map format

If the module defines error sentinel values (e.g., ErrOutOfOrder, ErrNotFound), add @error_map blocks:

```
@error_map <name>
@purpose <what this error group covers>
@entries
  <ErrorName> — <when it occurs> | <classification> | <metric> | <caller_behavior> [src: file:LINE]
```

Classification values: retriable, fatal, fatal_for_batch, silent_drop, logged_only

<!-- concurrency -->
### @lock format

Document architecturally significant locks (skip trivial internal mutexes):

```
@lock <LockName>
@kind <sync.Mutex | sync.RWMutex | chan struct{} | atomic | sync.Cond>
@purpose <what data/invariant this lock protects>
@protects <specific fields or state guarded>
@acquired_by [<Function1>, <Function2>]
@ordering <lock ordering constraints>
@source_file <relative/path>
@source_line <line number>
```
