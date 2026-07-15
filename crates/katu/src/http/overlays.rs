//! Overlay behavior: the filterable pickers for history, collections,
//! and environments — their display rows, filtering, key handling, and
//! what happens when a pick is confirmed.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use katu_core::timefmt;

use super::app::{App, Effect, Focus, Mode, OverlayKind, OverlayState};

/// Display rows for an overlay, index-aligned with its source list.
pub(super) fn items(app: &App, kind: OverlayKind) -> Vec<String> {
    match kind {
        OverlayKind::History => {
            let now = timefmt::now_unix();
            app.history
                .iter()
                .map(|entry| {
                    let outcome = match (entry.status, &entry.error) {
                        (Some(status), _) => status.to_string(),
                        (None, Some(_)) => "failed".to_owned(),
                        (None, None) => "?".to_owned(),
                    };
                    format!(
                        "{:7} {} · {outcome} · {} ago",
                        entry.request.method.as_str(),
                        entry.request.url,
                        timefmt::humanize_secs(now.saturating_sub(entry.ts_unix)),
                    )
                })
                .collect()
        }
        OverlayKind::Collections => app
            .collection
            .iter()
            .map(|request| {
                format!(
                    "{} · {} {}",
                    request.name.as_deref().unwrap_or("(unnamed)"),
                    request.method.as_str(),
                    request.url,
                )
            })
            .collect(),
        OverlayKind::EnvPicker => app
            .env_names
            .iter()
            .map(|name| {
                if *name == app.active_env {
                    format!("{name} · active")
                } else {
                    name.clone()
                }
            })
            .collect(),
    }
}

/// Indices into the source list that match the overlay filter.
pub(super) fn filtered(app: &App, state: &OverlayState) -> Vec<usize> {
    let needle = state.filter.to_lowercase();
    items(app, state.kind)
        .iter()
        .enumerate()
        .filter(|(_, item)| item.to_lowercase().contains(&needle))
        .map(|(index, _)| index)
        .collect()
}

/// Handles one keypress while an overlay is up. The caller has already
/// taken `state` out of `app.mode`; every arm either puts it back or
/// leaves the mode at Normal (closing the overlay).
pub(super) fn overlay_key(app: &mut App, key: KeyEvent, mut state: OverlayState) -> Option<Effect> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let move_up = key.code == KeyCode::Up || (ctrl && key.code == KeyCode::Char('p'));
    let move_down = key.code == KeyCode::Down || (ctrl && key.code == KeyCode::Char('n'));
    if move_up {
        state.selected = state.selected.saturating_sub(1);
        app.mode = Mode::Overlay(state);
        return None;
    }
    if move_down {
        let last = filtered(app, &state).len().saturating_sub(1);
        state.selected = (state.selected + 1).min(last);
        app.mode = Mode::Overlay(state);
        return None;
    }
    match key.code {
        KeyCode::Esc => {} // state dropped — back to Normal
        KeyCode::Enter => return apply_selection(app, state),
        KeyCode::Backspace => {
            state.filter.pop();
            state.selected = 0;
            app.mode = Mode::Overlay(state);
        }
        KeyCode::Char(ch) if !ctrl => {
            state.filter.push(ch);
            state.selected = 0;
            app.mode = Mode::Overlay(state);
        }
        _ => app.mode = Mode::Overlay(state),
    }
    None
}

fn apply_selection(app: &mut App, state: OverlayState) -> Option<Effect> {
    let matches = filtered(app, &state);
    let Some(&index) = matches.get(state.selected) else {
        // Nothing matches the filter; keep the overlay up.
        app.mode = Mode::Overlay(state);
        return None;
    };
    match state.kind {
        OverlayKind::History => {
            app.request = app.history[index].request.clone();
            app.focus = Focus::Url;
        }
        OverlayKind::Collections => {
            app.request = app.collection[index].clone();
            app.focus = Focus::Url;
        }
        OverlayKind::EnvPicker => {
            let name = app.env_names[index].clone();
            app.active_env = name.clone();
            return Some(Effect::PersistEnv(name));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyCode;

    use super::super::input::handle_key;
    use super::super::input::testkeys::{key, type_text};
    use super::super::model::{HistoryEntry, RequestSpec};
    use super::*;

    fn history_entry(url: &str) -> HistoryEntry {
        HistoryEntry {
            ts_unix: timefmt::now_unix(),
            request: RequestSpec {
                url: url.into(),
                ..RequestSpec::default()
            },
            status: Some(200),
            duration_ms: Some(3),
            error: None,
        }
    }

    #[test]
    fn h_opens_history_unless_the_method_is_focused() {
        let mut app = App::new();
        assert_eq!(
            handle_key(&mut app, key(KeyCode::Char('h'))),
            Some(Effect::OpenHistory)
        );
        app.focus = Focus::Method;
        assert_eq!(handle_key(&mut app, key(KeyCode::Char('h'))), None);
        assert_eq!(
            app.request.method,
            super::super::model::Method::Options,
            "h cycled backward"
        );
    }

    #[test]
    fn typing_filters_the_overlay_and_enter_loads_the_pick() {
        let mut app = App::new();
        app.history = vec![
            history_entry("http://a/users"),
            history_entry("http://b/orders"),
        ];
        app.open_overlay(OverlayKind::History);
        type_text(&mut app, "orders");
        let Mode::Overlay(state) = &app.mode else {
            panic!("overlay closed unexpectedly: {:?}", app.mode);
        };
        assert_eq!(filtered(&app, state), vec![1]);
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.request.url, "http://b/orders");
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn enter_on_an_empty_filter_result_keeps_the_overlay_open() {
        let mut app = App::new();
        app.history = vec![history_entry("http://a")];
        app.open_overlay(OverlayKind::History);
        type_text(&mut app, "no-such-thing");
        handle_key(&mut app, key(KeyCode::Enter));
        assert!(matches!(app.mode, Mode::Overlay(_)));
    }

    #[test]
    fn picking_an_environment_sets_it_and_asks_to_persist() {
        let mut app = App::new();
        app.env_names = vec!["local".into(), "staging".into()];
        app.open_overlay(OverlayKind::EnvPicker);
        handle_key(&mut app, key(KeyCode::Down));
        let effect = handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(effect, Some(Effect::PersistEnv("staging".into())));
        assert_eq!(app.active_env, "staging");
    }
}
