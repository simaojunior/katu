# Katu Manual

Complete reference for katu's commands, keybindings, and configuration.

## Commands

Running `katu` with no command attaches to the most recently used session,
creating `main` if none exists.

**First run:** if no `katu.toml` exists yet, that first bare `katu` (or
`katu join` with no name) writes one to the default path with well-defined
defaults, prints three brief lines confirming it, and attaches into the
new `main` session — no setup wizard, no tutorial. Anything else (a
config already exists, a non-interactive invocation, an already-nested
session) behaves exactly as described below with no extra output.
`katu --help`/`-h` prints a short command map rather than the full
generated help shown below; `katu <command> --help` (e.g. `katu start
--help`) is unaffected.

| Command | What it does |
| --- | --- |
| `katu` | Attach to the last session, or create `main` |
| `katu start [NAME]` | Create a session and attach (`--detached` to create in the background) |
| `katu join [NAME]` | Attach to an existing session (alias: `attach`) |
| `katu list` | List sessions with activity and AI context state (alias: `ls`) |
| `katu stop [NAME]` | Kill one session (name optional when only one runs) |
| `katu stop --all` | Kill the server and every session |
| `katu split` | Split the current pane side by side (`--horizontal` for stacked) |
| `katu window new` | Open a new window in the current session |
| `katu ai` | Launch the AI command: a floating popup inside a session (`--window` for a full window), or a dedicated `ai-<dir>` session outside |
| `katu http` | Open the HTTP request tool: a floating popup inside a session (`--window` for a full window), the TUI right in your terminal outside |
| `katu agents` | List AI agents running inside katu, most urgent first |
| `katu agents --pick` | Choose an agent with fzf and jump to its pane |
| `katu capture [--pane N]` | Print a pane's visible contents, e.g. `katu capture \| claude "explain this"` |
| `katu reload` | Re-read `katu.toml` into the running server without restarting any session |
| `katu resurrect` | Recreate sessions saved at the last clean shutdown (starts the server if needed) |
| `katu completions <shell>` | Print a completion script for bash/zsh/fish/elvish/PowerShell |

`split`, `window new`, `ai` (inside form), and `capture` (without
`--session`) act on the session you are attached to via `$KATU_SESSION`.

## Persistence

`katu stop --all`, or a server shutdown via SIGTERM, writes every running
session's windows and splits — with each pane's working directory — to
`~/.katu/sessions.json` before the daemon exits. Run `katu resurrect`
afterward to recreate them: same windows, same splits, same directories,
fresh shells (no scrollback, popup, or zoom state is kept — v1 is
deliberately minimal). Sessions already running under a saved name are
skipped and reported, so running it again is always safe. Only a *clean*
shutdown saves anything; a crash isn't covered. AI context needs no extra
handling — context files are keyed by session name alone, so a resurrected
session reconnects to its existing `$KATU_AI_CONTEXT` automatically.

A window that was running the AI command (`katu ai --window`/`prefix + a`
in window form) is restored as an agent window again, not downgraded to a
plain shell. If `[ai] resume_flag` is set (e.g. `"--continue"` for Claude
Code), it's appended so the agent resumes its actual conversation for the
pane's restored directory instead of starting fresh — off by default,
since an unrecognized flag could stop an arbitrary configured `[ai]
command` from starting at all.

## Popups

A popup is a floating pane drawn over the current window, tmux
`display-popup` style, centered at 80% of the screen. While it is open it
receives all input.

- `alt` `p` summons a **scratch shell** popup.
- `alt` `a` (or `katu ai`) summons the **AI popup** running
  `[ai] command`.
- `alt` `u` opens the **agent picker**: a native, client-drawn popup (the
  same style as the session switcher, no external tools) listing every
  agent across all sessions, with a **live preview** of the highlighted
  agent's output below the list. Type to filter by name, session, or
  directory; Enter jumps to the chosen agent's pane. (`katu agents --pick`
  from a shell still uses `fzf`.)
- `alt` `r` (or `katu http`) summons the **HTTP request tool** (see
  [HTTP requests](#http-requests)).
- Pressing the same toggle again **hides** the popup — its process keeps
  running, its screen is preserved, and the toggle brings it back.
- The popup closes for real when its process exits, or with `alt` `q`
  while it is open.
- The shell, AI, and http popups are **independent** (each keeps its own
  process and screen); one shows at a time, and the toggles switch
  between them.
- Opening the picker over another popup remembers it: when the picker
  closes, the covered popup comes back — so `alt` `u` over your AI popup
  never loses it.
- A hidden AI popup still shows its robot status marker on the right of
  the status line, so a waiting agent is never invisible.
- `katu agents` lists popup agents with the location `session:popup`, and
  the picker jump summons them.

## HTTP requests

`katu http` opens a mini request tool for testing API endpoints — inside
a session as a floating popup (`alt` `r`), as a full window with
`katu http --window`, or straight in your terminal outside a session.
Hiding the popup keeps the process alive, so a half-built request
survives the toggle. Everything it writes lives under `~/.katu/http/`
(directories 0700, files 0600 — headers and bodies can carry secrets).

Keys, top block (the request):

| Keys | Action |
| --- | --- |
| `j` / `k` | Move between fields (method, url, headers, body) |
| `space` / `l` / `h` | Cycle the method forward/back (when focused) |
| `i` / `Enter` | Edit the focused field inline; `Esc` cancels, `Enter` commits |
| `a` / `d` | Add / delete a header (edited as one `name: value` line) |
| `b` | Edit the body in `$VISUAL`/`$EDITOR` (bodies send for POST/PUT/PATCH) |
| `s` | Send; a spinner shows progress and `Esc` cancels |

Keys, response block:

| Keys | Action |
| --- | --- |
| `Tab` | Jump between the request block and the response |
| `j`/`k`, `ctrl+d`/`ctrl+u`, `g`/`G`, `PgUp`/`PgDn` | Scroll the response |
| `H` | Flip between the body and the response headers |

JSON responses pretty-print with syntax hints, keeping the server's field
order; other text shows as-is; binary shows a hex head. Bodies cap at
2 MiB with a truncation marker. A 4xx/5xx is shown as a normal response —
this is a testing tool, a 500 is a result.

Overlays (filterable pickers, same idiom as the session switcher — type
to filter, arrows or `ctrl+p`/`ctrl+n`, `Enter`, `Esc`):

| Keys | Overlay |
| --- | --- |
| `h` | **History** — every send, newest first; `Enter` loads it back into the builder |
| `c` | **Collections** — saved requests; `Enter` loads one |
| `e` | **Environments** — switch the active `{{var}}` environment (remembered across runs) |
| `S` | **Save** — name the current request and append it to `~/.katu/http/collections/saved.toml` |

Variables use `{{name}}` in the URL, header values, and body, resolved at
send time against the active environment. A send with unresolved
variables stays local and names every missing variable. The builder,
history, and collections always hold the raw templates — resolved values
never reach the screen or the disk.

Environments come from two files, merged with the project winning per
key:

```toml
# ~/.katu/http/environments.toml — global, private
[env.local]
base_url = "http://localhost:8000"
token = "dev-token"

# .katu/http.toml — per project, committable; found from the cwd upward
[env.staging]
base_url = "https://staging.example.com"

# the project file may also ship requests:
[[request]]
name = "create user"
method = "POST"
url = "{{base_url}}/users"
body = '''
{"name": "ana"}
'''
[request.headers]
authorization = "Bearer {{token}}"
content-type = "application/json"
```

Keep real tokens in the global file (or reference them as `{{token}}`
from the committed one) — the per-project file is meant for the repo.

History is `~/.katu/http/history.jsonl`, one JSON entry per send with the
request template and the outcome (status, duration, or the error), capped
at `[http] history_limit` entries.

## Keybindings

Two kinds of bindings exist:

- **Alt chords** — press Alt and the key together, wezterm-style.
  Case matters: `alt + H` means Alt+Shift+h.
- **Prefix bindings** — press the prefix (`ctrl+space`), release, then the key.

### Defaults

| Keys | Action | Config key |
| --- | --- | --- |
| `alt` `\` | Split pane side by side | `split_vertical` |
| `alt` `-` | Split pane stacked | `split_horizontal` |
| `alt` `h` `j` `k` `l` | Focus the pane left/down/up/right | `pane_focus_*` |
| `alt` `H` `J` `K` `L` | Move the nearest divider left/down/up/right | `pane_resize_*` |
| `alt` `z` | Zoom the pane to the full window (toggle) | `pane_zoom` |
| `alt` `q` | Close the pane (kills its shell) | `pane_close` |
| `alt` `Q` | Close the window and all its panes | `window_close` |
| `alt` `n` | New window | `window_new` |
| `alt` `1`–`9` | Jump to window by tab number | — (fixed) |
| `alt` `y` | Enter copy mode (browse history, select, yank) | `scrollback` |
| `alt` `<` / `alt` `>` | Scroll the pane in front up / down; popups also take `alt` `k` / `alt` `j` | `scroll_up` / `scroll_down` |
| `alt` `p` | Toggle the scratch-shell popup | `popup` |
| `alt` `a` | Toggle the AI popup | `agent_popup` |
| `alt` `u` | Open the native agent picker | `agent_picker` |
| `alt` `r` | Toggle the HTTP request tool popup | `http_popup` |
| `alt` `s` | Open the session switcher | `session_switcher` |
| `prefix` `d` | Detach; the session keeps running | `detach` |
| `prefix` `n` / `p` | Next / previous window | `window_next` / `window_prev` |
| `prefix` `o` | Focus the next pane | `pane_focus_next` |
| `prefix` `=` / `-` | Grow / shrink the pane in its split | `pane_grow` / `pane_shrink` |
| `prefix` `1`–`9` | Jump to window by tab number | — (fixed) |

### Copy mode

`alt` `y` opens copy mode over the active pane's history (1000 lines): a
cursor you move, select from, and yank — no mouse needed. A `[copy n]`
badge shows the scrollback offset (`n`), becoming `[copy n selecting]`
once a selection is marked. While it is open, katu handles these keys
instead of the shell:

| Keys | Action |
| --- | --- |
| `↑` / `k` | Cursor up a line (pages the view once it reaches the top) |
| `↓` / `j` | Cursor down a line (pages the view once it reaches the bottom) |
| `←` / `h` | Cursor left a column |
| `→` / `l` | Cursor right a column |
| `PgUp` / `PgDn` | Page up / down |
| `g` / `G` | Jump to the oldest / newest line |
| `v` | Mark the selection anchor at the cursor (press again to cancel) |
| `y` | Yank the selection to the system clipboard and exit |
| `q`, `Esc` | Exit copy mode |

Any workspace command (split, window switch, …) also leaves copy mode.

Copy mode reaches **primary-screen** history. True full-screen apps on the
alternate screen (`vim`, `less`, `htop`) keep no terminal scrollback and
scroll their own viewport on the mouse wheel, so copy mode has nothing to
browse there; `alt` `<` / `alt` `>` scroll them by sending wheel events, but
only when the app has mouse tracking on, so a plain shell is unaffected and
keeps copy mode.

Claude Code is different: it renders inline on the primary screen and tracks
no mouse, so its transcript *is* in the pane's scrollback. Copy mode browses
it, and in the AI popup `alt` `k` / `alt` `j` (or `alt` `<` / `alt` `>`) page
through that output directly — vim-style, without entering copy mode first.

Yanking sends an [OSC 52](https://sunaku.github.io/tmux-yank-osc52.html)
clipboard-set escape sequence straight to your terminal — the same
mechanism tmux uses — so it needs a terminal that supports OSC 52
(ghostty, wezterm, kitty, alacritty, and foot all do) but nothing else: no
`xclip`/`wl-copy` to install, and it works the same locally or over SSH.

**Selection scope (v1):** a selection can span more than one screen —
keep paging with `k`/`j`/PgUp/PgDn to extend it — but only as far as the
anchor (the far end) stays representable on the currently visible screen.
vt100's screen model only ever exposes what's currently in view, so once
extending further would push the anchor off-screen, that direction simply
stops rather than losing track of the selection. Selecting across many
screens in one continuous drag isn't supported yet.

### Session switching

`alt` `y` is copy mode; `alt` `s` is a different thing entirely — it opens
a session switcher, a bordered popup the client draws itself (no external
picker binary, no dependency), letting you jump to any session, or create
one, without ever detaching to your shell:

| Keys | Action |
| --- | --- |
| Type | Filter sessions by name |
| `↑` / `ctrl+p` / `ctrl+k`, `↓` / `ctrl+n` / `ctrl+j` | Move the selection |
| `Enter` | Act on whatever's highlighted |
| `ctrl+u` | Clear the filter |
| `Esc` / `ctrl+c` | Cancel — you land back exactly where you were |

"Create a new session" is never an implicit fallback — it only ever shows
up as its own row, labeled `+ create "name"`, below any sessions your
query matches. Typing an existing session's exact name shows only that
session (attaching is unambiguous); typing something that partially
matches one *and* would be a valid new name shows both, so you always see
what Enter is about to do before you press it.

This is a client-local action: it runs inside the same client process that
is already bridging your terminal, not as a pane inside the session (unlike
the popups above) — which is exactly why it doesn't need a session pane or
an external binary the way the agent popups do. That distinction matters
for one thing: `katu join
<name>` or `katu start <name>` typed **inside** a session's shell cannot
attach directly — that shell's process is a child of the *server*, not of
the client holding your terminal, so there is no OS-level channel between
them for one to tell the other "switch now." Use `alt` `s` (or your
`session_switcher` binding) instead; the error message for the direct
attempt points here too.

### Rebinding

Every action takes either form: `"alt + <key>"` or `"prefix + <key>"`.

```toml
[bindings]
pane_zoom = "prefix + f"    # move zoom off Alt
split_vertical = "alt + v"  # or onto a different chord
```

Limits: one printable key per binding; `alt + [`, `alt + ]`, and `alt + O`
cannot be bound because terminals use those byte pairs for arrow keys and
escape sequences. The prefix itself takes `ctrl+<letter>` or `ctrl+space`.

## Configuration

Katu reads `~/.config/katu/katu.toml`. Every key is optional; the file may
be missing entirely. `$KATU_CONFIG` overrides the path.

The full file with every default:

```toml
[ui]
theme = "katu"          # katu | shugyo | craftzdog | minimal
status_bar = "auto"     # auto | visible | hidden

[ai]
context_directory = "~/.katu/ai-contexts/"
command = "claude"      # launched by `katu ai` and prefix + a
notify = true           # OSC 9 notification when an agent starts waiting on you
resume_flag = ""        # e.g. "--continue" to resume agent panes on `katu resurrect`

[http]
environment = ""        # {{var}} environment active on first launch ("" = none)
history_limit = 200     # sends kept in ~/.katu/http/history.jsonl (0 disables)
timeout_secs = 30       # whole-request timeout, connection included

[bindings]
prefix = "ctrl+space"
detach = "prefix + d"
split_vertical = "alt + \\"
split_horizontal = "alt + -"
window_new = "alt + n"
window_next = "prefix + n"
window_prev = "prefix + p"
window_close = "alt + Q"
pane_focus_left = "alt + h"
pane_focus_down = "alt + j"
pane_focus_up = "alt + k"
pane_focus_right = "alt + l"
pane_focus_next = "prefix + o"
pane_resize_left = "alt + H"
pane_resize_down = "alt + J"
pane_resize_up = "alt + K"
pane_resize_right = "alt + L"
pane_zoom = "alt + z"
pane_close = "alt + q"
pane_grow = "prefix + ="
pane_shrink = "prefix + -"
scrollback = "alt + y"
popup = "alt + p"
agent_popup = "alt + a"
agent_picker = "alt + u"
http_popup = "alt + r"
session_switcher = "alt + s"
scroll_up = "alt + <"
scroll_down = "alt + >"
```

Run `katu reload` to apply changes to a running server without killing any
session: status bar theme, visibility, and the AI command update
immediately on every attached session; keybindings apply the next time you
attach (the client reads `katu.toml` fresh on each `katu`/`katu join`, so
even without `reload` a detach-then-reattach picks up new bindings). A
malformed file is rejected with an error and the previous config keeps
running — `katu reload` can't take down a session with a typo. Only
`ai.context_directory` needs a fresh session to take effect, since it's
baked into a session's `$KATU_AI_CONTEXT` path at creation time.

### [ui] theme

- `katu` (default) — Katu's own brand palette (Jenipapo background, Palha
  text, Urucum accent, Mata/Ocre supporting colors — see [Why
  "Katu"](../README.md#why-katu)), laid out the same as `shugyo`: window
  tabs with a per-process Nerd Font icon and the pane's directory on the
  left; date, ticking clock, battery, and session name on the right.
  Needs a Nerd Font and a truecolor terminal.
- `shugyo` — an IBM Carbon dark bar, same layout as `katu`.
- `craftzdog` — a pixel-faithful clone of the classic Solarized-dark tmux
  statusline: `session:window.pane` and username in flat color blocks on
  the left, window tabs in the middle (the active tab gets a two-tone
  cream/yellow block, inactive tabs are plain dim text), hostname on the
  right. No icons and no separators between blocks — that's the source
  theme's actual look, not a missing feature. Needs truecolor only, no
  Nerd Font.
- `minimal` — a plain reverse-video bar that works on any terminal.

To define your own, name it under `[themes.<name>]` and select it with
`theme = "<name>"`. The built-in names above are reserved, so a
`[themes.katu]` is ignored and the built-in wins; an unknown `theme`
value falls back to `katu`.

### [themes.<name>]

A custom theme sets a small semantic palette as `#rrggbb` colors. Every
field is optional and inherits Katu's value when omitted, so a one-line
theme that only recolors the accent is valid. The colors drive both the
status bar and the `katu http` popup (whose focus is painted in `accent`).

```toml
[ui]
theme = "solarized"

[themes.solarized]
accent     = "#268bd2"   # active window, session block, http focus
foreground = "#839496"   # primary text
background = "#002b36"    # bar background
muted      = "#586e75"    # inactive tabs, separators, supporting text
attention  = "#b58900"    # date block and the "agent waiting" marker
# Optional per-state agent markers; each defaults to the role it echoes
# (waiting -> attention, busy -> accent, idle -> muted):
agent_waiting = "#b58900"
agent_busy    = "#dc322f"
agent_idle    = "#586e75"

[themes.nord]
accent = "#88c0d0"        # everything else inherited from katu
```

A malformed color (anything but `#rrggbb`) is a config error: the file is
rejected and the previously running configuration is kept, the same as
any other bad edit.

### [themes.<name>.statusline]

A custom theme may also compose its status bar from segments instead of
using the default tab-bar layout. List the segments for each side, and
toggle separators and Nerd Font icons:

```toml
[themes.solarized.statusline]
left       = ["identity", "tabs"]   # session:window.pane, then window tabs
right      = ["clock", "battery", "session"]
separators = true                    # the ▕ between tabs
icons      = false                   # drop every Nerd Font glyph (font-free)
```

Segments: `session` (name block), `tabs` (numbered window tabs with cwd,
process icon, and agent marker), `clock` (date and time), `battery`,
`host` (hostname), `username`, and `identity` (`session:window.pane`).
Any omitted field keeps its default, and omitting the whole block leaves
the theme on the default tab bar. With `icons = false` the bar needs no
Nerd Font. The built-in themes' layouts are fixed and unaffected.

### [ui] status_bar

- `auto` (default) — hidden with one window, shown from the second on.
- `visible` — always shown.
- `hidden` — never shown.

### [ai]

- `context_directory` — where per-session context files live. Each session
  exposes its file to every pane as `$KATU_AI_CONTEXT`; external AI CLIs
  read and write it. Files are created with mode 600.
- `command` — what `katu ai` and `prefix + a` launch. Arguments are
  allowed: `command = "claude --continue"`.
- `notify` (default `true`) — sends an OSC 9 terminal notification when an
  agent transitions to waiting for you. Needs a terminal that supports
  OSC 9 (iTerm2, wezterm, kitty, foot); unsupported terminals just ignore
  it, so this is safe to leave on.
- `resume_flag` (default `""`, off) — appended to `command` when `katu
  resurrect` restores an agent window/popup, e.g. `"--continue"` for
  Claude Code to resume the most recent conversation for the pane's
  restored directory. Left empty, restored agent panes start fresh — an
  unrecognized flag can stop an arbitrary configured AI command from
  starting at all, so this is opt-in rather than assumed.

### [http]

Settings for the HTTP request tool (see [HTTP requests](#http-requests)).
The tool reads them itself on launch; the server never needs them.

- `environment` (default `""`, none) — the `{{var}}` environment active
  on first launch. Once you switch with `e`, the choice is remembered in
  `~/.katu/http/state.toml` and wins over this key.
- `history_limit` (default `200`) — sends kept in
  `~/.katu/http/history.jsonl`; `0` disables history entirely.
- `timeout_secs` (default `30`) — whole-request timeout, connection
  included.

## Status line anatomy (katu / shugyo)

```
  1  tab.lua ▕  2  katu 󰚩 ▕            Sat 14:32:07   󰂀 76%  󰍹 backend-api
  │  │  │           │
  │  │  │           └─ AI agent marker: yellow = waiting for you,
  │  │  │              red = busy, green = idle
  │  │  └─ working directory of the window's active pane
  │  └─ foreground process icon (nvim, cargo, docker, …)
  └─ window tab number (bright = active, `Z` appears when zoomed)
```

The right side shows the date and clock (updates every second), battery
(omitted on machines without one), and the session name.

## AI integration

- `$KATU_SESSION` — the session name, set in every pane.
- `$KATU_AI_CONTEXT` — the session's private context file, set in every
  pane. Switching sessions switches the file, so assistants never leak
  context between projects.
- `katu capture | <ai> "…"` — pipe a pane's screen to any CLI.
- `katu agents` needs the AI CLI to support `agents --json`
  (Claude Code ≥ 2.1.139); `--pick` also needs `fzf`.
- The status line's agent markers refresh every 5 seconds.
- An agent transitioning to waiting also sends a terminal notification
  (`[ai] notify`, on by default) regardless of which window you're
  looking at or whether the status bar itself is visible.

## Environment variables

| Variable | Direction | Meaning |
| --- | --- | --- |
| `KATU_CONFIG` | read | Config file path override |
| `KATU_LOG` | read | Server log filter (`error`, `info`, `debug`, `trace`) |
| `KATU_SESSION` | set | Session name, inside every pane |
| `KATU_AI_CONTEXT` | set | Session's AI context file, inside every pane |

Panes get `TERM=screen-256color`, matching what katu's grid emulates.

## Files

Everything katu writes is restricted to your user (dirs 700, files 600).

| Path | Purpose |
| --- | --- |
| `$XDG_RUNTIME_DIR/katu/katu.sock` | Client↔server socket |
| `~/.katu/server.log` | Server log |
| `~/.katu/ai-contexts/<session>.json` | Per-session AI context |
| `~/.katu/sessions.json` | Session snapshot, written on clean shutdown; read by `katu resurrect` |
| `~/.katu/http/environments.toml` | Global `{{var}}` environments for `katu http` |
| `~/.katu/http/history.jsonl` | `katu http` request history (template requests + outcomes) |
| `~/.katu/http/collections/*.toml` | Saved requests (`S` writes to `saved.toml`) |
| `~/.katu/http/state.toml` | Remembered active environment |
| `.katu/http.toml` | Per-project environments and requests, found from the cwd upward — committable |
| `~/.config/katu/katu.toml` | Configuration |

## Troubleshooting

- **`ctrl+space` does nothing** — your desktop environment or input
  method probably grabs it (common on GNOME). Rebind: `prefix = "ctrl+a"`.
- **Icons render as boxes** — the terminal font is not a Nerd Font. Use
  one, or set `theme = "minimal"`.
- **Alt chords type letters instead** — the terminal must send Alt as an
  ESC prefix (ghostty, wezterm, kitty, alacritty, and foot all do by
  default; in some terminals it is an option called "Alt sends Escape").
- **Config edits don't apply** — run `katu reload` (or detach and
  reattach, for keybindings). If `reload` errors, your `katu.toml` has a
  mistake; the message names the line.
- **Changes don't apply after upgrading the katu binary itself** — the
  daemon keeps running the old code until restarted: `katu stop --all`,
  then start again.
- **A full-screen app looks garbled** — press `ctrl+l` in that pane to
  repaint; please report what caused it.
- **`katu join <name>` says nested sessions aren't supported** — you're
  running it from inside a session's shell, which has no way to reach
  the client bridging your terminal directly. Use `alt` `s` instead.
- **Copy mode's `y` doesn't paste anywhere** — your terminal doesn't
  support OSC 52 clipboard sequences (ghostty, wezterm, kitty, alacritty,
  and foot do; check your terminal's docs otherwise), or a terminal
  multiplexer/SSH hop between you and it is swallowing the escape
  sequence.
- **Where are errors logged?** — `~/.katu/server.log`; run with
  `KATU_LOG=debug` for detail.
- **Image previews (yazi, ranger, lf, …) show a black box instead of the
  image** — panes are rendered through katu's own plain-text `vt100` grid,
  which has no way to relay Kitty/iTerm/Sixel graphics protocols; whatever
  bytes those tools send for an image are silently absorbed and never
  reach your real terminal. Katu clears terminal-identity environment
  variables (`GHOSTTY_RESOURCES_DIR`, `KITTY_WINDOW_ID`, `WEZTERM_PANE`,
  etc.) from every pane so image-aware programs correctly detect no
  graphics support and fall back to their own plain-text preview instead
  — if you still see a black box, the program in question may be
  detecting image support some other way (a runtime protocol probe rather
  than an environment variable); please report it. True inline image
  rendering isn't supported.
