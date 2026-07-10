# Quick Note 2026-07-10 1856

```markdown
# Product Requirements Document (PRD)

**Product Name:** Katu
**Document Version:** 1.2 (Final Draft)
**Status:** Ready for Development

## 1. Executive Summary
**Katu** is a modern, minimalist terminal multiplexer designed to replace legacy tools like `tmux`. It eliminates cognitive overload by replacing cryptic flags with semantic verbs, offering a frictionless user experience. Drawing inspiration from Japanese principles like *Kanso* (simplicity), *Shugyō* (disciplined focus), and *Yaoki* (resilience), Katu acts as an invisible yet unbreakable backbone for asynchronous backend processes.

Crucially, Katu is built for the modern AI-assisted engineering workflow: it features native **AI Context Synchronization** through a strict Unix-philosophy approach, ensuring that your LLM assistant automatically switches its conversational context whenever you switch terminal sessions, without bloating the core application.

## 2. Target Audience
* Backend and cloud software engineers who require robust, long-running terminal sessions for asynchronous processing and infrastructure management.
* Developers who heavily integrate AI assistants into their daily coding workflows.
* Tech enthusiasts who manage highly customized, aesthetically clean terminal environments and value declarative, reproducible dotfiles (e.g., NixOS environments).

## 3. Core Architecture & Philosophy
* **Unix Philosophy:** Katu does one thing perfectly—terminal multiplexing and state management. It delegates AI API communication to external CLIs, maintaining a lightweight core.
* **Semantic CLI:** Commands must read like natural language.
* **Aesthetic Minimalism:** The default UI must be distraction-free, prioritizing code visibility over heavy status bars.
* **Declarative Configuration:** Settings are managed via modern, readable TOML formats.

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

### 4.2. Smart Default Session Behavior
To reduce onboarding friction, the base `katu` command acts intelligently:
1. Checks for active background sessions.
2. If active sessions exist, it automatically attaches to the most recently used one.
3. If no sessions exist, it silently creates a default session (e.g., `main`) and attaches immediately.

### 4.3. AI Context Synchronization (Context Injector)
Katu treats AI context as a first-class citizen by mapping it to the workspace state, but delegates the actual AI execution to external binaries (e.g., `claude-cli`).

* **Environment Variable Injection:** When joining a session (e.g., `api-service`), Katu automatically exposes an environment variable to the shell: `KATU_AI_CONTEXT=~/.katu/ai-contexts/api-service.json`. External AI tools use this path to read/write conversational history.
* **Context Isolation:** Switching from `api-service` to `frontend-ui` updates the environment variable, ensuring the AI never leaks context between projects.
* **Pane Output Pipelining:** Katu provides a command to extract the current pane's buffer and pipe it directly to any external tool:
  * *Usage Example:* `katu capture --pane 1 | claude "Explain this database lock error"`

### 4.4. Workspace Management (Windows & Panes)
Window management borrows concepts from modern tiling window managers, focusing on spatial awareness.
* **Split Vertical:** `katu split --vertical`
* **Split Horizontal:** `katu split --horizontal`
* **New Window:** `katu window new`

### 4.5. Visual Output
The `katu list` command outputs a highly readable, clean interface, indicating process health and AI context availability without dense process IDs.

*Example Output:*
```text
> katu list

● backend-api   (3 windows) [AI Context: Active] - Active now
○ frontend-ui   (1 window)  [AI Context: Empty]  - Inactive for 2h

```

---

## 5. Non-Functional Requirements

### 5.1. Configuration Management

* Managed via a declarative **TOML** file located at `~/.config/katu/katu.toml`.
* Designed to easily integrate with dotfile managers and NixOS configurations.

*Example `katu.toml`:*

```toml
[ui]
theme = "minimal"
status_bar = "hidden" # Prioritizes clean code view

[ai]
context_directory = "~/.katu/ai-contexts/"

[bindings]
prefix = "ctrl+space"
split_vertical = "prefix + v"
split_horizontal = "prefix + h"

```

### 5.2. Client-Server Architecture

* **Server:** A lightweight, resilient daemon running in the background. It maintains terminal state, handles unexpected disconnects, and manages the AI context state files.
* **Client:** A fast, stateless binary that connects to the server socket via IPC and renders the UI.

### 5.3. Performance & Security

* **Startup Time:** Client attach must be practically instantaneous (< 50ms).
* **Resource Usage:** Low CPU and memory footprint to run smoothly alongside heavy backend applications, databases, and message queues.
* **Security:** Context directories and configuration files containing sensitive data must be generated with strict file permissions (e.g., `600`).

---

## 6. Future Considerations (V2)

* Support for sharing sessions across different machines for remote pair programming.
* Cloud-sync capabilities for seamless `katu.toml` and AI context transitions between local and remote cloud environments.
