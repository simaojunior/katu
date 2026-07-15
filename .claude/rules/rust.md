---
description: Rust patterns, idioms, and anti-patterns
globs: ["crates/**/*.rs"]
alwaysApply: false
---

# Rust Patterns

## Ownership & Borrowing

- **Prefer borrowing over cloning** — `.clone()` to silence the borrow checker is an anti-pattern
- **Default to immutability** — only `mut` when mutation is required
- **Confine `&mut` borrows** to the smallest scope possible
- **Use `Rc`/`Arc`** only when shared ownership is genuinely needed

## Error Handling

- **No `unwrap()` in production code** — use `?`, `if let`, `match`, or combinators
- **`expect("reason")`** only when you can prove the value is always `Some`/`Ok`
- **Specific error enums per module** — `ConfigError`, `ProtocolError`
- **`Display` and `Error` impls** on all error types (katu uses `thiserror` for this)
- **`From` for error conversion** at module boundaries
- **`TryFrom` instead of `From`** when conversions can fail

## Pattern Matching

- **Exhaustive match on own enums** — no wildcard `_ =>` catch-all
- **`if let`** for single-variant matching
- **`match`** for multi-variant dispatch

## Naming (Rust API Guidelines)

- **Getters:** `fn name()` not `fn get_name()`
- **Conversions:** `as_` (free view), `to_` (may allocate), `into_` (consumes self)
- **Casing:** types `UpperCamelCase`, functions/variables `snake_case`, constants `SCREAMING_SNAKE_CASE`
- **Descriptive variable names** — no single-letter vars except iterators
- **Domain-driven naming** — types over primitives (`Session`, `Pane`, `PopupKind`, `KeyBinding`)

## Comments

- Comment non-obvious logic, gotchas, and terminal/TUI quirks
- Don't comment self-documenting functions
- Explain WHY, not WHAT
- Extract magic expressions into named functions or variables

## Architecture

- Thin CLI (`main.rs` + `cli.rs` dispatch); logic lives in dedicated modules (`client/`, `server/`, `http/`, and `katu-core` for shared types)
- Separation of concerns: client renders and forwards input, server owns session/PTY state, `katu-core` owns config/protocol/keys — no HTTP or UI deps in `katu-core`
- Functions decomposed if not understandable at a glance
- Modules <300 lines — extract submodules when growing (applies to new and refactored code; legacy files like `server/session.rs` predate this rule and shrink opportunistically, not in drive-by rewrites)

## Anti-Patterns

- `.clone()` to work around borrow checker
- `unwrap()` in production code
- Wildcard `_ =>` on own enums
- Boolean parameters — use enums for self-documenting call sites
- God modules >300 lines
- Magic numbers without named constants
- Defensive guards on internal code
- Commenting obvious code
