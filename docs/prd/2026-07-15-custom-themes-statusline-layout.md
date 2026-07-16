# PRD: User-Customizable Themes, Composable Statusline Layout, and HTTP Popup UX

**Date:** 2026-07-15
**Status:** Draft

## Overview

Katu's look is currently a choice among four hardcoded themes (`katu`, `shugyo`, `craftzdog`, `minimal`), each baking together a fixed palette and a fixed statusline layout. This PRD makes the look genuinely the user's: named custom themes defined in `katu.toml` that set a semantic color palette **and** compose the statusline from segments, applied consistently across the statusline and the `katu http` popup. It also fixes and redesigns the `katu http` request popup, whose `i` key — the universal "edit" mnemonic — currently cycles the HTTP verb instead of editing the URL.

## Problem Statement

Two problems, one theme.

1. **The http popup fights muscle memory.** Method and URL share one focus row. `input::begin_edit` (`crates/katu/src/http/input.rs:122`) cycles the verb when focus is on Method, so pressing `i` — including right after navigating up onto Method — changes GET→POST instead of editing the URL. The empty-URL placeholder renders with no focus highlight (`crates/katu/src/http/ui/request.rs:20`), so the user often can't even tell where focus is before pressing a key. The one static, crowded footer hint line doesn't help.

2. **The look is closed.** PRD §4.6 promises the statusline style is "a first-class, swappable choice, not a hardcoded aesthetic," but swappable means *pick one of four*. A user who wants Solarized colors on the tabbar layout, or the flat-block layout with their own accent, has no path. The brand doc (§1) already speaks in semantic terms — base, accent, support colors — but that vocabulary isn't exposed to config.

## User Stories

- As a user testing an endpoint, I want `i` to edit the URL every time, so the popup matches every other editor I use.
- As a user who navigates the request fields, I want to always see which field is focused and what keys act on it, so I'm never guessing.
- As a developer with a curated terminal aesthetic, I want to define my own theme in `katu.toml` — colors and statusline layout — so Katu matches my dotfiles instead of me matching Katu.
- As a NixOS/Home Manager user, I want that theme to be declarative TOML I can version, so my whole environment is reproducible.

## Current State

- **Config** (`crates/katu-core/src/config.rs`): `UiConfig.theme: String` names one of four built-ins. No color or layout config. katu-core has no UI/HTTP deps — themes must be pure data here.
- **Statusline** (`crates/katu/src/server/status.rs`, 620+ lines): `StatusTheme` enum + `from_name`. `katu`/`shugyo` share `draw_tab_bar` with a per-theme `BarPalette` (12 color slots); `craftzdog` is a separate `draw_craftzdog` (flat Solarized blocks, no icons/separators); `minimal` is reverse-video. Tests assert exact byte output — built-ins must not shift a pixel.
- **http popup** (`crates/katu/src/http/`): `App` (app.rs) holds focus/mode; `input.rs` mutates it; `ui/` renders ANSI frames tested by substring. Colors come straight from `crate::palette` constants (Jenipapo/Palha/Urucum/Mata/Ocre). Method+URL share `request::request_line`; the footer is one static string in `ui/mod.rs:65`.
- **palette** (`crates/katu/src/palette.rs`): the brand colors. A provisional `accent(theme)` + `SAPPHIRE` was added while scoping this; the theming work below supersedes that string-keyed helper with config-driven colors, so it will be reconciled.

## Requirements

### Functional

- [ ] **FR-1 (http `i` fix).** In the popup, `i` always edits text: on url/header focus it edits that field; on method/body/response focus it moves focus to the URL and opens the URL editor. `i` never cycles the verb.
- [ ] **FR-2 (http Enter).** `Enter` still activates the focused field: method cycles, url/header edit inline, body → `$EDITOR`.
- [ ] **FR-3 (http redesign).** Request block renders as labelled left-gutter rows — `method`, `url`, `header` (per header), `body` — each its own focus target. Focus is always visible, including on an empty URL (highlighted placeholder, not invisible grey).
- [ ] **FR-4 (contextual footer).** The footer hint foregrounds the focused field's actions (e.g. url → `i edit`; method → `←→ change verb`; header → `i edit · a add · d del`; body → `b edit body`; response → `j/k scroll · H headers`) followed by the global actions, truncating gracefully when narrow.
- [ ] **FR-5 (named custom themes).** `[themes.<name>]` in `katu.toml` defines a theme; `[ui] theme = "<name>"` selects it. Built-in names resolve to built-ins (reserved); an unknown name falls back to `katu`.
- [ ] **FR-6 (semantic palette).** A custom theme sets `accent`, `foreground`, `background`, `muted`, `attention`, and optional `agent_waiting`/`agent_busy`/`agent_idle`, as `#rrggbb` hex. Every field is optional and inherits Katu's value when omitted (so `accent = "#ff7eb6"` alone is a valid theme).
- [ ] **FR-7 (themed everywhere).** A custom theme's colors drive both the statusline and the http popup. The http popup's focus accent is the theme accent.
- [ ] **FR-8 (composable layout).** `[themes.<name>.statusline]` sets `left` and `right` as ordered segment lists (`session`, `tabs`, `clock`, `battery`, `host`, `username`, `identity`), plus `separators` (bool) and `icons` (bool). Omitting the block uses the default tabbar layout with the theme's colors.
- [ ] **FR-9 (hot reload).** Custom themes hot-reload like any config (`katu reload`, §5.1): applied to running sessions immediately, malformed rejected with the previous config kept.

### Non-Functional

- [ ] **NFR-1.** Built-in themes stay byte-for-byte identical (existing exact-output tests unchanged and passing).
- [ ] **NFR-2.** Follows `.claude/rules`: TDD, no `unwrap` in production, exhaustive match on own enums, `thiserror` error types, modules <300 lines (extract submodules; `status.rs` and `ui/mod.rs` are already at/over the line and must not grow — new code lands in new submodules).
- [ ] **NFR-3.** A malformed color or unknown segment name is a parse error that keeps the previous config running (§5.1), and names the offending value.
- [ ] **NFR-4.** No startup regression (attach < 50ms, §5.3); theme resolution is O(segments).

### Out of Scope

- Live theme editor / preview UI. Themes are edited in TOML.
- Per-segment custom colors or format strings (segments use the semantic palette; no `{cwd}`-style templating).
- Making `minimal` composable — it stays the dependency-free reverse-video fallback.
- Re-expressing built-ins on top of the new engine (they stay hardcoded to guarantee NFR-1).
- Theming overlays/onboarding/logo beyond what the semantic palette already covers.

## Technical Approach

### Affected / New Files

| File | Changes |
|------|---------|
| `crates/katu-core/src/theme.rs` (new) | `Color` (hex parse + serde), `ThemeConfig`, `StatuslineConfig`, `Segment` enum, `ThemeError`. Pure data, no UI deps. |
| `crates/katu-core/src/config.rs` | Add `themes: BTreeMap<String, ThemeConfig>` to `Config` (`#[serde(default)]`); re-export theme types. |
| `crates/katu-core/src/lib.rs` | `pub mod theme;` |
| `crates/katu/src/palette.rs` | Reconcile provisional `accent`; add `ResolvedPalette` mapping (semantic → concrete) with Katu defaults. |
| `crates/katu/src/server/status.rs` | `StatusTheme` gains a `Custom(ResolvedTheme)` path; `BarPalette` built from semantic colors; generic segment renderer for custom layouts. Built-in arms untouched. Likely split into `status/` submodules to respect <300 lines. |
| `crates/katu/src/server/mod.rs` | Resolve the theme (built-in vs `[themes.<name>]`) at `from_name` call sites (lines 351/397/445). |
| `crates/katu/src/http/app.rs` | `App` holds a resolved `HttpPalette`; default = brand. |
| `crates/katu/src/http/mod.rs` | Build `HttpPalette` from `config` + active theme at startup. |
| `crates/katu/src/http/input.rs` | Split `i` (`edit_text`) from `Enter` (`activate`). |
| `crates/katu/src/http/ui/request.rs` | Labelled-gutter rows; focus via accent incl. empty URL. |
| `crates/katu/src/http/ui/footer.rs` (new) | Contextual footer hints; keeps `ui/mod.rs` from growing. |
| `crates/katu/src/http/ui/mod.rs` | `focusable`/`separator` take the accent; method/url as separate rows; call `footer::hint`. |
| `docs/manual.md`, `PRD.md` | Document `[themes.*]` syntax; add §4.6 update + v1.13 Version History row. |

### Key New Types (katu-core, pure data)

```rust
/// An `#rrggbb` color. Deserializes from the hex string; serializes back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color { pub r: u8, pub g: u8, pub b: u8 }

/// One theme under `[themes.<name>]`. Every color optional: a missing
/// field inherits the Katu default at resolution time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub accent: Option<Color>,
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    pub muted: Option<Color>,
    pub attention: Option<Color>,
    pub agent_waiting: Option<Color>,
    pub agent_busy: Option<Color>,
    pub agent_idle: Option<Color>,
    pub statusline: Option<StatuslineConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Segment { Session, Tabs, Clock, Battery, Host, Username, Identity }

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct StatuslineConfig {
    pub left: Vec<Segment>,
    pub right: Vec<Segment>,
    pub separators: bool,
    pub icons: bool,
}
```

### Error Handling

`ThemeError` (`thiserror`, `Display` + `Error`): `BadHex(String)` for a color that isn't `#rrggbb`. Surfaced through the existing `ConfigError::Parse` path so a bad theme keeps the previous config running and names the offending value.

### Implementation Tasks (phased, dependency-ordered)

**Phase 1 — http `i` fix (independently shippable, low risk)**

#### Task 1.1 — `i` always edits text
**Size**: S
**Test**: `i` on `Focus::Method` leaves `request.method == Get`, sets `Mode::Edit{ target: Url }`, `focus == Url`; `Enter` on Method still cycles.
**Depends on**: none

**Phase 2 — http redesign**

#### Task 2.1 — labelled gutter + visible focus
**Size**: M
**Test**: rendered frame contains the field label and an accent-wrapped focused value; an empty focused URL is not plain grey.
**Depends on**: 1.1 (accent from brand until Phase 3)

#### Task 2.2 — contextual footer
**Size**: S
**Test**: focus=Url footer contains `i edit`; focus=Method contains `change verb`; focus=Response contains `scroll`.
**Depends on**: 2.1

**Phase 3 — theming colors**

#### Task 3.1 — `Color` + hex parse
**Size**: S
**Test**: `"#c85a3c"` → `Color{200,90,60}`; `"#zzz"` → `ThemeError::BadHex`; round-trips.
**Depends on**: none

#### Task 3.2 — theme config + resolution
**Size**: M
**Test**: partial theme inherits Katu defaults; built-in name ignores a same-named `[themes.*]`; unknown → katu.
**Depends on**: 3.1

#### Task 3.3 — statusline colors from theme
**Size**: M
**Test**: custom theme with `accent=#123456` emits that fg on the session block; katu/shugyo exact-output tests unchanged.
**Depends on**: 3.2

#### Task 3.4 — http popup palette from theme
**Size**: M
**Test**: custom accent appears on the focused field; default = brand.
**Depends on**: 3.2, 2.1

**Phase 4 — composable statusline layout (largest)**

#### Task 4.1 — segment renderer
**Size**: L
**Test**: per segment presence and order; `separators=false` emits none; `icons=false` drops Nerd-Font glyphs.
**Depends on**: 3.3

#### Task 4.2 — wire `[themes.*.statusline]`
**Size**: M
**Test**: `left=["session"] right=["clock"]` renders session then clock only; omitted block → default tabbar.
**Depends on**: 4.1

#### Task 4.3 — docs + PRD
**Size**: S
**Test**: manual documents `[themes.*]`; PRD §4.6 + v1.13 row added.
**Depends on**: 4.2

### Edge Cases

| Case | Handling |
|------|----------|
| Missing color field | `Option` → inherits Katu default at resolution |
| Missing whole `[themes.*]` block | `BTreeMap` default empty; named theme unknown → katu fallback |
| Malformed hex / unknown segment | `ThemeError` via `ConfigError::Parse`; previous config kept running (§5.1) |
| `[themes.katu]` (reserved name) | Ignored; built-in used (documented) |
| `theme = "nope"` | Falls back to `katu` |
| Terminal too narrow for all segments | Existing `compose` left-budget truncation; right side wins, same as today |
| http empty URL focused | Highlighted placeholder (FR-3) |
| `icons=true` without a Nerd Font | User's choice; same caveat as built-in `katu`/`shugyo` today |

## Acceptance Criteria

- Given the popup with focus on Method, when I press `i`, then the URL editor opens (focus moves to URL) and the verb is unchanged.
- Given any focused field, when I look at the popup, then the focused value is visibly highlighted and the footer names that field's keys.
- Given `[themes.mine] accent = "#ff7eb6"` and `theme = "mine"`, when the statusline and http popup render, then both use `#ff7eb6` as the accent and inherit every other Katu color.
- Given `[themes.mine.statusline] left=["session","tabs"] right=["clock"] separators=false icons=false`, when the statusline renders, then it shows session then tabs on the left and the clock on the right, with no separators or icons.
- Given `theme = "katu"` (or shugyo/craftzdog/minimal), when the statusline renders, then output is byte-identical to today.
- Given a malformed color in a theme, when `katu reload` runs, then it's rejected with a message naming the value and the running config is unchanged.
