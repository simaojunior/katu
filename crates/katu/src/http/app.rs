//! TUI state machine: what the screen shows and how keys change it.
//! Pure with respect to the terminal — `handle_key` mutates an [`App`]
//! and nothing else, so every transition is unit-testable.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Which part of the screen owns plain keys.
#[derive(Debug, PartialEq, Eq)]
pub enum Mode {
    /// Navigation and one-key actions.
    Normal,
    /// A single-line editor over the URL field.
    Edit(Editor),
}

/// Minimal single-line editor. The cursor is a character index (not
/// bytes), so multi-byte input edits where the user expects.
#[derive(Debug, PartialEq, Eq)]
pub struct Editor {
    pub buffer: String,
    pub cursor: usize,
}

impl Editor {
    fn over(text: &str) -> Self {
        Self {
            buffer: text.to_owned(),
            cursor: text.chars().count(),
        }
    }

    fn byte_index(&self) -> usize {
        self.buffer
            .char_indices()
            .nth(self.cursor)
            .map(|(index, _)| index)
            .unwrap_or(self.buffer.len())
    }

    fn insert(&mut self, ch: char) {
        let at = self.byte_index();
        self.buffer.insert(at, ch);
        self.cursor += 1;
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            let at = self.byte_index();
            self.buffer.remove(at);
        }
    }

    fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    fn right(&mut self) {
        if self.cursor < self.buffer.chars().count() {
            self.cursor += 1;
        }
    }

    fn clear(&mut self) {
        self.buffer.clear();
        self.cursor = 0;
    }
}

pub struct App {
    pub url: String,
    pub mode: Mode,
    pub quit: bool,
}

impl App {
    pub fn new() -> Self {
        Self {
            url: String::new(),
            mode: Mode::Normal,
            quit: false,
        }
    }
}

pub fn handle_key(app: &mut App, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.quit = true;
        return;
    }
    match &mut app.mode {
        Mode::Normal => match key.code {
            KeyCode::Char('q') => app.quit = true,
            KeyCode::Char('i') | KeyCode::Enter => {
                app.mode = Mode::Edit(Editor::over(&app.url));
            }
            _ => {}
        },
        Mode::Edit(editor) => match key.code {
            KeyCode::Esc => app.mode = Mode::Normal,
            KeyCode::Enter => {
                app.url = std::mem::take(&mut editor.buffer);
                app.mode = Mode::Normal;
            }
            KeyCode::Backspace => editor.backspace(),
            KeyCode::Left => editor.left(),
            KeyCode::Right => editor.right(),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                editor.clear();
            }
            KeyCode::Char(ch) => editor.insert(ch),
            _ => {}
        },
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn i_enters_edit_mode_over_the_current_url() {
        let mut app = App::new();
        app.url = "http://x".into();
        handle_key(&mut app, key(KeyCode::Char('i')));
        assert_eq!(app.mode, Mode::Edit(Editor::over("http://x")));
    }

    #[test]
    fn enter_commits_the_edited_url() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        type_text(&mut app, "http://localhost:8000");
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.url, "http://localhost:8000");
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn esc_discards_the_edit() {
        let mut app = App::new();
        app.url = "kept".into();
        handle_key(&mut app, key(KeyCode::Char('i')));
        type_text(&mut app, "-discarded");
        handle_key(&mut app, key(KeyCode::Esc));
        assert_eq!(app.url, "kept");
        assert_eq!(app.mode, Mode::Normal);
    }

    #[test]
    fn backspace_removes_the_char_before_the_cursor_multibyte() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        type_text(&mut app, "café");
        handle_key(&mut app, key(KeyCode::Left));
        handle_key(&mut app, key(KeyCode::Backspace));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.url, "caé");
    }

    #[test]
    fn ctrl_u_clears_the_editor() {
        let mut app = App::new();
        handle_key(&mut app, key(KeyCode::Enter));
        type_text(&mut app, "wrong");
        handle_key(&mut app, ctrl('u'));
        handle_key(&mut app, key(KeyCode::Enter));
        assert_eq!(app.url, "");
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
}
