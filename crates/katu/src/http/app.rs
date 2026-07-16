//! TUI state: what the screen shows. The types here are mutated only by
//! `input::handle_key` (and the outcome/scroll operations below), and
//! everything is pure with respect to the terminal and the network, so
//! every transition is unit-testable. Key handling lives in `input`,
//! overlay behavior in `overlays`.

use std::time::Instant;

use crate::palette::URUCUM;

use super::editor::Editor;
use super::exec::ExecError;
use super::model::{HistoryEntry, RequestSpec, ResponseData};

/// Which field owns navigation highlighting and field-specific keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Method,
    Url,
    Header(usize),
    Body,
    /// The response pane; reached with Tab (or by a response arriving),
    /// where j/k scroll instead of moving field focus.
    Response,
}

/// Fields the inline editor can actually target. Method is cycled, the
/// body goes through `$EDITOR` — neither can be an `Edit` target, and
/// this type makes those states unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    Url,
    Header(usize),
    /// The one-line "save as…" prompt for `S`.
    SaveName,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Edit { target: EditTarget, editor: Editor },
    InFlight { started: Instant },
    Overlay(OverlayState),
}

/// A centered, filterable list over the frame (switcher-style).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayState {
    pub kind: OverlayKind,
    pub filter: String,
    /// Position within the *filtered* items.
    pub selected: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    History,
    Collections,
    EnvPicker,
}

/// Which half of the response the viewer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseView {
    Body,
    Headers,
}

/// Work `handle_key` can't do itself (terminal, network, or disk).
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    /// Suspend the TUI and open `$EDITOR` on the request body.
    EditBody,
    /// Resolve variables and fire the request on a background thread.
    Send,
    /// Load history from disk, then open its overlay.
    OpenHistory,
    /// Load collections from disk, then open their overlay.
    OpenCollections,
    /// Load environment names from disk, then open the picker.
    OpenEnvPicker,
    /// Remember the chosen environment in the state file.
    PersistEnv(String),
    /// Append this request to the saved collection.
    SaveRequest(RequestSpec),
}

pub struct App {
    pub request: RequestSpec,
    pub focus: Focus,
    pub mode: Mode,
    /// One-line message (errors, mostly) shown until the next keypress.
    pub notice: Option<String>,
    pub response: Option<ResponseData>,
    /// The response body pre-rendered as colored display lines — JSON
    /// parsing/pretty-printing happens once per response, not per frame.
    pub body_lines: Vec<String>,
    pub response_view: ResponseView,
    pub response_scroll: usize,
    /// Bumped on every send *and* cancel: a landing outcome must match
    /// it exactly, so a cancelled or superseded request can't clobber
    /// newer state.
    pub(super) generation: u64,
    /// Overlay data, loaded from disk right before each overlay opens.
    pub history: Vec<HistoryEntry>,
    pub collection: Vec<RequestSpec>,
    pub env_names: Vec<String>,
    /// Active environment name; empty means none.
    pub active_env: String,
    /// The color a focused field is painted in — the active theme's
    /// accent. Defaults to Katu's Urucum; the runtime overrides it from
    /// the resolved theme on startup.
    pub accent: (u8, u8, u8),
    pub quit: bool,
}

impl App {
    pub fn new() -> Self {
        Self {
            request: RequestSpec::default(),
            focus: Focus::Url,
            mode: Mode::Normal,
            notice: None,
            response: None,
            body_lines: Vec::new(),
            response_view: ResponseView::Body,
            response_scroll: 0,
            generation: 0,
            history: Vec::new(),
            collection: Vec::new(),
            env_names: Vec::new(),
            active_env: String::new(),
            accent: URUCUM,
            quit: false,
        }
    }

    pub fn open_overlay(&mut self, kind: OverlayKind) {
        self.mode = Mode::Overlay(OverlayState {
            kind,
            filter: String::new(),
            selected: 0,
        });
    }

    /// Marks a request as in flight and returns the generation token
    /// its outcome must carry.
    pub fn start_in_flight(&mut self) -> u64 {
        self.generation += 1;
        self.mode = Mode::InFlight {
            started: Instant::now(),
        };
        self.response_scroll = 0;
        self.generation
    }

    /// Applies a background-thread outcome, unless it's stale.
    pub fn apply_outcome(&mut self, generation: u64, result: Result<ResponseData, ExecError>) {
        if generation != self.generation || !matches!(self.mode, Mode::InFlight { .. }) {
            return;
        }
        self.mode = Mode::Normal;
        match result {
            Ok(response) => {
                self.body_lines = super::highlight::body_lines(&response);
                self.response = Some(response);
                self.response_view = ResponseView::Body;
                self.focus = Focus::Response;
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
    }

    /// Rows the current response view holds, for scroll clamping.
    pub(super) fn response_lines(&self) -> usize {
        match (&self.response, self.response_view) {
            (None, _) => 0,
            (Some(_), ResponseView::Body) => self.body_lines.len(),
            (Some(response), ResponseView::Headers) => response.headers.len(),
        }
    }

    pub(super) fn scroll_by(&mut self, delta: isize) {
        let max = self.response_lines().saturating_sub(1);
        self.response_scroll = self
            .response_scroll
            .saturating_add_signed(delta)
            .min(max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canned_response(lines: usize) -> ResponseData {
        ResponseData {
            status: 200,
            status_text: "OK".into(),
            headers: vec![("content-type".into(), "text/plain".into())],
            body: b"x\n".repeat(lines),
            truncated: false,
            duration_ms: 5,
        }
    }

    #[test]
    fn a_response_lands_and_grabs_focus() {
        let mut app = App::new();
        let generation = app.start_in_flight();
        app.apply_outcome(generation, Ok(canned_response(3)));
        assert_eq!(app.mode, Mode::Normal);
        assert_eq!(app.focus, Focus::Response);
        assert!(app.response.is_some());
    }

    #[test]
    fn a_failed_send_reports_in_the_notice_line() {
        let mut app = App::new();
        let generation = app.start_in_flight();
        app.apply_outcome(generation, Err(ExecError::Http("connection refused".into())));
        assert_eq!(app.notice.as_deref(), Some("connection refused"));
        assert_eq!(app.response, None);
    }

    #[test]
    fn an_outcome_with_a_stale_generation_is_dropped() {
        let mut app = App::new();
        let stale = app.start_in_flight();
        let _fresh = app.start_in_flight();
        app.apply_outcome(stale, Ok(canned_response(3)));
        assert_eq!(app.response, None, "superseded result must not land");
    }
}
