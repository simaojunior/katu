//! Synthetic mouse-wheel input for panes that turned on mouse tracking.
//!
//! Full-screen TUIs on the alternate screen (claude, less, htop) keep no
//! terminal scrollback, so copy mode can't browse them — they scroll their
//! own viewport in response to wheel events. Until katu has real mouse
//! support, a keybinding synthesizes those wheel events so such a pane can
//! still be scrolled from the keyboard.

use vt100::{MouseProtocolEncoding, MouseProtocolMode};

/// Which way a wheel notch scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
}

/// Wheel-event bytes to feed a pane's PTY, or `None` when the pane isn't
/// tracking the mouse — so a plain shell never receives stray input.
pub fn wheel_input(
    mode: MouseProtocolMode,
    encoding: MouseProtocolEncoding,
    direction: ScrollDirection,
    notches: u8,
) -> Option<Vec<u8>> {
    if mode == MouseProtocolMode::None {
        return None;
    }
    let button: u8 = match direction {
        ScrollDirection::Up => 64,
        ScrollDirection::Down => 65,
    };
    let mut out = Vec::new();
    for _ in 0..notches {
        match encoding {
            // SGR: `ESC [ < button ; col ; row M`, at the top-left cell.
            MouseProtocolEncoding::Sgr => {
                out.extend_from_slice(format!("\x1b[<{button};1;1M").as_bytes());
            }
            // Legacy X10/UTF-8: `ESC [ M` then button, col, row each + 32.
            // Col/row 1 stay single-byte, so UTF-8 matches the X10 form here.
            _ => out.extend_from_slice(&[0x1b, b'[', b'M', 32 + button, 33, 33]),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr_wheel_up_is_one_button64_event() {
        let bytes = wheel_input(
            MouseProtocolMode::AnyMotion,
            MouseProtocolEncoding::Sgr,
            ScrollDirection::Up,
            1,
        );
        assert_eq!(bytes, Some(b"\x1b[<64;1;1M".to_vec()));
    }

    #[test]
    fn no_wheel_when_pane_isnt_tracking_the_mouse() {
        let bytes = wheel_input(
            MouseProtocolMode::None,
            MouseProtocolEncoding::Sgr,
            ScrollDirection::Up,
            1,
        );
        assert_eq!(bytes, None);
    }

    #[test]
    fn x10_wheel_down_uses_the_legacy_byte_encoding() {
        let bytes = wheel_input(
            MouseProtocolMode::Press,
            MouseProtocolEncoding::Default,
            ScrollDirection::Down,
            1,
        );
        // ESC [ M, then 32+button (65) = 97, 32+col (1) = 33, 32+row (1) = 33.
        assert_eq!(bytes, Some(vec![0x1b, b'[', b'M', 97, 33, 33]));
    }
}
