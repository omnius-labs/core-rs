# Rust Structure Conventions

## 1. Role of this document

This document defines where responsibilities go in the hand-written Rust code of the omnius-labs repositories.
The intended readers are the developers and AI agents who change Rust in core-rs or in a repository that includes core-rs as a submodule.

rustfmt checks formatting, and clippy checks common errors.
This document covers only the responsibility boundaries between types, functions, and modules that those do not judge, the grouping of `use` declarations, re-exports, and where SQL runs.
[testing.md](./testing.md) covers tests.

The other repositories read this file through their core-rs submodule and do not keep a copy.
The conventions and the checker therefore always come from the same commit.

### 1.1 Division of responsibilities among documents

| Document | Owns |
| --- | --- |
| This document | Where responsibilities go in Rust, exceptions for free functions, use declaration groups, re-exports, where SQL runs, and how to check |
| [testing.md](./testing.md) | What to test, how to write tests, and the ban on test hooks in production code |
| The design document of each repository | Feature design, invariants, and adopted rationale |
| The issue document of each repository | Clear bugs confirmed in the code |

What a type is in charge of is defined by the design documents.
This document defines how to place that responsibility into Rust types, functions, and modules.

### 1.2 Scope

Both conventions apply to the code that `cargo make lint-style` checks.
Each repository excludes paths, such as generated code and references to other repositories, in the `lint-style.toml` of its workspace root.

This document does not cover the following code.

| Out of scope | Reason |
| --- | --- |
| Test modules, test functions, and integration tests | [testing.md](./testing.md) covers them, except for the use declaration groups in chapter 5 |
| `fn main` | The entrypoint the language requires |

## 2. Owners of behavior

### 2.1 Prefer the natural owner

Processing whose types represent inputs or results, types with state, and adapters that interpret an external format live in the `impl` of that type.
This lets the caller tell the state and the inputs apart from the function name and arguments alone, and closes the blast radius of a change within the type.

```rust
// shape to avoid
fn detect_format(head: &[u8]) -> Result<ArchiveFormat> { ... }

// shape with a clear owner
impl ArchiveFormat {
    fn detect(head: &[u8]) -> Result<Self> { ... }
}
```

There is no need to create a meaningless type only to move free functions into types.
The following kinds of processing may be free functions when they have no natural owner.

- low-level stateless algorithms used by multiple peer types
- platform boundaries wrapping an OS API or FFI
- callbacks the framework requires as functions

When a free function is placed in production code, leave the reason next to the code with a chapter 4 marker.

### 2.2 unit structs and related functions without self

A type without fields is usable when the type name expresses one role.
Stateless trait implementations, parsers, migrators, and converters fit this shape.

```rust
struct ElementParser;

impl ElementParser {
    fn parse_tcp_ip(element: &Element) -> Result<SocketAddr> { ... }
}
```

A unit struct is not a repository for free functions.
Do not create a type with a name that can hold any processing, such as `Util`, `Helpers`, or `Functions`.

Related functions that do not take `self` are not limited to constructors returning `Self`.
It is enough that the operations fit the role the type represents and do not become a place to add unrelated responsibilities.

### 2.3 One file handles one concept

Files are split by a cohesive responsibility, not by the number of types.
A main type, its trait implementations, dedicated input and output types, and fakes may coexist.

Putting an implementation and its fake in `clock.rs`, or placing multiple precisions of the same representation in `timestamp.rs`, fits within one concept.
On the other hand, do not gather loosely related processing into `util.rs` or `helpers.rs`, or name a file after only a processing stage like `extract.rs` and put functions in it.

Keep the file name able to explain the concept the file owns.

## 3. What types hold

### 3.1 Split dependencies by lifetime

When a dependency keeps being used by the same party after construction, receive it in the constructor and hold it in a field.
Method arguments hold only the operation inputs that change per call.

Whether to use a generic, a trait object, or `Arc` is decided by whether sharing and dynamic dispatch are needed.
Do not unify everything into `Arc<dyn Trait>` just because it is an external boundary.

The number of arguments alone cannot distinguish dependencies from inputs.
When arguments grow, check the lifetime of each value before reducing the count.

### 3.2 Split error conversion by whether context matters

A one-to-one context-independent conversion from an external error to the crate's error lives in `From`.
Only conversions that produce the same `ErrorKind` wherever `?` is used qualify.

A conversion whose classification changes with the context of the called feature, such as encryption, unsupported formats, or corruption, lives in the adapter or domain type that owns the external format.
This conversion keeps the original error as the source wherever possible.

### 3.3 Constructor names

If there is one standard path for creating a type, `new` may be used even when it fails and returns `Result<Self>`.
`parse`, `open`, `connect`, and `acquire` are used when the name should express the meaning of an operation rather than plain construction.

`Default` is implemented only by types with one valid default.
It is not used to fill required values with placeholders.

## 4. Markers for free functions

### 4.1 Permanent exceptions

A production free function without a natural owner places an `allow` marker right before its declaration.
The reason states why it does not belong in a type's `impl`.

```rust
// omnius-lint:allow(free-fn) surface per-OS system calls as the boundary of the cfg module
fn process_exists(pid: u32) -> bool { ... }
```

### 4.2 Unresolved responsibility placement

When a natural owner exists but a move that changes behavior belongs to another change, a `debt` marker is used.
The reason states the target type or the missing concept, and why it is not moved now.

```rust
// omnius-lint:debt(free-fn) separate the refactor to ArchiveExtractor from the behavior change
fn materialize(...) -> Result<MaterializedFile> { ... }
```

`debt` is not a permit; it is the debt of the responsibility placement that currently remains.
Do not add `debt` in a new change, and when an existing function is moved or deleted, remove the marker as well.
This increase and decrease is confirmed in the PR diff review.

### 4.3 Checking markers

The marker reason is mandatory.
An unmarked free function, a malformed marker, an empty reason, or a marker without a corresponding function fails `cargo make lint-style`.

The checker displays `debt` but does not fail on `debt` alone, so the conventions can be introduced while keeping existing behavior.

unit structs, related functions without self, file concept boundaries, dependency lifetimes, and error conversion require semantic judgment, so they are confirmed by review.

The checker implementation lives in core-rs's `entrypoints/lint-style`.

## 5. Use declarations

### 5.1 Groups and order

Module-level `use` and `pub use` declarations are grouped by the root of their path and ordered as follows.
Put exactly one blank line between groups and no blank line inside a group.

| Order | Group | Paths |
| --- | --- | --- |
| 1 | standard library | `std`, `core`, `alloc` |
| 2 | third-party crates | crates that are not workspace members or local modules |
| 3 | workspace crates | packages of the workspace members in the root `Cargo.toml` |
| 4 | crate | `crate` and modules declared with `mod` in the same module |
| 5 | self | `self` |
| 6 | super | `super` |

Every maximal run of `use` items separated by other items is checked on its own.
Blank lines, attributes, and comments do not split a run.
`use` items inside function bodies are not checked.

The checker reports an error when groups are out of order, when a group boundary does not have exactly one blank line, when a blank line splits a group, or when one `use` item mixes multiple groups.

A bare path is treated as crate-local only when the same module declares it with `mod`.
Bare paths to other local items, such as enums, are classified as third-party crates.

### 5.2 Checking use declarations

`cargo make lint-style` checks the use declaration groups of module scope, including inline modules, test modules, and integration tests.
It reads the `members` and `exclude` entries of the workspace from the root `Cargo.toml` to build the workspace crate group.

## 6. Re-exports

### 6.1 One path per item

Each item has one path that code outside its module uses.
A second path lets the same type be imported in two ways, and hides which feature owns it.

A re-export moves an item up one level, from a private child module to its direct parent.
It hides how the parent is split into files.

```rust
// listing.rs
mod scope;

pub use scope::*;
```

A module that groups features declares them as public modules and does not re-export their contents.

```rust
// shape to avoid
mod listing;
pub use listing::*;

// shape with one path per item, such as service::listing::Scope
pub mod listing;
```

Do not forward an item through several modules, and do not re-export the contents of a module that is itself visible.

### 6.2 Exceptions

The following may give an item a second path.

- `Error`, `ErrorKind`, and `Result` at the crate root and in the crate's prelude
- the items of a private layer that appear in the crate's public API, re-exported from a public module

The second kind lists each name instead of using a glob, so that a new item in the private layer does not become public unnoticed.
Code inside the crate uses the path of the private layer.

A prelude does not re-export the crate's other types.
It may re-export items of external crates that most modules use, such as locks and logging macros.

### 6.3 Visibility

In a module that is visible outside the crate, a glob re-export publishes every `pub` item of the child module.
There, declare a type, trait, function, or constant `pub(crate)` when neither another crate nor the signature of a public item uses it.

### 6.4 Where this applies

This chapter applies to new code and to modules whose re-exports a change touches.
Existing re-exports elsewhere do not need to change at once.
The checker does not cover it, so it is confirmed by review.

## 7. SQL and repo types

### 7.1 SQL runs in `*Repo` types

Only a type whose name ends in `Repo` runs SQL and begins transactions.
To know what a feature reads and writes in the database, reading its repo is enough, and the rest of the feature can be read without SQL.

A repo owns the following.

- the SQL and the order of its bound values
- transactions, each begun and finished within one method of the repo
- the migrations of its tables
- the conversion between rows and the types that the repo takes and returns

```rust
// shape to avoid
impl ThumbnailCache {
    async fn contains(&self, key: &ThumbnailKey) -> Result<bool> {
        Ok(sqlx::query("SELECT 1 FROM entries WHERE key = ?").bind(key.hex()).fetch_optional(&self.db).await?.is_some())
    }
}

// shape with the SQL in a repo
impl ThumbnailCache {
    async fn contains(&self, key: &ThumbnailKey) -> Result<bool> {
        self.repo.contains(key).await
    }
}
```

Place a repo in a `repo` module under the module of the type that uses it, and keep it out of the crate's public API unless another crate needs it.
Do not create a repo that only forwards to another repo.

### 7.2 What a repo shows to its callers

The methods that a repo offers to other types speak in the terms of the feature, not of the database.
They do not take or return connections, transactions, rows, or other `sqlx` types, and a value with a special meaning in a column, such as an empty string for "not finished", is converted to a type inside the repo.
The constructor is the exception and may take a pool.

When several writes must succeed or fail together, give the repo one method that does all of them instead of passing a transaction to the caller.

### 7.3 Decisions in a repo

A decision that must be atomic with a read or a write, such as replacing a row only when the new one is newer, belongs in the repo, inside the transaction.
Other decisions, such as what to evict, when to retry, or how to merge several results, belong to the caller.

### 7.4 What may use `sqlx` outside a repo

The following do not run SQL and may stay outside a repo.

- opening a connection pool at startup and handing it to a constructor
- converting `sqlx::Error` to the crate's error
- implementing `sqlx` traits for the type of a value or a row, such as `FromRow`
- adding a condition that several repos share, such as a range of paths, to a statement that a repo builds and runs

### 7.5 Markers for SQL outside a repo

SQL that cannot be in a repo has a marker with a reason right before the function, or before the `impl` block when the marker is for all of its functions.

```rust
// omnius-lint:allow(sql) applies the migrations that each repo passes
impl SqliteMigrator { ... }

// omnius-lint:debt(sql) move to OwnerRepo together with the split of the entrypoint
async fn owner(&self) -> Result<Option<Owner>> { ... }
```

`allow` is for code that serves every repo and has no tables of a feature.
`debt` is for existing code that has not been moved yet. Do not add it in a new change.

### 7.6 Checking SQL

`cargo make lint-style` fails on `sqlx::query*`, `sqlx::raw_sql`, and `sqlx::QueryBuilder` in production code outside the `impl` blocks of `*Repo` types, whether they are named by path or imported.
Test code may run SQL to prepare or inspect stored data.

The checker reads names and does not resolve types.
Review confirms what it cannot see.

- a transaction begun outside a repo
- SQL that runs through another database crate
- the types in the methods of a repo, and the division of decisions in 7.3

## 8. Check commands

Run the following commands in the workspace root, which is the directory that has `lint-style.toml`.

```sh
cargo make lint-style
cargo make lint
```

`cargo make lint-style` checks the free function markers of this document, the test hooks of [testing.md](./testing.md), the use declaration groups in chapter 5, and the SQL in chapter 7.
`cargo make lint` runs rustfmt, clippy, and `lint-style`, and CI uses the same command.
