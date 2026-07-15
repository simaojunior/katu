---
description: Testing conventions for Rust (katu workspace)
globs: ["crates/**/*.rs"]
alwaysApply: false
---

# Testing Conventions

## Running Tests

```bash
# all tests (both crates)
cargo test --workspace

# one crate
cargo test -p katu
cargo test -p katu-core

# single module
cargo test -p katu-core config::tests
cargo test -p katu http::vars::tests

# single test
cargo test -p katu-core config::tests::defaults

# lint (CI gate)
cargo clippy --workspace --all-targets -- -D warnings
```

Note: builds need the nix devshell — `direnv allow` once, or prefix commands
with `nix develop --command`.

## TDD Cycle

1. **RED** — Write the test asserting correct behavior, run it, confirm it fails
2. **GREEN** — Write minimum code to make it pass
3. **REFACTOR** — Clean up while staying green
4. Repeat

### Tests drive code, never the reverse

- The test defines what correct behavior is — **never change a test to match a wrong implementation**
- If the implementation returns the wrong value but the test expects the right one, fix the implementation
- Every match arm, every error variant must have a test that fails without it

## Conventions

- Write tests BEFORE or alongside implementation, never after
- Test public API only — never test private functions
- One assertion focus per test (multiple asserts OK if one logical thing)
- Descriptive test names: `parses_prd_example` not `test_config_1`
- `assert_eq!` / `assert_ne!` over bare `assert!` — they print both values on failure
- Return `Result` from tests to use `?` instead of `unwrap()`
- Unit tests in each module with `#[cfg(test)] mod tests` (katu's convention — no `tests/` directory today)
- Std assertions only — no external assertion crates
- Temp files/dirs: `std::env::temp_dir().join(format!("katu-test-{}", std::process::id()))`, cleaned up at test end
- TUI rendering is tested by asserting substrings in the emitted ANSI byte buffer (see `client/switcher.rs` and `client/onboarding.rs` tests)
- Serde types get round-trip tests (see `protocol.rs`)

## Edge Cases to Test

### Client / TUI

- Empty input and empty lists (no sessions, no headers, no history)
- Cursor/selection at boundaries (start, end, single item)
- Unicode and multi-byte sequences in user input and rendered output
- Terminal too narrow/short — degrade gracefully, never wrap mid-glyph
- Resize mid-interaction
- Non-interactive invocation (piped stdout) — no ANSI garbage in scripts

### Server / core

- Malformed `katu.toml` — reject with error, keep previous config running
- Missing optional config fields — defaults apply (`#[serde(default)]`)
- Unknown/renamed serde fields — forward compatibility (`#[serde(default)]` on new fields)
- Pane/process death during an operation
- Detach/reattach preserving state
- File permission requirements: dirs 0700, files 0600 (PRD §5.3)
