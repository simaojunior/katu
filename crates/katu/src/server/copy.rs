//! Pure geometry and encoding helpers for copy mode: turning an
//! anchor/cursor pair into a normalized selection range, keeping that
//! anchor correct as the scrollback viewport pages, and delivering the
//! yanked text to the real terminal's clipboard via OSC 52.

/// Normalizes an anchor/cursor pair into `(start_row, start_col, end_row,
/// end_col)` with `start <= end` (row-major order), ready for
/// `vt100::Screen::contents_between`. Both the anchor's and cursor's cells
/// are meant to be included in the selection (vim-like), but
/// `contents_between` treats `end_col` as *exclusive* ("up until
/// end_col") — so `end_col` here is already `+1`'d past the later cell to
/// match that contract; callers should not add their own `+1`.
pub fn normalize(anchor: (u16, u16), cursor: (u16, u16)) -> (u16, u16, u16, u16) {
    let (start, end) = if anchor <= cursor {
        (anchor, cursor)
    } else {
        (cursor, anchor)
    };
    (start.0, start.1, end.0, end.1.saturating_add(1))
}

/// Shifts an anchor's row by a scrollback delta (positive = paged further
/// into history, negative = paged toward live). `None` once the anchor
/// would fall outside the visible `0..rows` viewport — vt100's `Screen`
/// only ever exposes the currently visible window, so that's the natural
/// boundary past which the anchor can no longer be read back; callers
/// clamp further paging in that direction instead of continuing.
pub fn shift_anchor(anchor: (u16, u16), delta: i64, rows: u16) -> Option<(u16, u16)> {
    let new_row = i64::from(anchor.0) + delta;
    if new_row < 0 || new_row >= i64::from(rows) {
        return None;
    }
    Some((new_row as u16, anchor.1))
}

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Minimal RFC 4648 standard-alphabet base64 encoder (with `=` padding) —
/// hand-rolled rather than a new dependency, since OSC 52 is the only
/// thing that needs it.
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied();
        let b2 = chunk.get(2).copied();

        out.push(BASE64_ALPHABET[(b0 >> 2) as usize] as char);
        out.push(
            BASE64_ALPHABET[(((b0 & 0b11) << 4) | (b1.unwrap_or(0) >> 4)) as usize] as char,
        );
        out.push(match b1 {
            Some(b1) => {
                BASE64_ALPHABET[(((b1 & 0b1111) << 2) | (b2.unwrap_or(0) >> 6)) as usize] as char
            }
            None => '=',
        });
        out.push(match b2 {
            Some(b2) => BASE64_ALPHABET[(b2 & 0b0011_1111) as usize] as char,
            None => '=',
        });
    }
    out
}

/// The OSC 52 "set clipboard" escape sequence carrying `text`, addressed
/// to the system clipboard (`c`). Meant to be written straight into the
/// render stream: server output already flows through the client to the
/// real terminal untouched (the same path the OSC 10/11 color-query
/// passthrough in `session.rs` already uses), so no client-side plumbing
/// is needed — just a terminal with OSC 52 support (ghostty, wezterm,
/// kitty, alacritty, and foot all have it).
pub fn osc52_copy(text: &str) -> Vec<u8> {
    let encoded = base64_encode(text.as_bytes());
    let mut buf = Vec::with_capacity(encoded.len() + 8);
    buf.extend_from_slice(b"\x1b]52;c;");
    buf.extend_from_slice(encoded.as_bytes());
    buf.push(0x07);
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_handles_either_order() {
        // end_col comes back +1 (exclusive), so both endpoint cells are
        // included once fed to Screen::contents_between.
        assert_eq!(normalize((2, 3), (5, 1)), (2, 3, 5, 2));
        assert_eq!(normalize((5, 1), (2, 3)), (2, 3, 5, 2));
        assert_eq!(normalize((4, 4), (4, 4)), (4, 4, 4, 5));
        // Same row: column breaks the tie.
        assert_eq!(normalize((4, 9), (4, 2)), (4, 2, 4, 10));
    }

    #[test]
    fn shift_anchor_moves_with_scrollback_and_clamps() {
        assert_eq!(shift_anchor((2, 5), 1, 10), Some((3, 5)));
        assert_eq!(shift_anchor((2, 5), -2, 10), Some((0, 5)));
        // Would fall above the viewport.
        assert_eq!(shift_anchor((1, 5), -2, 10), None);
        // Would fall at/below the viewport (rows is exclusive).
        assert_eq!(shift_anchor((9, 5), 1, 10), None);
        assert_eq!(shift_anchor((8, 5), 1, 10), Some((9, 5)));
    }

    #[test]
    fn base64_matches_rfc4648_test_vectors() {
        let vectors: &[(&[u8], &str)] = &[
            (b"", ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ];
        for (input, expected) in vectors {
            assert_eq!(base64_encode(input), *expected, "input={input:?}");
        }
    }

    #[test]
    fn osc52_wraps_encoded_text_for_the_clipboard() {
        let seq = osc52_copy("foobar");
        assert_eq!(seq, b"\x1b]52;c;Zm9vYmFy\x07");
    }
}
