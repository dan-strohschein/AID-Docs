# AID Generation Design

**How AID files are produced from source code and documentation.**

---

## 1. Generation architecture

AID generation is a three-layer pipeline. Each layer produces progressively higher-quality output. The layers are designed to be independent — a project can stop at any layer and still have useful AID files.

### Layer 1: Mechanical extraction

Parse source code and extract everything that has a direct structural mapping to AID fields. No inference, no guessing. This layer is deterministic and fast.

**What it produces:**
- Module header (`@module`, `@lang`, `@version`)
- Function entries with `@fn`, `@sig`, `@params` (names and types only)
- Type entries with `@type`, `@kind`, `@fields` or `@variants`
- Trait entries with `@trait`, `@requires`
- Constant entries with `@const`, `@type`, `@value`
- `@returns` (type only, no semantic description)
- `@deprecated` (from language-level deprecation markers)
- `@since` (from version control history, if available)
- `@calls` (from AST analysis of function bodies)
- `@source_file` and `@source_line` (exact source location)
- `@tested` (by checking if test files reference the function)
- `@test_hint` (by matching test function name patterns like `TestFn` or `test_fn`)
- `@test_framework` (inferred from test file patterns: `_test.go`, `test_*.py`, `*.test.ts`)
- `@env` — partial (by finding `os.Getenv()`, `os.environ`, `process.env` calls)
- `@global_state` — partial (from package-level `var` declarations in Go, module-level vars in Python)
- `@reads` / `@writes` — partial (from AST field access analysis, requires type resolution)

**What it cannot produce:**
- `@purpose` (requires understanding intent)
- `@errors` (requires tracing all raise/throw paths, not just declared exceptions)
- `@pre` / `@post` (requires understanding contracts)
- `@effects` (requires classifying I/O behavior)
- `@invariants` (requires understanding type guarantees)
- `@thread_safety` (requires concurrency analysis)
- `@workflow` (requires understanding multi-step patterns)
- `@antipatterns` (requires experience/tribal knowledge)
- Constraint syntax (`Range`, `Must be`, `Must match`) — types give you the type, not the valid range
- `@cross_cutting`, `@convention`, `@lifecycle` — project-level entries require architectural understanding
- `@services` (requires knowing what a URL/connection connects to)
- `@mock_strategy` (requires understanding test patterns)
- `@layers`, `@boundaries`, `@patterns` — project-level architectural context
- `@init_order` (requires understanding initialization dependencies)

**Quality tier: Skeleton.** Useful as a starting point. Missing most of what makes AID valuable.

### Layer 2: AI-assisted inference

An AI agent reads the mechanical skeleton alongside the source code, docstrings, existing documentation, README, and tests. It fills in the semantic fields that require understanding.

**What it adds:**
- `@purpose` for every entry (synthesized from docstrings, naming, context)
- `@errors` with provenance annotations (`[origin]`, `[from: FnName]`) (traced from source code)
- `@params` constraints (inferred from validation code, docstrings, tests)
- `@pre` / `@post` (inferred from assertions, documentation, usage patterns)
- `@effects` (classified from I/O calls in the implementation)
- `@invariants` (inferred from constructors, validation, and usage)
- `@thread_safety` (inferred from locking, shared state, documentation)
- `@complexity` (inferred from algorithm structure)
- `@related` with typed relationships (inferred from call graphs and type relationships)
- `@workflow` blocks (synthesized from README examples, test patterns, and API shape)
- `@antipatterns` (inferred from common mistakes in issues, tests, and documentation)
- `@env` descriptions and constraints (adds context to L1-extracted variable names)
- `@services` (infers what external services URL patterns connect to)
- `@mock_strategy` (inferred from test file analysis)
- `@reads` / `@writes` verification (confirms and fills gaps in L1's partial extraction)
- `@cross_cutting` entries (identifies cross-module patterns from call graphs)
- `@convention` entries (infers conventions from statistical code analysis)
- `@lifecycle` entries (infers from init functions and startup patterns)

**What it struggles with:**
- Constraints not enforced in code (API rate limits, external system requirements)
- Error conditions from transitive dependencies
- Thread safety of compositions (individual functions may be safe but combined usage may not be)
- Workflows spanning multiple modules
- Antipatterns only known to experienced users

**Quality tier: Production-ready for most use cases.** Good enough for an AI agent to use the library correctly. May miss edge cases.

### Layer 3: Human review

A human (library author or experienced user) reviews the AI-generated AID file and:
- Corrects any inaccurate inferences
- Adds constraints known only from domain experience
- Adds workflows for advanced usage patterns
- Adds antipatterns learned from production incidents
- Marks the file as reviewed (confidence marker for consumers)

**Quality tier: Authoritative.** The AID file is a trusted contract.

---

## 2. Language-specific extraction mappings

### 2.1 Python

| Source construct | AID field | Notes |
|-----------------|-----------|-------|
| `def name(...)` | `@fn name` | |
| `def name(...) -> Type` | `@sig` return type | |
| Parameter with type hint | `@sig` param type | `param: str` → `param: str` |
| Parameter with default | `@sig` optional marker | `param: str = "x"` → `param?: str` |
| `*args: Type` | `@sig` variadic | `...args: Type` |
| `**kwargs: Type` | `@params` sub-fields | Expand known keys if documented |
| `class Name:` | `@type Name` / `@kind class` | |
| `@dataclass` | `@type Name` / `@kind struct` | Fields from class attributes |
| `class Name(Enum):` | `@type Name` / `@kind enum` | Variants from members |
| `class Name(TypedDict):` | `@type Name` / `@kind struct` | Fields from annotations |
| `class Name(Protocol):` | `@trait Name` | `@requires` from methods |
| `ABC` / `abstractmethod` | `@trait Name` | `@requires` from abstract methods |
| `NAME = value` (module-level) | `@const NAME` | |
| Docstring (first line) | `@purpose` candidate | Layer 2 refines |
| `raise ExceptionType` | `@errors` candidate | Layer 2 traces all paths |
| `@deprecated` decorator | `@deprecated` | |
| `typing.Optional[T]` | `T?` in AID | |
| `typing.Union[A, B]` | Depends on context | Error union if in return type with exception, otherwise note in description |
| `self` parameter | `self` in `@sig` | Determine `mut self` by Layer 2 analysis of whether method mutates instance state |
| `async def name(...)` | `async` in `@sig` | `@sig async (params) -> ReturnType` |
| `@overload` decorator | Multiple `@sig` lines | Each overload becomes a separate `@sig` |
| `class Name(Base):` | `@extends Base` | Class inheritance — mechanical extraction |
| `class Name(Base1, Base2):` | `@extends Base1, Base2` | Multiple inheritance |
| `__enter__`/`__exit__` methods | `@implements [Closeable]` | Context manager protocol |
| `__iter__` method | `@implements [Iterable]` | Iterator protocol |
| `__hash__` method | `@implements [Hashable]` | Hashable protocol |
| `sys.platform` checks | `@platform` candidate | Layer 2 traces platform-conditional code |

#### Python-specific challenges

- **`**kwargs`**: Python's kwargs are unstructured. If the docstring or type stub enumerates known keys, map them to `@params` sub-fields. Otherwise, note `**kwargs: dict[str, any]` and flag for human review.
- **Exception hierarchy**: Python exceptions use inheritance. `@errors` should list the most specific exception, not the base class. Layer 2 must trace `raise` statements through the call graph.
- **Dynamic types**: Functions without type hints produce incomplete `@sig` entries. Layer 2 can infer types from docstrings, usage, and tests. Missing types should use `any` rather than being omitted.
- **Decorators**: `@property`, `@staticmethod`, `@classmethod` affect the signature. Properties should map to `@fields` on the parent type, not `@fn` entries. Static methods have no `self`. Class methods receive `cls` which maps to a constructor-like pattern.
- **Mutability inference**: Python has no `const` or `mut` keyword. Layer 2 must analyze method bodies — if the method writes to `self.x`, it's `mut self`. If it only reads, it's `self`. When uncertain, default to `mut self` (conservative).

### 2.2 Go

| Source construct | AID field | Notes |
|-----------------|-----------|-------|
| `func Name(...)` | `@fn Name` | |
| `func (t Type) Name(...)` | `@fn Type.Name` | Value receiver → `self`. Pointer receiver → `mut self`. |
| `(result Type, err error)` | `@sig` → `-> Type ! Error` | Map Go's multi-return error pattern to AID error syntax |
| `type Name struct` | `@type Name` / `@kind struct` | |
| `type Name interface` | `@trait Name` | |
| `type Name int` + `iota` | `@type Name` / `@kind enum` | Variants from const block |
| `type Name = Other` | `@type Name` / `@kind alias` | |
| Exported (`Name`) vs unexported (`name`) | Only export capitalized names | Unexported = internal, skip by default. Use `--internal` flag to include unexported functions with minimal info (`@fn` + `@sig` only) for call-graph tools like cartograph. |
| Godoc comment | `@purpose` candidate | First sentence |
| `const Name = value` | `@const Name` | |
| `io.Closer` implementation | `@implements [Closeable]` | |
| `sort.Interface` implementation | `@implements [Comparable]` | |
| `fmt.Stringer` implementation | `@implements [Display]` | |
| `runtime.GOOS` checks | `@platform` candidate | Layer 2 traces platform-conditional code |
| Embedded structs | `@extends` candidate | Go embedding is composition, not inheritance — Layer 2 decides |

#### Go-specific challenges

- **Error values vs. types**: Go uses both sentinel errors (`var ErrNotFound = errors.New(...)`) and error types (`type NotFoundError struct{...}`). Both map to `@errors` variants, but extraction differs.
- **Receiver mutability**: Pointer receivers (`*T`) are `mut self`. Value receivers (`T`) are `self`. This is a clean mechanical mapping.
- **Interface satisfaction**: Go interfaces are implicit. Layer 2 must analyze which types satisfy which interfaces for `@implements`.
- **Context parameter**: `ctx context.Context` as first parameter is idiomatic Go but not an API-level concern. Omit from `@sig` or include with a note that it's for cancellation/deadline propagation. Recommend: include in `@sig` as `ctx: Context` and note cancellation behavior in `@pre` or `@post`.

### 2.3 TypeScript

| Source construct | AID field | Notes |
|-----------------|-----------|-------|
| `function name(...)` | `@fn name` | |
| `class Name { method(...) }` | `@fn Name.method` | |
| `interface Name` | `@trait Name` | |
| `type Name = { ... }` | `@type Name` / `@kind struct` | |
| `type Name = A \| B` | `@type Name` / `@kind union` | |
| `enum Name` | `@type Name` / `@kind enum` | |
| `type Name = Other` | `@type Name` / `@kind alias` | |
| `readonly field` | `self` (not `mut self`) for accessor methods | |
| `Promise<T>` | `async` in `@sig` | `@sig async (params) -> T ! Error` — show resolved type, not Promise wrapper |
| `.d.ts` file | Primary extraction source | Types without implementation |
| JSDoc `@throws` | `@errors` candidate | |
| JSDoc `@deprecated` | `@deprecated` | |
| `as const` assertions | `@const` | |
| `class A extends B` | `@extends B` | Class inheritance |
| `class A implements I` | `@implements [I]` | Interface implementation |
| Function overloads | Multiple `@sig` lines | Each overload declaration becomes a `@sig` |
| `Symbol.dispose` / `Disposable` | `@implements [Closeable]` | TC39 explicit resource management |
| `Symbol.iterator` | `@implements [Iterable]` | |
| `process.platform` checks | `@platform` candidate | Layer 2 traces |
| `T extends Constraint` | `T: Constraint` in bounds | Generics with constraints |

#### TypeScript-specific challenges

- **Union types**: TypeScript unions (`string | number`) don't map cleanly to AID. Simple unions can use AID notation. Complex unions (discriminated unions) should map to `@type` with `@kind union` and `@variants`.
- **Overloads**: TypeScript allows multiple signatures for one function. Map each overload as a separate `@sig` line.
- **`Promise<T>`**: Async functions return promises. The AID `@sig` should use `async` keyword and show the resolved type: `async (params) -> T`, not `(params) -> Promise<T>`.
- **Generics**: TypeScript generics map directly to AID generics. Constraints (`T extends Foo`) map to bounds (`T: Foo`).

### 2.4 Rust

Reference implementation: `tools/aid-gen-rust` (parses with `syn`, resolves names across a whole Cargo workspace).

| Source construct | AID field | Notes |
|-----------------|-----------|-------|
| Cargo workspace members / crate | one `@module` per source directory | `src/` → `<crate>`, `src/a/b/` → `<crate>/a/b`. Files `a.rs` and `a/mod.rs` belong to the directory they sit in. |
| `//!` inner doc of the directory's module | module `@purpose` | First sentence |
| `fn name(...)` | `@fn name` | |
| `impl Type { fn m(...) }` | `@fn Type.m` | Methods are named after the type even when the `impl` lives in another directory. |
| `&self` / `self` | `self` | `self` by value consumes the receiver; Layer 2 notes it in `@post`. |
| `&mut self`, `self: Pin<&mut Self>` | `mut self` | |
| `-> Result<T, E>` | `-> T ! E` | A one-argument `Result<T>` alias is resolved to its error type; `io::Result<T>` → `T ! io.Error`. |
| `-> Option<T>` | `-> T?` | |
| `async fn` | `async (...)` | |
| `fn f<T: Bound>() where U: B2` | `[T: Bound, U: B2](...)` | Lifetimes are dropped; const generics render as `const N: usize`. |
| `struct` (named fields) | `@type` / `@kind struct` | `@fields` lists `pub` fields; with `--internal`, all fields. Hidden fields add `@fields_visibility partial` (or `private`). |
| tuple struct with one field | `@kind newtype` | Field named `0` |
| `enum` | `@kind enum` + `@variants` | `\| Name(T, U)`, `\| Name(a: T, b: U)`, `\| Name = 3` |
| `type A = B;` | `@kind alias` | `@fields` holds `(alias): B` |
| `trait` | `@trait` + `@requires` / `@provided` | Plus one `@fn Trait.m` per method so calls through `dyn Trait` and generic bounds have a target. Supertraits → `@extends`. |
| `impl Trait for Type`, `#[derive(...)]` | `@implements [..]` on the type; `@implementors` on the trait | Trait-method entries carry `@trait_impl Trait`. Several impls of one generic trait (`From<A>`, `From<B>`) merge into one entry with several `@sig` lines. |
| `const` / `static` | `@const` with `@type` and `@value` | `static mut` and statics with interior mutability (`Mutex`, atomics, `OnceLock`) are also listed in the header's `@global_state`. |
| `unsafe fn` | `@unsafe true` | Layer 2 writes the safety contract as `@pre`. |
| `#[deprecated(note = ...)]` | `@deprecated` | |
| `std::env::var("X")`, `env!("X")` | header `@env` | |
| `#[cfg(test)]`, `#[test]` | skipped | Including files declared `#[cfg(test)] mod tests;` |
| `pub` vs `pub(crate)` / private | `pub` only by default | `--internal` includes everything; recommended, since private functions carry most of a crate's call graph. |

#### `@calls` resolution

Calls are resolved across the workspace in a second pass, so a call into another crate is listed by its qualified name (`concordia-render/gi.Probe.update`). Resolution follows `crate::`/`self::`/`super::` paths, `use` imports (renames, re-exports, globs) and dependency renames from `Cargo.toml`. Method receivers are typed from parameters, `let` annotations and initializers, constructors, field chains (`self.world.physics.step()`), return types of resolved calls, `?`/`unwrap()`, smart pointers and lock guards (`Arc<Mutex<T>>.lock().unwrap()`), indexing, `for` loops, iterator-adapter closures, `if let`/`match` bindings (including enum variant payloads), generic bounds, and `dyn`/`impl Trait`. A call whose target can't be determined is left out rather than guessed.

#### Rust-specific challenges

- **Trait dispatch.** A call through `T: Trait` or `dyn Trait` targets the trait's method entry; which implementor runs is a runtime fact. `@implementors` lists the candidates.
- **Macros.** Bodies of `macro_rules!` macros are not expanded. Calls inside macro *invocations* (`assert!(x.ok())`, `vec![a.f()]`) are found when the tokens parse as expressions or statements. Code produced by proc macros (derives, attribute macros) is invisible.
- **`cfg` variants.** Items behind `#[cfg(...)]` other than `test` are all extracted; two `cfg` variants of one function merge into one entry with two `@sig` lines when they differ.
- **Panics as errors.** `unwrap`, indexing and `assert!` are error paths that types don't show. Layer 2 records them in `@pre` or `@errors`.

### 2.5 Slang and HLSL shaders

Reference implementation: `tools/aid-gen-slang` (a tolerant declaration parser; no shader compiler needed).

| Source construct | AID field | Notes |
|-----------------|-----------|-------|
| directory of `.slang`/`.slangh`/`.hlsl`/`.hlsli` files | one `@module` per directory | Inside a Cargo package: `<crate>/<path from the crate root>` (`crates/r/shaders/` → `r/shaders`). When the crate also has `src/<same path>/*.rs` (which `aid-gen-rust` names the same), a `-slang` suffix is added: `r/conformance-slang`. Elsewhere: the path from the project root. |
| `module x;`, `implementing x;`, `__include y;` | (scope) | Files of one Slang module see each other's declarations. |
| `import a.b;` | `@depends` | Resolved to `a/b.slang` next to the importer, in `--include` directories, then by path suffix anywhere in the project. Imports are not transitive unless `__exported`. |
| `#include "x"` | (scope) | Textual: the included file's declarations and imports become visible. |
| `T f(P p)`, `func f(p: P) -> T` | `@fn f`, `@sig (p: P) -> T` | Parameter modifiers stay in the signature: `(inout y: float, out indices tris: [uint3; 1], uniform push: Push)`. `void` → `None`. |
| `T f<T : IFoo>(...)`, `where T : IFoo`, `__generic<T>` | `[T: IFoo](...)` | Value generics render as `let N: int`. |
| `[shader("compute")]`, `[numthreads(8, 8, 1)]` | `@shader_stage`, `@numthreads` | Other attributes → `@attributes [outputtopology(triangle), ForceInline]`. |
| `: SV_DispatchThreadID`, `: SV_Target` | `@semantics id: SV_DispatchThreadID, return: SV_Target` | Kept out of `@sig` so signatures stay parseable. |
| `struct`, `class` | `@type` / `@kind struct` | All fields. Methods → `@fn Type.m`; `__init` → `@fn Type.__init` returning the type. |
| `cbuffer Name { ... }` | `@kind struct` | `@purpose` starts with `cbuffer`. |
| `enum` | `@kind enum` + `@variants` | |
| `typealias A = B;`, `typedef B A;` | `@kind alias` | `@fields` holds `(alias): B` |
| `interface` | `@trait` + `@requires` / `@provided` | Plus one `@fn Iface.m` per method, as for Rust traits. Base interfaces → `@extends`. |
| `struct S : I`, `extension S : I` | `@implements` / `@implementors` | Extension methods become `@fn S.m` (also for builtins: `float3.m`). |
| `static const`, top-level `let`, object-like `#define` with a value | `@const` with `@type` and `@value` | A `#define`'s type is inferred from its literal (`int`, `uint`, `float`, `bool`, else `macro`). Include guards are dropped. |
| global resources, `uniform`s, `groupshared`, `static` variables | header `@global_state` | `g_out: RWStructuredBuffer[float4] — shader parameter, binding 0 set 1 (kernel.slang:10)` |
| no `public` in a file that declares a `module` | `@visibility internal` | Files without a module declaration have no visibility rules. |
| comment block directly above a declaration | `@purpose` | First sentence. |

Types: `StructuredBuffer<T>` → `StructuredBuffer[T]`, `T*` → `*T`, `T x[4]` → `[T; 4]`, `T x[]` → `[T]`. Two files of one directory that define the same name are qualified by file stem: `gather::Push`, `temporal::Push`.

#### `@calls` resolution

Calls are resolved against what the calling file can see (its Slang module, `#include`s, imports and their `__exported` imports). Receivers of method calls are typed from parameters, local declarations (`Foo f`, `let f = Foo(...)`, `var x : T`), globals, `this` and implicit members, field chains, indexing (arrays, pointers, `StructuredBuffer<T>`, `ParameterBlock<T>`), casts, and return types of resolved calls. A call through `T : IFoo` targets `IFoo`'s method entry. Intrinsics (`normalize`, `InterlockedAdd`), swizzles and library modules outside the project are left out.

#### Host-to-shader calls

`aid-gen-rust` records string-literal pairs such as `compute_pipeline(device, compiler, "gather.slang", "gather_rays")` and, when the Slang AID files are already in its output directory (or `--shaders <dir>`), adds an edge to the entry point: `@calls [concordia-render/shaders.gather_rays]`. The match uses the `@fn` name and `@source_file` of the Slang AID files, so the two generators share no naming code. Run `aid-gen-slang` first; squire does.

#### Shader-specific challenges

- **Preprocessor variants.** All branches of an `#if` chain are read when each leaves the brace depth unchanged, so calls from every permutation are kept. When the first branch opens a body differently (`#ifdef A` / `void f(int x) {` / `#else` / `void f() {`), only the first branch is used. `#if 0` is skipped.
- **Search paths.** Import and include directories are set by the build. Without `--include`, a path-suffix search finds the file. It picks the candidate nearest the importer when several match.
- **Silent failures.** Shaders return sentinels and write status words rather than raising errors. Layer 2 maps those in `@error_map` and records the host-side contract (dispatch size, buffer layouts) in `@pre`.

### 2.6 Agentic framework extraction (Tier 4)

Tier 4 entries are extracted per **engine** (the framework), not per language — though the named frameworks are Python-first today. The `@engine` field records which mapping below was used. As with the language mappings, much of the topology is **Layer 1 mechanical** (AST analysis of graph-construction calls), while the semantic fields are **Layer 2**.

#### 2.6.1 LangGraph → AID (`@engine langgraph`)

| Source construct | AID field | Layer |
|-----------------|-----------|-------|
| `StateGraph(StateType)` | `@graph` + `@state StateType` | L1 |
| `.add_node("name", fn)` | `@nodes` line `name: fn` | L1 |
| `.add_edge("a", "b")` | `@edges` line `a -> b` | L1 |
| `.add_edge(START, "a")` / `.set_entry_point("a")` | `@entry a` | L1 |
| `.add_edge("a", END)` | `@edges` line `a -> END` | L1 |
| `.add_conditional_edges("src", router, {"x": "a", "y": END})` | `@conditional_edges` line `src: router -> a \| END` | L1 |
| Back-edge present (target precedes source) | `@cycles` entry (bound from `recursion_limit`) | L1 topology, L2 bound rationale |
| `State` TypedDict with `Annotated[T, reducer]` fields | `@type @channels` + `reducer:` constraints | L1 |
| `Annotated[list, add_messages]` / `operator.add` | `reducer: append` / `reducer: add` | L1 |
| `.compile(interrupt_before=["n"])` / `interrupt_after` | `@interrupts` line `before n` | L1 |
| `.compile(checkpointer=X)` | header `@checkpointer` + `@memory thread` | L1 |
| `@tool` decorator / `StructuredTool.from_function` | `@tool` entry + `@invoked_by llm` | L1 |
| node that calls a model | node `[Llm]` effect | L2 |
| loop-termination condition, guardrails, failure modes | `@cycles` bound, `@guardrails`, `@failure_modes` | L2 |

#### 2.6.2 LangChain / LCEL → AID (`@engine lcel`)

| Source construct | AID field | Layer |
|-----------------|-----------|-------|
| `a \| b \| c` (RunnableSequence) | `@graph @composition sequence` with ordered `@edges` | L1 |
| `RunnableParallel({...})` | `@composition parallel` | L1 |
| `RunnableBranch(...)` | `@composition branch` | L1 |
| `.with_fallbacks([...])` | `@composition fallback` | L1 |
| `.map()` | `@composition map` | L1 |
| `ChatPromptTemplate.from_messages(...)` | `@prompt` + `@inputs` from template variables | L1 |
| `ChatAnthropic(...)` / `ChatOpenAI(...)` | `@model` + `@provider`/`@model_id`/`@params` | L1 |
| `.with_structured_output(Schema)` | `@model @structured_output Schema` | L1 |
| `@tool` / `Tool(...)` | `@tool` entry | L1 |
| retriever (`vectorstore.as_retriever()`) | `@tool` with `[Embed, Net]` effects | L1 mechanical, L2 effect classification |
| prompt failure modes, determinism rationale | `@failure_modes`, `@determinism` | L2 |

#### 2.6.3 Pipecat → AID (`@engine pipecat`)

| Source construct | AID field | Layer |
|-----------------|-----------|-------|
| `Pipeline([p1, p2, ...])` | `@graph @engine pipecat` with ordered `@edges` | L1 |
| `FrameProcessor` subclass | `@nodes` entry | L1 |
| `ParallelPipeline([...])` | `@composition parallel` | L1 |
| `Frame` subclass | `@frames` entry | L1 |
| `push_frame(frame, FrameDirection.DOWNSTREAM)` | edge `: FrameType [downstream]` | L1 mechanical, L2 to resolve which edge |
| STT / LLM / TTS service classes | nodes with `[Llm]` / `[Stream]` / `[Net]` effects | L2 |
| interruption handling (`StartInterruptionFrame`) | upstream `@frames` entry + edge | L1 |

#### Layer split for Tier 4

- **Layer 1 (mechanical):** graph topology (`@nodes`, `@edges`, `@conditional_edges`, `@entry`), reducer annotations from `Annotated[...]`, `@interrupts` from compile flags, `@tool`/`@model`/`@prompt` skeletons, `@engine`. A back-edge is detectable mechanically, so the *existence* of a cycle is L1.
- **Layer 2 (semantic):** the cycle's **bound and termination rationale**, node `@effects` classification (`Llm`/`Tool`/`Stream`), `@guardrails`, `@failure_modes`, `@determinism` judgments, and `@antipatterns`. As elsewhere, L2 claims should carry `[src:]` references for verification.

---

## 3. Generation pipeline

```
Source code + docs + tests
        │
        ▼
┌──────────────────┐
│  Layer 1: Extract │  ← Parser per language (AST-based)
│  Mechanical       │  ← Deterministic, fast
│  skeleton.aid     │
└────────┬─────────┘
         │
         ▼
┌──────────────────┐
│  Layer 2: Infer   │  ← AI agent reads skeleton + source + docs
│  AI-enhanced      │  ← Fills @purpose, @errors, @pre/@post,
│  enhanced.aid     │  ← @effects, @workflows, @antipatterns
└────────┬─────────┘
         │
         ▼
┌──────────────────┐
│  Layer 3: Review  │  ← Human reviews and corrects
│  Human-approved   │  ← Adds domain knowledge
│  final.aid        │
└────────┬─────────┘
         │
         ▼
┌──────────────────┐
│  Validate         │  ← Check AID file against spec
│                   │  ← Required fields present?
│                   │  ← Cross-references resolve?
│                   │  ← Constraints parseable?
└──────────────────┘
```

### 3.1 Layer 1 implementation strategy

Layer 1 is a set of per-language extractors that operate on the AST (abstract syntax tree) of the source code.

**Input:** Source files, type stubs (`.pyi`, `.d.ts`), package metadata
**Output:** Partial `.aid` file with all mechanically extractable fields

Each extractor:
1. Parses the source into an AST
2. Walks exported/public declarations
3. Maps each declaration to the appropriate AID entry type
4. Extracts type information, defaults, and structural relationships
5. Outputs the `.aid` skeleton

Layer 1 extractors should be conservative — only emit fields they are certain about. An empty `@errors` is better than a wrong one. Missing fields are expected; the file is a skeleton.

### 3.2 Layer 2 implementation strategy

Layer 2 is an AI agent that receives the skeleton and all available context.

**Input:** Skeleton `.aid` file + source code + docstrings + README + tests + existing docs
**Output:** Complete `.aid` file with all fields populated

The agent's prompt should:
1. Present the AID spec (so it knows the format and field semantics)
2. Present the skeleton (so it knows what's already extracted)
3. Present the source code for the module
4. Present any existing documentation (docstrings, README sections, wiki)
5. Present test files (tests reveal usage patterns, error cases, and edge cases)
6. Ask the agent to fill in every missing field, generate workflows, and flag uncertainties

**Key instructions for the inference agent:**
- When uncertain about an error condition, include it with a `// inferred` comment
- When a constraint is likely but not confirmed, use the constraint with a `// unverified` comment
- Generate at least one workflow per module (the basic usage lifecycle)
- Flag any function that takes `self` where mutability could not be determined
- For `@thread_safety`, default to "Unknown" rather than guessing

### 3.3 Validation

After generation, a validator checks:

1. **Structural validity** — does the file parse according to the AID grammar?
2. **Required fields** — are `@purpose` and `@sig`/`@fields`/`@variants` present?
3. **Cross-reference integrity** — do all `@related` names resolve to entries in this file or known modules?
4. **Constraint syntax** — are all constraints using recognized keywords (`Range`, `Must be`, etc.)?
5. **Method binding** — does every `@fn Type.method` have a corresponding `@type Type` with the method in `@methods`?
6. **Signature consistency** — do `@params` entries match the parameters in `@sig`?
7. **Error consistency** — do `@errors` entries match the error types in `@sig`?

Validation produces warnings, not errors. A file with warnings is still usable — it just signals where human review is most needed.

---

## 4. Incremental generation

AID files should be regenerable as libraries evolve. The generation pipeline must support incremental updates:

1. **Detect changes** — compare the library's current version against the version in `@version`
2. **Re-extract** — run Layer 1 on the updated source
3. **Diff** — identify new, changed, and removed API surface
4. **Merge** — for new entries, run Layer 2 inference. For changed entries, update the mechanical fields and flag semantic fields for re-review. For removed entries, delete them.
5. **Preserve human edits** — fields that were human-reviewed should not be overwritten by Layer 2 unless the underlying API changed

This requires tracking provenance: which fields came from Layer 1, which from Layer 2, which from Layer 3. A simple approach is a comment convention:

```
// [generated] — field was produced by Layer 1 or 2, not yet reviewed
// [reviewed] — field was human-reviewed and approved
```

These comments are optional and ignored by AID consumers. They exist only for the generation pipeline.

---

## 5. Quality metrics

How do we know if an AID file is good?

| Metric | Measurement | Target |
|--------|------------|--------|
| **Completeness** | % of applicable fields populated | > 90% after Layer 2 |
| **Accuracy** | Manual review sample of constraints and errors | > 95% after Layer 2 |
| **Token efficiency** | Tokens in AID file vs. equivalent human-readable docs | < 30% of human doc token count |
| **First-try correctness** | Agent generates correct code from AID without re-reads | > 85% |
| **Error coverage** | % of actual runtime errors documented in `@errors` | > 90% after Layer 2 |

The ultimate metric is **first-try correctness**: when an agent reads the AID file and generates code, how often does it work without debugging? Everything else is a proxy for this.
