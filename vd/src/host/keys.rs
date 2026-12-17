//! Keys from devices: DOM `KeyboardEvent.code` names to Linux evdev key codes (what libei
//! sends; the computer's own keyboard layout then decides the character), and characters
//! from on-screen keyboards to the key presses that type them on a US layout.

/// evdev code (linux/input-event-codes.h) for a DOM `code`.
pub fn evdev(code: &str) -> Option<u32> {
    let c = match code {
        "Escape" => 1,
        "Digit1" => 2,
        "Digit2" => 3,
        "Digit3" => 4,
        "Digit4" => 5,
        "Digit5" => 6,
        "Digit6" => 7,
        "Digit7" => 8,
        "Digit8" => 9,
        "Digit9" => 10,
        "Digit0" => 11,
        "Minus" => 12,
        "Equal" => 13,
        "Backspace" => 14,
        "Tab" => 15,
        "KeyQ" => 16,
        "KeyW" => 17,
        "KeyE" => 18,
        "KeyR" => 19,
        "KeyT" => 20,
        "KeyY" => 21,
        "KeyU" => 22,
        "KeyI" => 23,
        "KeyO" => 24,
        "KeyP" => 25,
        "BracketLeft" => 26,
        "BracketRight" => 27,
        "Enter" => 28,
        "ControlLeft" => 29,
        "KeyA" => 30,
        "KeyS" => 31,
        "KeyD" => 32,
        "KeyF" => 33,
        "KeyG" => 34,
        "KeyH" => 35,
        "KeyJ" => 36,
        "KeyK" => 37,
        "KeyL" => 38,
        "Semicolon" => 39,
        "Quote" => 40,
        "Backquote" => 41,
        "ShiftLeft" => 42,
        "Backslash" => 43,
        "KeyZ" => 44,
        "KeyX" => 45,
        "KeyC" => 46,
        "KeyV" => 47,
        "KeyB" => 48,
        "KeyN" => 49,
        "KeyM" => 50,
        "Comma" => 51,
        "Period" => 52,
        "Slash" => 53,
        "ShiftRight" => 54,
        "NumpadMultiply" => 55,
        "AltLeft" => 56,
        "Space" => 57,
        "CapsLock" => 58,
        "F1" => 59,
        "F2" => 60,
        "F3" => 61,
        "F4" => 62,
        "F5" => 63,
        "F6" => 64,
        "F7" => 65,
        "F8" => 66,
        "F9" => 67,
        "F10" => 68,
        "NumLock" => 69,
        "ScrollLock" => 70,
        "Numpad7" => 71,
        "Numpad8" => 72,
        "Numpad9" => 73,
        "NumpadSubtract" => 74,
        "Numpad4" => 75,
        "Numpad5" => 76,
        "Numpad6" => 77,
        "NumpadAdd" => 78,
        "Numpad1" => 79,
        "Numpad2" => 80,
        "Numpad3" => 81,
        "Numpad0" => 82,
        "NumpadDecimal" => 83,
        "IntlBackslash" => 86,
        "F11" => 87,
        "F12" => 88,
        "IntlRo" => 89,
        "NumpadEnter" => 96,
        "ControlRight" => 97,
        "NumpadDivide" => 98,
        "PrintScreen" => 99,
        "AltRight" => 100,
        "Home" => 102,
        "ArrowUp" => 103,
        "PageUp" => 104,
        "ArrowLeft" => 105,
        "ArrowRight" => 106,
        "End" => 107,
        "ArrowDown" => 108,
        "PageDown" => 109,
        "Insert" => 110,
        "Delete" => 111,
        "AudioVolumeMute" => 113,
        "AudioVolumeDown" => 114,
        "AudioVolumeUp" => 115,
        "NumpadEqual" => 117,
        "Pause" => 119,
        "NumpadComma" => 121,
        "IntlYen" => 124,
        "MetaLeft" => 125,
        "MetaRight" => 126,
        "ContextMenu" => 127,
        "MediaPlayPause" => 164,
        "MediaTrackPrevious" => 165,
        "MediaTrackNext" => 163,
        "MediaStop" => 166,
        "F13" => 183,
        "F14" => 184,
        "F15" => 185,
        "F16" => 186,
        "F17" => 187,
        "F18" => 188,
        "F19" => 189,
        "F20" => 190,
        _ => return None,
    };
    Some(c)
}

pub const LEFT_SHIFT: u32 = 42;

/// The key (and whether Shift is held) that types `c` on a US layout. Newline is Enter,
/// tab is Tab. Characters outside the layout give `None`.
pub fn for_char(c: char) -> Option<(u32, bool)> {
    const ROW: [(&str, &str, &str); 4] = [
        ("`1234567890-=", "~!@#$%^&*()_+", "Backquote Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal"),
        ("qwertyuiop[]\\", "QWERTYUIOP{}|", "KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Backslash"),
        ("asdfghjkl;'", "ASDFGHJKL:\"", "KeyA KeyS KeyD KeyF KeyG KeyH KeyJ KeyK KeyL Semicolon Quote"),
        ("zxcvbnm,./", "ZXCVBNM<>?", "KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash"),
    ];
    match c {
        ' ' => return Some((57, false)),
        '\n' | '\r' => return Some((28, false)),
        '\t' => return Some((15, false)),
        _ => {}
    }
    for (plain, shifted, codes) in ROW {
        let codes: Vec<&str> = codes.split(' ').collect();
        if let Some(i) = plain.chars().position(|p| p == c) {
            return evdev(codes[i]).map(|k| (k, false));
        }
        if let Some(i) = shifted.chars().position(|p| p == c) {
            return evdev(codes[i]).map(|k| (k, true));
        }
    }
    // Typographic quotes and dashes iOS puts in by itself ("smart punctuation").
    match c {
        '‘' | '’' => for_char('\''),
        '“' | '”' => for_char('"'),
        '–' | '—' => for_char('-'),
        '…' => None,
        _ => None,
    }
}

/// evdev mouse button for a DOM `MouseEvent.button`.
pub fn button(b: u8) -> Option<u32> {
    match b {
        0 => Some(0x110), // BTN_LEFT
        1 => Some(0x112), // BTN_MIDDLE
        2 => Some(0x111), // BTN_RIGHT
        3 => Some(0x113), // BTN_SIDE (back)
        4 => Some(0x114), // BTN_EXTRA (forward)
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        assert_eq!(evdev("KeyA"), Some(30));
        assert_eq!(evdev("Enter"), Some(28));
        assert_eq!(evdev("MetaLeft"), Some(125));
        assert_eq!(evdev("ArrowDown"), Some(108));
        assert_eq!(evdev("Nope"), None);
    }

    #[test]
    fn characters() {
        assert_eq!(for_char('a'), Some((30, false)));
        assert_eq!(for_char('A'), Some((30, true)));
        assert_eq!(for_char('1'), Some((2, false)));
        assert_eq!(for_char('!'), Some((2, true)));
        assert_eq!(for_char('?'), Some((53, true)));
        assert_eq!(for_char('|'), Some((43, true)));
        assert_eq!(for_char(' '), Some((57, false)));
        assert_eq!(for_char('\n'), Some((28, false)));
        assert_eq!(for_char('’'), Some((40, false)));
        assert_eq!(for_char('é'), None);
    }

    #[test]
    fn buttons() {
        assert_eq!(button(0), Some(0x110));
        assert_eq!(button(2), Some(0x111));
        assert_eq!(button(9), None);
    }
}
