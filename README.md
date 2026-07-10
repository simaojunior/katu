# Katu

A minimalist terminal multiplexer with first-class AI context.

Katu replaces cryptic multiplexer flags with semantic verbs: `start`, `join`, `list`, `stop`. Sessions survive disconnects. Each session exposes its own AI context file through `KATU_AI_CONTEXT`, so your AI assistant switches context when you switch sessions — without Katu ever talking to an AI API itself.

> **Status:** early development. Sessions, attach/detach, capture, and AI context injection work. Splits and multiple windows are planned for v0.2. See [PRD.md](PRD.md) for the full product vision.

## Quick start

```sh
katu                  # attach to the last session, or create "main"
katu start api        # create and attach to session "api"
katu join api         # attach to an existing session
katu list             # show all sessions
katu stop api         # kill one session
katu stop --all       # kill the server and every session
```

Detach with `ctrl+space` then `d`. The shell keeps running in the background.

## AI context

Every session gets a private context file:

```sh
$ katu join api
$ echo "$KATU_AI_CONTEXT"
/home/you/.katu/ai-contexts/api.json
```

External AI CLIs read and write that file; switching sessions switches the file. To hand your assistant the current terminal output:

```sh
katu capture | claude "explain this database lock error"
```

## Configuration

Optional TOML file at `~/.config/katu/katu.toml`:

```toml
[ui]
theme = "minimal"
status_bar = "hidden"

[ai]
context_directory = "~/.katu/ai-contexts/"

[bindings]
prefix = "ctrl+space"
```

## Architecture

Katu is one binary with two roles:

- **Server** — a background daemon that owns the PTYs, keeps sessions alive across disconnects, and exits when the last session ends. It starts automatically on first use.
- **Client** — a stateless process that connects over a Unix socket (mode 600) and bridges your terminal to a session.

Everything Katu writes (`~/.katu`, context files, the socket) is restricted to your user.

## Development

The repo ships a Nix flake with the full toolchain:

```sh
direnv allow    # or: nix develop
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

The workspace has two crates:

- `crates/katu-core` — config, IPC protocol, shared types
- `crates/katu` — the CLI, client, and server

## Roadmap

- v0.2 — pane splits (`katu split --vertical`), multiple windows, screen-state restore on attach
- v0.3 — status line themes, configurable bindings beyond the prefix
- Later — remote session sharing, cloud sync (PRD §6)

## License

MIT
