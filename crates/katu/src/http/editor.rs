//! Minimal single-line editor shared by every editable field. The
//! cursor is a character index (not bytes), so multi-byte input edits
//! where the user expects. Exercised through `app::handle_key` tests.

#[derive(Debug, PartialEq, Eq)]
pub struct Editor {
    pub buffer: String,
    pub cursor: usize,
}

impl Editor {
    pub fn over(text: &str) -> Self {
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

    pub fn insert(&mut self, ch: char) {
        let at = self.byte_index();
        self.buffer.insert(at, ch);
        self.cursor += 1;
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            let at = self.byte_index();
            self.buffer.remove(at);
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        if self.cursor < self.buffer.chars().count() {
            self.cursor += 1;
        }
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.cursor = 0;
    }
}
