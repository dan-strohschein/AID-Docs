<!-- guidance -->
### Focus

Read function/method bodies and type definitions. Look especially for error-handling contracts (what fails, how it is signalled, what callers do), resource ownership and cleanup, shared mutable state, and ordering assumptions between functions.

<!-- error_map -->
### @error_map format

If the module defines named errors or error codes, add @error_map blocks:

```
@error_map <name>
@purpose <what this error group covers>
@entries
  <ErrorName> — <when it occurs> | <classification> | <metric> | <caller_behavior> [src: file:LINE]
```

Classification values: retriable, fatal, fatal_for_batch, silent_drop, logged_only

<!-- concurrency -->
### @lock format

Document architecturally significant locks and other synchronization:

```
@lock <LockName>
@kind <primitive>
@purpose <what data/invariant this lock protects>
@protects <specific fields or state guarded>
@acquired_by [<Function1>, <Function2>]
@ordering <lock ordering constraints>
@source_file <relative/path>
@source_line <line number>
```
