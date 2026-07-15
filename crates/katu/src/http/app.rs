//! TUI state machine: what the screen shows and how keys change it.
//! Pure with respect to the terminal and the network — `handle_key`
//! mutates an [`App`] and returns at most an [`Effect`] for the runtime
//! loop to perform, so every transition is unit-testable.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::editor::Editor;
use super::exec::ExecError;
use super::model::{RequestSpec, ResponseData};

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
}

#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Edit { target: EditTarget, editor: Editor },
    InFlight { started: Instant },
}

/// Which half of the response the viewer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseView {
    Body,
    Headers,
}

/// Work `handle_key` can't do itself (terminal or network).
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    /// Suspend the TUI and open `$EDITOR` on the request body.
    EditBody,
    /// Resolve variables and fire the request on a background thread.
    Send,
}

const HALF_PAGE: usize = 10;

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
    generation: u64,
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
            quit: false,
        }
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
    fn response_lines(&self) -> usize {
        match (&self.response, self.response_view) {
            (None, _) => 0,
            (Some(_), ResponseView::Body) => self.body_lines.len(),
            (Some(response), ResponseView::Headers) => response.headers.len(),
        }
    }

    fn scroll_by(&mut self, delta: isize) {
        let max = self.response_lines().saturating_sub(1);
        self.response_scroll = self
            .response_scroll
            .saturating_add_signed(delta)
            .min(max);
    }
}

pub fn handle_key(app: &mut App, key: KeyEvent) -> Option<Effect> {
    app.notice = None;
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.quit = true;
        return None;
    }
    // Taking the mode out lets the arms borrow `app` freely; edit and
    // in-flight keys either finish the state or put it back.
    match std::mem::replace(&mut app.mode, Mode::Normal) {
        Mode::Normal => normal_key(app, key),
        Mode::Edit { target, editor } => {
            edit_key(app, key, target, editor);
            None
        }
        Mode::InFlight { started } => {
            if key.code == KeyCode::Esc {
                app.generation += 1;
                app.notice = Some("cancelled".to_owned());
            } else {
                app.mode = Mode::InFlight { started };
            }
            None
        }
    }
}

fn normal_key(app: &mut App, key: KeyEvent) -> Option<Effect> {
    let on_response = app.focus == Focus::Response;
    match key.code {
        KeyCode::Char('q') => app.quit = true,
        KeyCode::Char('s') => return Some(Effect::Send),
        KeyCode::Char('H') => {
            if app.response.is_some() {
                app.response_view = match app.response_view {
                    ResponseView::Body => ResponseView::Headers,
                    ResponseView::Headers => ResponseView::Body,
                };
                app.response_scroll = 0;
            }
        }
        KeyCode::Tab => {
            app.focus = match app.focus {
                Focus::Response => Focus::Url,
                _ if app.response.is_some() => Focus::Response,
                unchanged => unchanged,
            };
        }
        KeyCode::Esc if on_response => app.focus = Focus::Url,
        KeyCode::Char('d') if on_response && key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.scroll_by(HALF_PAGE as isize);
        }
        KeyCode::Char('u') if on_response && key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.scroll_by(-(HALF_PAGE as isize));
        }
        KeyCode::Char('j') | KeyCode::Down if on_response => app.scroll_by(1),
        KeyCode::Char('k') | KeyCode::Up if on_response => app.scroll_by(-1),
        KeyCode::PageDown if on_response => app.scroll_by(2 * HALF_PAGE as isize),
        KeyCode::PageUp if on_response => app.scroll_by(-2 * (HALF_PAGE as isize)),
        KeyCode::Char('g') if on_response => app.response_scroll = 0,
        KeyCode::Char('G') if on_response => {
            app.response_scroll = app.response_lines().saturating_sub(1);
        }
        KeyCode::Char('j') | KeyCode::Down => app.focus = neighbor(app, 1),
        KeyCode::Char('k') | KeyCode::Up => app.focus = neighbor(app, -1),
        KeyCode::Char(' ') | KeyCode::Char('l') | KeyCode::Right
            if app.focus == Focus::Method =>
        {
            app.request.method = app.request.method.next();
        }
        KeyCode::Char('h') | KeyCode::Left if app.focus == Focus::Method => {
            app.request.method = app.request.method.prev();
        }
        KeyCode::Char('i') | KeyCode::Enter => return begin_edit(app),
        KeyCode::Char('a') => add_header(app),
        KeyCode::Char('d') => delete_header(app),
        KeyCode::Char('b') => return Some(Effect::EditBody),
        _ => {}
    }
    None
}

fn edit_key(app: &mut App, key: KeyEvent, target: EditTarget, mut editor: Editor) {
    match key.code {
        KeyCode::Esc => cancel_edit(app, target),
        KeyCode::Enter => commit_edit(app, target, editor.buffer),
        code => {
            match code {
                KeyCode::Backspace => editor.backspace(),
                KeyCode::Left => editor.left(),
                KeyCode::Right => editor.right(),
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    editor.clear();
                }
                KeyCode::Char(ch) => editor.insert(ch),
                _ => {}
            }
            app.mode = Mode::Edit { target, editor };
        }
    }
}

fn begin_edit(app: &mut App) -> Option<Effect> {
    match app.focus {
        // Enter on the method is the "obvious" key — make it cycle too.
        Focus::Method => app.request.method = app.request.method.next(),
        Focus::Url => {
            app.mode = Mode::Edit {
                target: EditTarget::Url,
                editor: Editor::over(&app.request.url),
            };
        }
        Focus::Header(index) => {
            let (name, value) = &app.request.headers[index];
            let joined = if name.is_empty() && value.is_empty() {
                String::new()
            } else {
                format!("{name}: {value}")
            };
            app.mode = Mode::Edit {
                target: EditTarget::Header(index),
                editor: Editor::over(&joined),
            };
        }
        Focus::Body => return Some(Effect::EditBody),
        Focus::Response => {}
    }
    None
}

fn commit_edit(app: &mut App, target: EditTarget, buffer: String) {
    match target {
        EditTarget::Url => app.request.url = buffer,
        EditTarget::Header(index) => {
            let (name, value) = buffer
                .split_once(':')
                .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
                .unwrap_or((buffer.trim().to_owned(), String::new()));
            if name.is_empty() {
                remove_header(app, index);
            } else {
                app.request.headers[index] = (name, value);
            }
        }
    }
}

fn cancel_edit(app: &mut App, target: EditTarget) {
    // A header added with `a` and then abandoned would linger as an
    // empty row; take it back out.
    if let EditTarget::Header(index) = target {
        if app.request.headers[index] == (String::new(), String::new()) {
            remove_header(app, index);
        }
    }
}

fn add_header(app: &mut App) {
    app.request.headers.push((String::new(), String::new()));
    let index = app.request.headers.len() - 1;
    app.focus = Focus::Header(index);
    app.mode = Mode::Edit {
        target: EditTarget::Header(index),
        editor: Editor::over(""),
    };
}

fn delete_header(app: &mut App) {
    if let Focus::Header(index) = app.focus {
        remove_header(app, index);
    }
}

fn remove_header(app: &mut App, index: usize) {
    app.request.headers.remove(index);
    app.focus = match app.request.headers.len() {
        0 => Focus::Url,
        len => Focus::Header(index.min(len - 1)),
    };
}

/// Focus moves through a fixed vertical order: method, url, each
/// header, body. Clamped at both ends rather than wrapping; the
/// response pane sits outside this order (Tab reaches it).
fn neighbor(app: &App, step: isize) -> Focus {
    let header_count = app.request.headers.len();
    let order_len = 3 + header_count;
    let current = match app.focus {
        Focus::Method => 0,
        Focus::Url => 1,
        Focus::Header(index) => 2 + index,
        Focus::Body | Focus::Response => 2 + header_count,
    };
    let next = current
        .saturating_add_signed(step)
        .min(order_len.saturating_sub(1));
    match next {
        0 => Focus::Method,
        1 => Focus::Url,
        position if position < 2 + header_count => Focus::Header(position - 2),
        _ => Focus::Body,
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::Method;
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn type_text(app: &mut App, text: &str) {
        for ch in text.chars() {
            handle_key(app, key(KeyCode::Char(ch)));
        }
    }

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
    fn enter_commits_the_edited_url() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        type_text(&mut app, "http://localhost:8000");
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.request.url, "http://localhost:8000");
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn esc_discards_the_edit() {
        let mut app = App::new();
        app.request.url = "kept".into();
        handle_key(&mut app, key(KeyCode::Char('i')));
        type_text(&mut app, "-discarded");
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.request.url, "kept");
    }

    #[test]
    fn backspace_removes_the_char_before_the_cursor_multibyte() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        type_text(&mut app, "café");
        handle_key(&mut app, key(KeyCode::Left));
        handle_key(&mut app, key(KeyCode::Backspace));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.request.url, "caé");
    }

    #[test]
    fn ctrl_u_clears_the_editor() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        type_text(&mut app, "wrong");
        handle_key(&mut app, ctrl('u'));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.request.url, "");
    }

    #[test]
    fn q_quits_only_in_normal_mode() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        handle_key(&mut app, key(KeyCode::Char('q')));
        assert!(!app.quit, "q while editing must type, not quit");
        handle_key(&mut app, key(KeyCode::Esc));
        handle_key(&mut app, key(KeyCode::Char('q')));
        assert!(app.quit);
    }

    #[test]
    fn ctrl_c_quits_in_any_mode() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        handle_key(&mut app, ctrl('c'));
        assert!(app.quit);
    }

    #[test]
    fn space_cycles_the_method_when_focused() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Up));
        assert_eq!(app.focus, Focus::Method);
        handle_key(&mut app, key(KeyCode::Char(' ')));
        assert_eq!(app.request.method, Method::Post);
        handle_key(&mut app, key(KeyCode::Char('h')));
        assert_eq!(app.request.method, Method::Get);
    }

    #[test]
    fn a_adds_a_header_and_enter_commits_it() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Char('a')));
        type_text(&mut app, "authorization: Bearer {{token}}");
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(
            app.request.headers,
            vec![("authorization".into(), "Bearer {{token}}".into())]
        );
        assert_eq!(app.focus, Focus::Header(0));
    }

    #[test]
    fn esc_on_a_fresh_header_removes_the_empty_row() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Char('a')));
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.request.headers, Vec::new());
        assert_eq!(app.focus, Focus::Url);
    }

    #[test]
    fn d_deletes_the_focused_header() {
        let mut app = App::new();
        app.request.headers = vec![("a".into(), "1".into()), ("b".into(), "2".into())];
        app.focus = Focus::Header(0);
        handle_key(&mut app, key(KeyCode::Char('d')));
        assert_eq!(app.request.headers, vec![("b".into(), "2".into())]);
        assert_eq!(app.focus, Focus::Header(0));
    }

    #[test]
    fn focus_walks_method_url_headers_body_and_clamps() {
        let mut app = App::new();
        app.request.headers = vec![("a".into(), "1".into())];
        handle_key(&mut app, key(KeyCode::Char('k')));
        handle_key(&mut app, key(KeyCode::Char('k')));
        assert_eq!(app.focus, Focus::Method, "clamped at the top");
        let downs: Vec<Focus> = (0..4)
            .map(|_| {
                handle_key(&mut app, key(KeyCode::Char('j')));
                app.focus
            })
            .collect();
        assert_eq!(
            downs,
            vec![Focus::Url, Focus::Header(0), Focus::Body, Focus::Body]
        );
    }

    #[test]
    fn b_and_enter_on_body_ask_for_the_external_editor() {
        let mut app = App::new();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('b'))),
            Some(Effect::EditBody)
        );
        app.focus = Focus::Body;
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Enter)),
            Some(Effect::EditBody)
        );
    }

    #[test]
    fn s_asks_for_a_send() {
        let mut app = App::new();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('s'))),
            Some(Effect::Send)
        );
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
    fn a_stale_outcome_is_dropped() {
        let mut app = App::new();
        let stale = app.start_in_flight();
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.notice.as_deref(), Some("cancelled"));
        app.apply_outcome(stale, Ok(canned_response(3)));
        assert_eq!(app.response, None, "cancelled result must not land");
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
    fn keys_other_than_esc_are_ignored_while_in_flight() {
        let mut app = App::new();
        app.start_in_flight();
        handle_key(&mut app, key(KeyCode::Char('a')));
        assert_eq!(app.request.headers, Vec::new());
        assert!(matches!(app.mode, Mode::InFlight { .. }));
    }

    fn land_response(app: &mut App, response: ResponseData) {
        let generation = app.start_in_flight();
        app.apply_outcome(generation, Ok(response));
    }

    #[test]
    fn response_scrolling_clamps_to_the_body() {
        let mut app = App::new();
        land_response(&mut app, canned_response(5));
        assert_eq!(app.focus, Focus::Response);
        handle_key(&mut app, key(KeyCode::Char('G')));
        assert_eq!(app.response_scroll, 4);
        handle_key(&mut app, key(KeyCode::Char('j')));
        assert_eq!(app.response_scroll, 4, "clamped at the last line");
        handle_key(&mut app, key(KeyCode::Char('g')));
        assert_eq!(app.response_scroll, 0);
        handle_key(&mut app, key(KeyCode::Char('k')));
        assert_eq!(app.response_scroll, 0, "clamped at the top");
    }

    #[test]
    fn shift_h_toggles_between_body_and_headers() {
        let mut app = App::new();
        land_response(&mut app, canned_response(2));
        handle_key(&mut app, key(KeyCode::Char('H')));
        assert_eq!(app.response_view, ResponseView::Headers);
        handle_key(&mut app, key(KeyCode::Char('H')));
        assert_eq!(app.response_view, ResponseView::Body);
    }

    #[test]
    fn tab_jumps_between_request_and_response() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Url, "no response yet, nothing to jump to");
        land_response(&mut app, canned_response(2));
        assert_eq!(app.focus, Focus::Response);
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Url);
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Response);
        handle_key(&mut app, key(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Url);
    }
}
