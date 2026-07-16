//! Key handling: the only mutations of [`App`] besides the outcome and
//! scroll operations it owns itself. `handle_key` returns at most an
//! [`Effect`] for the runtime loop to perform — no IO happens here.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::app::{App, EditTarget, Effect, Focus, Mode};
use super::editor::Editor;
use super::overlays;

const HALF_PAGE: usize = 10;

pub fn handle_key(app: &mut App, key: KeyEvent) -> Option<Effect> {
    app.notice = None;
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.quit = true;
        return None;
    }
    // Taking the mode out lets the arms borrow `app` freely; edit,
    // in-flight, and overlay keys either finish the state or put it back.
    match std::mem::replace(&mut app.mode, Mode::Normal) {
        Mode::Normal => normal_key(app, key),
        Mode::Edit { target, editor } => edit_key(app, key, target, editor),
        Mode::InFlight { started } => {
            if key.code == KeyCode::Esc {
                app.generation += 1;
                app.notice = Some("cancelled".to_owned());
            } else {
                app.mode = Mode::InFlight { started };
            }
            None
        }
        Mode::Overlay(state) => overlays::overlay_key(app, key, state),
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
                    super::app::ResponseView::Body => super::app::ResponseView::Headers,
                    super::app::ResponseView::Headers => super::app::ResponseView::Body,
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
        KeyCode::Char('h') => return Some(Effect::OpenHistory),
        KeyCode::Char('c') => return Some(Effect::OpenCollections),
        KeyCode::Char('e') => return Some(Effect::OpenEnvPicker),
        KeyCode::Char('S') => {
            app.mode = Mode::Edit {
                target: EditTarget::SaveName,
                editor: Editor::over(app.request.name.as_deref().unwrap_or_default()),
            };
        }
        KeyCode::Char('i') => return edit_text(app),
        KeyCode::Enter => return begin_edit(app),
        KeyCode::Char('a') => add_header(app),
        KeyCode::Char('d') => delete_header(app),
        KeyCode::Char('b') => return Some(Effect::EditBody),
        _ => {}
    }
    None
}

fn edit_key(app: &mut App, key: KeyEvent, target: EditTarget, mut editor: Editor) -> Option<Effect> {
    match key.code {
        KeyCode::Esc => cancel_edit(app, target),
        KeyCode::Enter => return commit_edit(app, target, editor.buffer),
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
    None
}

/// `i` is the universal "edit text" key: it edits the focused text field
/// (url or a header), or — on a field that holds no editable text
/// (method, body, response) — jumps to the url and edits that. It never
/// cycles the method; cycling stays on Enter and the arrow/space keys.
fn edit_text(app: &mut App) -> Option<Effect> {
    match app.focus {
        Focus::Url | Focus::Header(_) => {}
        Focus::Method | Focus::Body | Focus::Response => app.focus = Focus::Url,
    }
    begin_edit(app)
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

fn commit_edit(app: &mut App, target: EditTarget, buffer: String) -> Option<Effect> {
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
        EditTarget::SaveName => {
            let name = buffer.trim().to_owned();
            if name.is_empty() {
                app.notice = Some("not saved: a request needs a name".to_owned());
                return None;
            }
            app.request.name = Some(name);
            return Some(Effect::SaveRequest(app.request.clone()));
        }
    }
    None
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

pub(super) fn remove_header(app: &mut App, index: usize) {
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
pub(super) mod testkeys {
    use super::*;

    pub fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    pub fn ctrl(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    pub fn type_text(app: &mut App, text: &str) {
        for ch in text.chars() {
            handle_key(app, key(KeyCode::Char(ch)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::app::ResponseView;
    use super::super::model::{Method, ResponseData};
    use super::testkeys::{ctrl, key, type_text};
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

    fn land_response(app: &mut App, response: ResponseData) {
        let generation = app.start_in_flight();
        app.apply_outcome(generation, Ok(response));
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
    fn i_on_the_method_edits_the_url_instead_of_cycling() {
        let mut app = App::new();
        app.focus = Focus::Method;
        handle_key(&mut app, key(KeyCode::Char('i')));
        assert_eq!(app.request.method, Method::Get, "i must not cycle the verb");
        assert_eq!(app.focus, Focus::Url, "i jumps focus to the url");
        assert!(matches!(
            app.mode,
            Mode::Edit {
                target: EditTarget::Url,
                ..
            }
        ));
    }

    #[test]
    fn i_on_a_header_edits_that_header() {
        let mut app = App::new();
        app.request.headers = vec![("a".into(), "1".into())];
        app.focus = Focus::Header(0);
        handle_key(&mut app, key(KeyCode::Char('i')));
        assert!(matches!(
            app.mode,
            Mode::Edit {
                target: EditTarget::Header(0),
                ..
            }
        ));
    }

    #[test]
    fn enter_on_the_method_still_cycles_the_verb() {
        let mut app = App::new();
        app.focus = Focus::Method;
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.request.method, Method::Post);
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
    fn esc_cancels_an_in_flight_request() {
        let mut app = App::new();
        let stale = app.start_in_flight();
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.notice.as_deref(), Some("cancelled"));
        app.apply_outcome(stale, Ok(canned_response(3)));
        assert_eq!(app.response, None, "cancelled result must not land");
    }

    #[test]
    fn keys_other_than_esc_are_ignored_while_in_flight() {
        let mut app = App::new();
        app.start_in_flight();
        handle_key(&mut app, key(KeyCode::Char('a')));
        assert_eq!(app.request.headers, Vec::new());
        assert!(matches!(app.mode, Mode::InFlight { .. }));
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
    }

    #[test]
    fn saving_without_a_name_is_refused() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Char('S')));
        let effect = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(effect, None);
        assert_eq!(
            app.notice.as_deref(),
            Some("not saved: a request needs a name")
        );
    }

    #[test]
    fn save_prompt_names_the_request_and_asks_to_save() {
        let mut app = App::new();
        app.request.url = "http://x".into();
        handle_key(&mut app, key(KeyCode::Char('S')));
        type_text(&mut app, "smoke test");
        let effect = handle_key(&mut app, key(KeyCode::Enter));
        let Some(Effect::SaveRequest(saved)) = effect else {
            panic!("expected a save effect, got {effect:?}");
        };
        assert_eq!(saved.name.as_deref(), Some("smoke test"));
        assert_eq!(app.request.name.as_deref(), Some("smoke test"));
    }
}
