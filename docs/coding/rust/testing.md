# Rust Testing Conventions

## 1. Role of this document

This document defines what to test, how to write tests, and how production code stays free of code that exists only for tests.
It applies to the same repositories and paths as [structure.md](./structure.md).

Tests cost reading and maintenance like any other code.
A test can earn that cost only if it fails when a behavior someone relies on breaks, and stays green when only the implementation changes.
Section 2.3 says for which behaviors the cost is worth paying.

## 2. What to test

### 2.1 Test the behavior visible from outside the module

Test what a caller of the module can observe: return values, errors, stored data, and messages sent.
Do not assert how often an internal function ran, or the state of private fields along the way.

Test each behavior once, at the lowest layer that can show it.
A higher layer tests only what it adds, such as routing, authorization, or the mapping of errors, and does not repeat the cases of the layer below.

### 2.2 Internal state and failures

A test may look at internal state or cause a failure on purpose only when it protects one of the following.

- data that must not be lost or corrupted
- concurrency, such as races, cancellation, and shutdown
- compatibility of stored data or of a wire format

State the reason in a comment on the test.
Chapter 3 still applies: the test causes the failure from outside the production code.

### 2.3 Which behaviors deserve a test

Prefer fewer tests, even when a check is lost.
When a breakage is noticed at once and is easy to fix, a test for it does not earn its cost, even if no other test checks the behavior.

Add or keep a test only when it guards one of the following.

- data that must not be lost or corrupted, concurrency, or compatibility of stored data or of a wire format
- authentication, and what a user is allowed to see
- the main success and a representative failure of a feature
- a bug that happened before
- a breakage that is hard to notice, such as a condition that is silently ignored, a result that is wrongly empty or unchanged, or work that silently becomes slower

Keep one example when one is enough to notice the breakage.
When only internal state shows the breakage, 2.2 decides.

A behavior is covered by another test only if that test fails when the behavior breaks.
When it is not clear from the code, break the production code for a moment and run the test.

### 2.4 When to add, change, and delete tests

- Before adding a test, check that 2.3 lists what it guards.
- Then look for a test that covers the same behavior, and change it or add a row to its table.
- A bug fix adds one test that reproduces the bug. If changing an existing test reproduces it, do not add another.
- A change that alters or removes a behavior updates or deletes its tests in the same pull request.
- A pull request that deletes a test says which check is lost and why that is acceptable, or which test still makes the check.

## 3. No test hooks in production code

### 3.1 What counts as a hook

A hook is code that a test build adds to, or removes from, production code.
The following are hooks.

- fields and branches that inject a failure or a pause
- counters and other probes that only tests read
- constructors, methods, and types that only tests call
- a constant or a branch with another value under test
- the same through a feature, such as `test-support`

A hook makes the tested program differ from the shipped one, and it ties the tests to the implementation.

Only the following test code may stand next to production code.

- `#[cfg(test)] mod tests` and the declarations of shared test modules
- imports for them
- a fake: a test-only type that implements a trait that production code uses

### 3.2 How to test without a hook

Take the first of the following that works.

1. **Real state.** Put the file, the row, or the directory in place and run the production code. To test recovery from an interruption, store the state that the interruption leaves behind and open it.
2. **An existing boundary.** Pass a fake for a trait that the code already takes. To check that expensive work is not repeated, count the calls in the fake.
3. **A new boundary**, under the conditions of 3.3.
4. **No test.** Delete the test, and write in the pull request which behavior loses its test and why.

### 3.3 When to add a boundary

Add a trait for the sake of a test only when all of the following hold.

- The test is one that 2.2 allows.
- Neither real state nor an existing boundary can produce the condition.
- The trait stands for an operation of the OS, an external process, or the network, and its vocabulary is that of the operation. It has no `pause` or `fail`.

Do not add a boundary to interrupt a sequence of the repository's own steps.
Test the recovery from the state in between instead.

### 3.4 Markers for hooks that remain

A hook that cannot be removed yet has a `debt` marker with a reason right before its `cfg`.

```rust
// omnius-lint:debt(test-hook) replace with a fake of the output directory
#[cfg(test)]
rename_pause: Mutex<Option<Pause>>,
```

`debt(test-hook)` exists to introduce this rule into code that already has hooks.
Do not add it in a new change.
There is no `allow(test-hook)`, because a permanent exception would bring the hooks back.

## 4. How to write tests

### 4.1 One behavior per test

A test checks one behavior, and its name says which.
When only the input differs, loop over a table inside one test, and put the case in the assertion message.

```rust
#[test]
fn rejects_an_invalid_name() {
    for name in ["", "a/b", "."] {
        assert!(EntryName::parse(name).is_err(), "{name:?}");
    }
}
```

Name the test as a statement of the behavior, without a `test_` prefix or a `_test` suffix.
Write comments and assertion messages in English.

### 4.2 Fixtures

When the same setup appears for the third time in a module, move it to a fixture of that module.
Put a fixture in the shared `test_support` module only when several modules use it.
A fixture hides the setup that does not matter to the test, and leaves the values the test is about in the test.

### 4.3 Waiting

Do not wait for a fixed time and assume that the work is done.
Wait for the condition, or use a paused clock.
A time limit only detects a hang, so make it much longer than the work takes.

### 4.4 Ignored tests

`#[ignore]` states its reason: `#[ignore = "needs an AWS account"]`.

## 5. Where tests go

Unit tests go in one `mod tests` at the end of the file they test.
Do not create a `tests.rs` for them.

Only the following test code has its own file.

- integration tests under `tests/`, which run the binary or use the public API from outside the crate
- the shared `test_support` module

When the tests outgrow the code they test, first look for tests that repeat a behavior, and check whether the file holds more than one concept.
Do not move the tests out only to make the file shorter.

## 6. Checks

`cargo make lint-style` fails on a hook without a marker, and lists the hooks that have one.
It finds every `cfg`, `cfg_attr`, and `cfg!` that depends on `test`, or on a feature whose name has a word that starts with `test`, such as `test-support`.

Review confirms what the checker cannot see.

- a hook without a `cfg`, such as a method that only tests call
- whether production code uses the trait of a fake
- whether a new boundary meets 3.3
- chapters 2, 4, and 5
