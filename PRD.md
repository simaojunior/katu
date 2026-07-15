# Product Requirements Document (PRD)

**Product Name:** Katu
**Document Version:** 1.4
**Status:** Living document — updated after each shipped milestone (see [Version History](#version-history))

> v1.2 was frozen the day development started and never described anything built since. v1.3 folded the shipped v0.2–v0.4 work (windows, panes, status themes, AI agent management, config reload) into the requirements instead of leaving them undocumented outside [docs/manual.md](docs/manual.md). v1.4 adds session switching. This is now the source of truth for *what katu does*; the manual stays the source of truth for *exact keybindings and config syntax*.

## 1. Executive Summary
**Katu** is a modern, minimalist terminal multiplexer designed to replace legacy tools like `tmux`. It eliminates cognitive overload by replacing cryptic flags with semantic verbs, offering a frictionless user experience. Drawing inspiration from Japanese principles like *Kanso* (simplicity), *Shugyō* (disciplined focus), and *Yaoki* (resilience), Katu acts as an invisible yet unbreakable backbone for asynchronous backend processes.

Crucially, Katu is built for the modern AI-assisted engineering workflow: it features native **AI Context Synchronization** and **AI Agent Management** through a strict Unix-philosophy approach, ensuring that your LLM assistant automatically switches its conversational context whenever you switch terminal sessions, and stays visible and reachable without ever leaving your current view — without bloating the core application.

The name itself is Tupi-Guarani: *katu* means "good," "proper," or "well made" — the bar the tool has to clear before it earns a permanent place in a terminal used all day, every day. Katu's own default look (the `katu` status line theme, §4.6) carries this into a small brand palette: Jenipapo (`#1A1C19`) and Palha (`#E5DFD3`) for a high-contrast, legible base; Urucum (`#C85A3C`) as the one accent, spent only on the active window and session — the same restraint a tiling window manager gives an active border; Mata (`#4A6B53`) and Ocre (`#D9A05B`) as support colors for everything else, so nothing competes with that accent.

## 2. Target Audience
* Backend and cloud software engineers who require robust, long-running terminal sessions for asynchronous processing and infrastructure management.
* Developers who heavily integrate AI assistants into their daily coding workflows and juggle multiple agents across projects.
* Tech enthusiasts who manage highly customized, aesthetically clean terminal environments and value declarative, reproducible dotfiles (e.g., NixOS configurations built with Home Manager).

## 3. Core Architecture & Philosophy
* **Unix Philosophy:** Katu does one thing perfectly—terminal multiplexing and state management. It delegates AI API communication to external CLIs, maintaining a lightweight core.
* **Semantic CLI:** Commands must read like natural language.
* **Aesthetic Minimalism:** The default UI must be distraction-free, prioritizing code visibility over heavy status bars. Where a status bar is wanted, its look is a first-class, swappable choice — not a hardcoded aesthetic.
* **Declarative Configuration:** Settings are managed via modern, readable TOML formats, and configuration changes should take effect without discarding running state.

---

## 4. Functional Requirements

### 4.1. Semantic Command Line Interface (CLI)
The CLI relies on a verb-based architecture to maximize intuition.

| Action | Katu Command | Description |
| :--- | :--- | :--- |
| **Start** | `katu start [name]` | Creates a new session. If `[name]` is omitted, creates a default session. |
| **Join** | `katu join [name]` | Attaches to an existing session. |
| **List** | `katu list` (or `ls`) | Displays a formatted list of active/inactive sessions. |
| **Stop** | `katu stop [name]` | Kills a specific session. |
| **Stop All** | `katu stop --all` | Kills the server and all background sessions. |
| **Split** | `katu split [--horizontal]` | Splits the current pane (side by side by default). |
| **New Window** | `katu window new` | Opens a new window in the current session. |
| **AI Agent** | `katu ai [--window]` | Summons the AI popup (or a full window), inside a session or as a dedicated session. |
| **Agent List** | `katu agents [--pick]` | Lists running AI agents across all sessions; `--pick` jumps to one via fzf. |
| **Capture** | `katu capture [--pane N]` | Prints a pane's visible contents, for piping to an external tool. |
| **Reload** | `katu reload` | Re-reads `katu.toml` into the running server without restarting any session (§5.1). |
| **Completions** | `katu completions <shell>` | Prints a bash/zsh/fish/elvish/PowerShell completion script generated from the CLI definition. |

### 4.2. Smart Default Session Behavior
To reduce onboarding friction, the base `katu` command acts intelligently:
1. Checks for active background sessions.
2. If active sessions exist, it automatically attaches to the most recently used one.
3. If no sessions exist, it silently creates a default session (e.g., `main`) and attaches immediately.

**First run:** *zero friction, not a wizard.* The very first time `katu` (or `katu join`, no name) runs and no `katu.toml` exists yet, it writes one — with well-defined, well-commented defaults — to the default path before doing anything else, so declarative dotfile setups (NixOS/Home Manager, §5.1) have a real, static path to version immediately, with no interactive step to script around. It then prints three short lines (in the brand palette, §1) confirming what just happened, holds for a couple of seconds, and attaches straight into the new `main` session — no menus, no tutorial. Non-interactive invocations, nested sessions, and any run where a config already exists skip this entirely and behave exactly as before.

### 4.3. AI Context Synchronization (Context Injector)
Katu treats AI context as a first-class citizen by mapping it to the workspace state, but delegates the actual AI execution to external binaries (e.g., `claude-cli`).

* **Environment Variable Injection:** When joining a session (e.g., `api-service`), Katu automatically exposes an environment variable to the shell: `KATU_AI_CONTEXT=~/.katu/ai-contexts/api-service.json`. External AI tools use this path to read/write conversational history.
* **Context Isolation:** Switching from `api-service` to `frontend-ui` updates the environment variable, ensuring the AI never leaks context between projects.
* **Pane Output Pipelining:** Katu provides a command to extract the current pane's buffer and pipe it directly to any external tool:
  * *Usage Example:* `katu capture --pane 1 | claude "Explain this database lock error"`

### 4.4. Workspace Management (Windows & Panes)
Window management borrows concepts from modern tiling window managers, focusing on spatial awareness.
* **Split:** `katu split` (side by side) or `katu split --horizontal` (stacked); default keybinding `alt + \` / `alt + -`.
* **New Window:** `katu window new`; default keybinding `alt + n`. Windows behave as tabs, addressable by number (`alt + 1`–`9`).
* **Directional Pane Focus:** `alt + h/j/k/l` moves focus to the nearest pane in that direction, tiling-window-manager style.
* **Pane Resize:** `alt + H/J/K/L` moves the nearest split divider in 5% steps.
* **Zoom:** `alt + z` toggles the active pane to fill the whole window and back.
* **Scrollback:** `alt + y` enters a history view (1,000 lines) with line/page navigation; any workspace command or `q`/`Esc` exits it.
* **Close:** `alt + q` closes the active pane (its sibling absorbs the space); `alt + Q` closes the whole window.

### 4.5. Visual Output
The `katu list` command outputs a highly readable, clean interface, indicating process health and AI context availability without dense process IDs.

*Example Output:*
```text
> katu list

● backend-api   (3 windows) [AI Context: Active] - Active now
○ frontend-ui   (1 window)  [AI Context: Empty]  - Inactive for 2h

```

### 4.6. Status Line Themes
The status line is opt-in by default (`status_bar = "auto"`: hidden with one window, shown from the second on) and its visual style is a swappable choice, not a fixed look:

| Theme | Description |
| :--- | :--- |
| `katu` (default) | Katu's own brand palette (§1 — Jenipapo/Palha base, Urucum accent, Mata/Ocre support colors), laid out the same as `shugyo`: window tabs with a per-process icon and the pane's directory on the left; date, clock, battery, and session name on the right. Truecolor + Nerd Font. |
| `shugyo` | A wezterm-style bar in the IBM Carbon dark palette, same layout as `katu`. Truecolor + Nerd Font. |
| `craftzdog` | A flat, Solarized-dark bar in the tradition of classic tmux status lines: `session:window.pane` and username on the left, tabs in the middle, hostname on the right. Truecolor only, no font requirements. |
| `minimal` | A plain reverse-video bar with no color or font dependency. |

All truecolor themes also surface **AI Agent Management** state (§4.7): a window hosting an agent gets a marker colored by how urgently it needs attention.

### 4.7. AI Agent Management
Beyond context injection, Katu is aware of AI agents (e.g., Claude Code) as first-class occupants of a session, not just processes that happen to be running in a pane.

* **Agent Discovery:** Katu queries the AI CLI's own agent registry (e.g. `claude agents --json`) and maps each agent to the katu pane hosting it via process ancestry — no custom hooks required.
* **Agent Popup:** `katu ai` (or `alt + a` inside a session) summons a floating popup running the AI command, centered over the current view. Toggling it again **hides** it without killing the process — the agent keeps working, and the popup's exact screen is preserved for next time.
* **Agent Picker:** `katu agents --pick` (or `alt + u`) opens an fzf picker, also as a popup, listing every running agent across every session sorted by urgency (waiting for input first); choosing one jumps to its pane.
* **Status Line Awareness:** Any window or popup hosting an agent shows a marker colored by state — most urgently, whether it is *waiting for your input* — so attention-worthy agents are visible without opening the picker.
* **Scratch Popup:** `alt + p` gives the same floating-pane mechanism for a plain shell, independent of the AI popup — both can be summoned and hidden independently.

### 4.8. Session Switching
Sessions are more than windows within a session: Katu supports moving between whole sessions without ever dropping back to the shell.

* **Session Switcher:** `alt + s` opens a bordered popup the client draws itself — no session pane, no external picker binary — listing every session, filterable by typing. Creating a new session is never an implicit fallback: it only ever appears as its own explicit, selectable row below any matches, so a query that happens to also match an existing session can't be mistaken for making a duplicate — what Enter will do is always visible before you press it. Cancelling returns you to exactly where you were, mid-command-line included. Unlike the AI/agent popups (§4.7), this one cannot be a session-rendered pane: switching sessions is inherently a client-connection concern, so the client renders its own minimal UI for it rather than depending on an external tool.
* **Architectural Constraint:** a session's shell is a child of the *server*, not of the client bridging a given terminal, so a command typed inside one session's pane (e.g. `katu join other`) cannot reattach that terminal directly — there is no OS-level channel between them. Katu surfaces this honestly: the CLI's error for that case points at `alt + s` rather than pretending to support nested attachment.

### 4.9. HTTP Request Tool
Katu treats API testing as a first-class workspace activity, the same way it treats AI agents: `katu http` opens a mini request tool — a hand-rolled crossterm TUI in the brand palette (§1), no TUI framework — for building and sending HTTP requests without leaving the multiplexer.

* **Request Builder:** method (cycled through GET/POST/PUT/PATCH/DELETE/HEAD/OPTIONS — never typed), URL, ordered headers, and a body handed to `$EDITOR` through a mode-600 temp file. Bodies are sent for POST/PUT/PATCH only.
* **Send & Response Viewer:** the request runs on a background thread (spinner, `Esc` cancels); 4xx/5xx are *results to inspect*, never client errors — this is a testing tool. The viewer shows status, timing, and size, with the body pretty-printed and syntax-hinted for JSON (server field order preserved), plain for other text, and a hex head for binary; bodies cap at 2 MiB with a truncation marker. `H` flips to the response headers.
* **Environments & Variables:** `{{name}}` placeholders resolve at send time against the active environment — global `~/.katu/http/environments.toml` merged with a committable per-project `.katu/http.toml`, project winning per key. A send with unresolved variables never leaves the client and names every hole at once. The UI and every file on disk keep the raw templates; resolved values (tokens included) exist only in memory at send time.
* **History & Collections:** every send appends to `~/.katu/http/history.jsonl` (capped by `[http] history_limit`); `S` saves the request into a hand-editable TOML collection. History, collections, and the environment picker open as filterable overlays in the session-switcher idiom (§4.8).
* **Popup Integration:** `alt + r` (or `katu http` inside a session) hosts the tool in a floating popup pane — hiding it keeps the process and the drafted request alive, the same mechanism as the AI popup (§4.7). `katu http --window` opens a full window instead; outside a session the TUI runs directly in the terminal. Everything under `~/.katu/http/` is created 0700/0600 (§5.3).
* **Non-Goals (v1):** cookie jar, multipart/file upload, auth wizards (raw headers cover Bearer/Basic), query-parameter table, streaming/SSE/websockets, proxy configuration UI, request chaining, GET/DELETE bodies.

---

## 5. Non-Functional Requirements

### 5.1. Configuration Management

* Managed via a declarative **TOML** file located at `~/.config/katu/katu.toml` (overridable via `$KATU_CONFIG`).
* Designed to easily integrate with dotfile managers and NixOS configurations — katu ships a Nix flake package output for direct Home Manager consumption.
* Every keybinding is individually rebindable, in either `prefix + <key>` or `alt + <key>` form.
* **Hot Reload:** `katu reload` re-reads the config file into the running server without discarding any session, pane, or popup. A malformed file is rejected with an error and the previous configuration keeps running — a bad edit can't take down an active session. New keybindings apply on your next attach; status line theme and AI command changes apply immediately to already-running sessions.

*Example `katu.toml`:*

```toml
[ui]
theme = "katu"            # katu | shugyo | craftzdog | minimal
status_bar = "auto"        # auto | visible | hidden

[ai]
context_directory = "~/.katu/ai-contexts/"
command = "claude"

[http]
environment = "local"     # {{var}} environment active on first launch
history_limit = 200       # requests kept in ~/.katu/http/history.jsonl
timeout_secs = 30

[bindings]
prefix = "ctrl+space"
split_vertical = "alt + \\"
split_horizontal = "alt + -"
# ... every action is individually rebindable — see docs/manual.md
```

### 5.2. Client-Server Architecture

* **Server:** A lightweight, resilient daemon running in the background. It maintains terminal state, handles unexpected disconnects, and manages the AI context state files.
* **Client:** A fast, stateless binary that connects to the server socket via IPC and renders the UI. Configuration reload (§5.1) is a request over this same socket — no separate signal-handling or pidfile machinery.

### 5.3. Performance & Security

* **Startup Time:** Client attach must be practically instantaneous (< 50ms). *(Measured on the reference machine: a `katu list` round trip completes in ~2ms.)*
* **Resource Usage:** Low CPU and memory footprint to run smoothly alongside heavy backend applications, databases, and message queues. *(Measured: server RSS ≈ 5.7MB at idle with one session.)*
* **Security:** Context directories and configuration files containing sensitive data must be generated with strict file permissions (e.g., `600`).

---

## 6. Future Considerations

* Copy mode: select and yank text from scrollback (v0.4/v0.5).
* Mouse support for pane focus, resize, and scrollback.
* Remote session sharing for pair programming across machines.
* Cloud-sync capabilities for seamless `katu.toml` and AI context transitions between local and remote environments.

---

## Version History

| Version | Date | Summary |
| :--- | :--- | :--- |
| 1.2 | 2026-07-10 | Original vision doc: sessions, CLI, AI context injection, config, client-server architecture. |
| 1.3 | 2026-07-13 | Documents the shipped v0.2–v0.4 work: windows/panes/zoom/resize/scrollback, swappable status themes, AI agent management (popups, picker, discovery), config hot reload (`katu reload`), and shell completions. |
| 1.4 | 2026-07-14 | Adds session switching (`alt + s`): a native, dependency-free popup that attaches to any session — existing or brand-new — without detaching, with "create" always a separate, explicit row rather than an implicit fallback so it can't be confused with attaching to a similarly-named session. Plus the architectural note on why in-pane `katu join` can't do this directly. |
| 1.5 | 2026-07-15 | Adds session persistence (`katu resurrect`): a clean shutdown (`stop --all` or SIGTERM) saves every session's windows, splits, and pane working directories to `~/.katu/sessions.json`; `katu resurrect` reads it back and reconstructs sessions directly server-side, rather than replaying commands client-side. v1 scope is deliberately minimal — no scrollback, popup state, zoom, or crash recovery. |
| 1.6 | 2026-07-16 | Adds copy mode (`alt + y`, evolving the existing scrollback view in place): a real cursor over pane history, `v` to mark a selection anchor, `y` to yank it to the system clipboard via OSC 52. v1 selection scope is bounded by vt100's own viewport-only screen model — a selection can page across screens as long as its anchor stays representable on the currently visible one; extending further than that is clamped rather than attempted. |
| 1.7 | 2026-07-17 | Adds agent status notifications (`[ai] notify`, OSC 9, default on) so an agent transitioning to waiting is visible regardless of which window is focused or whether the status bar itself is shown. Idea came from comparing katu against herdr.dev, adapted to fit katu's existing agent-awareness. |
| 1.8 | 2026-07-18 | Adds agent-aware `katu resurrect` (`[ai] resume_flag`, e.g. `--continue` for Claude Code): restored agent windows come back running the AI command again rather than a plain shell, and resume the actual conversation for the pane's restored directory when `resume_flag` is set. Off by default, since an unrecognized flag can stop an arbitrary configured AI command from starting at all. |
| 1.9 | 2026-07-19 | Introduces the project's brand identity: the name's Tupi-Guarani etymology (§1) and a logo. |
| 1.10 | 2026-07-19 | Adds a `katu` status line theme built from the brand palette (§1, §4.6) — now the default, with `shugyo` demoted to an alternate built-in theme sharing the same layout. |
| 1.11 | 2026-07-19 | Adds first-run onboarding (§4.2): a fresh install writes `katu.toml` to disk and prints a brief brand-colored confirmation before attaching, instead of silent in-memory defaults. Also replaces `katu --help`'s auto-generated output with a short semantic command map (full reference stays in docs/manual.md; `katu <command> --help` is unaffected) and adds a one-line brand tagline to `katu --version` when run interactively. |
| 1.12 | 2026-07-20 | Adds the HTTP request tool (§4.9): `katu http` / `alt + r`, an httpie-in-a-popup for testing API endpoints — request builder with `$EDITOR` bodies, background sends with cancel, pretty-printed JSON responses, `{{var}}` environments (global + committable per-project file), JSONL history, and TOML collections. Popup-hosted state survives hide/show for free because the process lives in a pane; templates rather than resolved secrets are all that ever reaches disk (0700/0600). |
