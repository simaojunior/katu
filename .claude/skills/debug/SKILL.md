---
name: debug
description: Rust debugging workflow and tools for katu. Use when: debug, debugging, inspect, trace, why is this failing, what's wrong, investigate, diagnose, not working.
---

# Debug - Rust Debugging Workflow

## Quick Reference

### Print Debugging

```rust
// dbg! macro - prints file, line, expression, and value
let result = dbg!(some_expression);

// In pipelines
let value = input
    .parse()
    .map(|v| dbg!(v))
    .unwrap_or_default();

// Multiple values
dbg!(config.ui.theme, popup.visible, rect);

// eprintln! for labeled output
eprintln!("after render: {:?}", buf.len());
eprintln!("bindings={:?}, key={:?}", bindings, key);
```

**Careful in the TUI/server**: stdout/stderr of the attached client IS the UI —
`dbg!` output corrupts the screen. For the client, debug into a file; for the
server, use `tracing` (already wired to `~/.katu/server.log`):

```rust
tracing::debug!(?rect, ?kind, "toggling popup");
// then: RUST_LOG=debug katu ... and tail ~/.katu/server.log
```

### Targeted Test Runs

```bash
# Single module tests
cargo test -p katu-core config::tests

# Single test by name
cargo test -p katu-core config::tests::defaults

# With output (see println!/dbg! output)
cargo test --workspace -- --nocapture

# With backtrace on panic
RUST_BACKTRACE=1 cargo test --workspace

# Full backtrace
RUST_BACKTRACE=full cargo test --workspace
```

### Cargo Check (fast feedback)

```bash
# Type-check without building
cargo check --workspace

# Lint check
cargo clippy --workspace --all-targets -- -D warnings
```

## Client / TUI Debugging

```rust
// What bytes did we actually emit? Assert on the buffer, not the screen
dbg!(String::from_utf8_lossy(&buf));

// Terminal geometry surprises
dbg!(crossterm::terminal::size());

// Key events as crossterm sees them (raw mode!)
dbg!(&event);
```

- Reproduce at multiple terminal sizes — width bugs hide in wide terminals
  (the onboarding logo wrap bug was only visible below ~44 columns).
- Piped vs interactive: `katu list | cat` must not contain ANSI garbage.

## Server / Session Debugging

```rust
// Session actor state
tracing::debug!(?self.popups, active = ?self.active, "command dispatch");

// PTY output pipeline
tracing::trace!(bytes = data.len(), pane = ?id, "pty read");
```

```bash
# Server log (tracing output)
tail -f ~/.katu/server.log

# Live protocol poke: what does the server think exists?
katu list
katu capture --pane 1

# Clean slate when state is suspect (kills real sessions!)
katu stop --all
```

## Common Issues

| Symptom | Check | Likely Cause |
|---------|-------|-------------|
| Garbled screen after TUI exits | raw-mode/alt-screen guard | Early return skipped the Drop guard |
| Binding does nothing | `katu.toml` vs defaults | Config file overrides the default binding; check `KeyMap::from_bindings` |
| Config edit has no effect | `ls -la ~/.config/katu/katu.toml` | Home-manager symlink recreated on rebuild; or forgot `katu reload` |
| Onboarding/first-run not showing | which binary runs? | Nix flake pin behind the repo (`nix flake lock --update-input katu`) |
| Popup lost its process | `katu list` + server log | Pane died; PaneExited reaped it |
| Wrong colors in a theme | `dbg!` the emitted SGR bytes | Truecolor sequence malformed or palette constant wrong |
| Text wraps mid-glyph | terminal width vs drawn width | Drawing wider than `terminal_size()` columns |
| Test passes but shouldn't | Check assertion | Testing the wrong thing |
| Clippy warning | `cargo clippy` | Usually a real issue, fix it |
| Borrow checker error | Scope of borrows | Restructure to drop borrows earlier |

## Rules

- **Never commit debug code** - no `dbg!`, `eprintln!`, or `println!` in committed code (`tracing` calls at debug/trace level are fine — that's the observability layer)
- **Remove after use** - clean up all debug instrumentation before moving on
- **Use `dbg!`** over `println!` - it shows file, line, and expression name
- **Use `--nocapture`** - tests swallow stdout by default
- **Prefer `RUST_BACKTRACE=1`** - when investigating panics
