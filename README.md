# Katu

A minimalist terminal multiplexer with first-class AI context.

Katu replaces cryptic multiplexer flags with semantic verbs: `start`, `join`, `list`, `stop`. Sessions survive disconnects. Each session exposes its own AI context file through `KATU_AI_CONTEXT`, so your AI assistant switches context when you switch sessions — without Katu ever talking to an AI API itself.

> **Status:** early development. Sessions, attach/detach, pane splits, windows, capture, and AI context injection work. See [PRD.md](PRD.md) for the full product vision.

## Quick start

```sh
katu                     # attach to the last session, or create "main"
katu start api           # create and attach to session "api"
katu join api            # attach to an existing session
katu list                # show all sessions
katu split               # split the current pane side by side
katu split --horizontal  # split the current pane top/bottom
katu window new          # open a new window (tab)
katu stop api            # kill one session
katu stop --all          # kill the server and every session
```

Detach with `ctrl+space` then `d`. The shell keeps running in the background.

## Keybindings

Every action is the prefix (`ctrl+space` by default) followed by one key:

| Keys         | Action                                  |
| ------------ | --------------------------------------- |
| `prefix` `d` | Detach (session keeps running)          |
| `prefix` `v` | Split pane, vertical divider (side by side) |
| `prefix` `h` | Split pane, horizontal divider (stacked) |
| `prefix` `o` | Focus next pane                         |
| `prefix` `z` | Zoom: toggle the pane to full window (`*Z` in the status line) |
| `prefix` `=` / `-` | Grow / shrink the pane inside its split |
| `prefix` `[` | Scrollback view (see below)             |
| `prefix` `c` | New window                              |
| `prefix` `n` | Next window                             |
| `prefix` `p` | Previous window                         |
| `prefix` `1`–`9` | Jump to window by tab number        |

A pane closes when its shell exits; the sibling pane takes over the space.

## Status line

The default `shugyo` theme is a wezterm-style bar (IBM Carbon dark): window tabs on the left with a per-process Nerd Font icon and the pane's directory, and date, clock, battery, and session name on the right, refreshed every second. It expects a Nerd Font and a truecolor terminal; set `theme = "minimal"` for a plain reverse-video bar that works anywhere.

By default the bar appears only when you have more than one window (`status_bar = "auto"`).

### Scrollback

`prefix` `[` opens the pane's history (1000 lines). While the `[scroll n]` badge is showing:

| Keys | Action |
| --- | --- |
| `↑` / `k`, `↓` / `j` | Line up / down |
| `PgUp` / `PgDn` | Page up / down |
| `g` | Jump to the oldest line |
| `q`, `Esc`, `G`, or scrolling to the bottom | Back to live view |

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
theme = "shugyo"         # shugyo (icons + truecolor) | minimal
status_bar = "auto"      # auto | visible | hidden

[ai]
context_directory = "~/.katu/ai-contexts/"

[bindings]
prefix = "ctrl+space"
detach = "prefix + d"
split_vertical = "prefix + v"
split_horizontal = "prefix + h"
window_new = "prefix + c"
window_next = "prefix + n"
window_prev = "prefix + p"
pane_focus_next = "prefix + o"
pane_zoom = "prefix + z"
pane_grow = "prefix + ="
pane_shrink = "prefix + -"
scrollback = "prefix + ["
```

## Architecture

Katu is one binary with two roles:

- **Server** — a background daemon that owns the PTYs, keeps sessions alive across disconnects, and exits when the last session ends. It starts automatically on first use. Each session runs as an actor task holding a vt100 grid per pane, so reattaching repaints the exact screen and panes compose into one view.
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

- v0.4 — copy mode (select and yank from scrollback), mouse support
- Later — remote session sharing, cloud sync (PRD §6)

## License

MIT
