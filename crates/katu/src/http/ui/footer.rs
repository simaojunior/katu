//! The one-line key hint drawn under the frame. It leads with the
//! actions that apply to whatever is focused right now, then the
//! always-available global keys; the frame truncates it to fit.

use super::super::app::{App, Focus, Mode};

/// Globals reachable from any field, appended after the focused field's
/// own actions.
const GLOBALS: &str = "s send · h hist · c coll · e env · S save · q quit";

pub(super) fn hint(app: &App) -> String {
    match &app.mode {
        Mode::Edit { .. } => "enter save · esc cancel".to_owned(),
        Mode::InFlight { .. } => "esc cancel".to_owned(),
        Mode::Overlay(_) => "type to filter · enter select · esc close".to_owned(),
        Mode::Normal => normal_hint(app.focus),
    }
}

fn normal_hint(focus: Focus) -> String {
    let lead = match focus {
        Focus::Method => "←→ change verb",
        Focus::Url => "i edit",
        Focus::Header(_) => "i edit · a add · d del",
        Focus::Body => "b edit body",
        // The response pane has its own keys and none of the field globals.
        Focus::Response => return "j/k scroll · H headers · tab back · q quit".to_owned(),
    };
    format!("{lead} · {GLOBALS}")
}

#[cfg(test)]
mod tests {
    use super::super::super::app::App;
    use super::super::super::model::ResponseData;
    use super::*;

    fn land_response(app: &mut App) {
        let generation = app.start_in_flight();
        app.apply_outcome(
            generation,
            Ok(ResponseData {
                status: 200,
                status_text: "OK".into(),
                headers: Vec::new(),
                body: b"x".to_vec(),
                truncated: false,
                duration_ms: 1,
            }),
        );
    }

    #[test]
    fn url_focus_leads_with_edit() {
        let app = App::new();
        assert_eq!(app.focus, Focus::Url);
        assert!(hint(&app).starts_with("i edit"), "{}", hint(&app));
    }

    #[test]
    fn method_focus_offers_the_verb_keys() {
        let mut app = App::new();
        app.focus = Focus::Method;
        assert!(hint(&app).contains("change verb"), "{}", hint(&app));
    }

    #[test]
    fn header_focus_offers_add_and_delete() {
        let mut app = App::new();
        app.request.headers = vec![("a".into(), "1".into())];
        app.focus = Focus::Header(0);
        let hint = hint(&app);
        assert!(hint.contains("a add"), "{hint}");
        assert!(hint.contains("d del"), "{hint}");
    }

    #[test]
    fn response_focus_shows_scroll_keys_and_no_field_globals() {
        let mut app = App::new();
        land_response(&mut app);
        assert_eq!(app.focus, Focus::Response);
        let hint = hint(&app);
        assert!(hint.contains("j/k scroll"), "{hint}");
        assert!(!hint.contains("i edit"), "{hint}");
    }

    #[test]
    fn every_field_keeps_the_globals_reachable() {
        let mut app = App::new();
        for focus in [Focus::Method, Focus::Url, Focus::Body] {
            app.focus = focus;
            assert!(hint(&app).contains("s send"), "{focus:?}: {}", hint(&app));
        }
    }
}
