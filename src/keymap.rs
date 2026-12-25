//! US keyboard layout: which key makes which character, and the reverse.
//!
//! omamacro reads raw key codes, which say which physical key moved, not
//! which character came out. This table turns one into the other for the US
//! layout only.

use evdev::KeyCode;

const TABLE: &[(KeyCode, char, char)] = &[
    (KeyCode::KEY_A, 'a', 'A'),
    (KeyCode::KEY_B, 'b', 'B'),
    (KeyCode::KEY_C, 'c', 'C'),
    (KeyCode::KEY_D, 'd', 'D'),
    (KeyCode::KEY_E, 'e', 'E'),
    (KeyCode::KEY_F, 'f', 'F'),
    (KeyCode::KEY_G, 'g', 'G'),
    (KeyCode::KEY_H, 'h', 'H'),
    (KeyCode::KEY_I, 'i', 'I'),
    (KeyCode::KEY_J, 'j', 'J'),
    (KeyCode::KEY_K, 'k', 'K'),
    (KeyCode::KEY_L, 'l', 'L'),
    (KeyCode::KEY_M, 'm', 'M'),
    (KeyCode::KEY_N, 'n', 'N'),
    (KeyCode::KEY_O, 'o', 'O'),
    (KeyCode::KEY_P, 'p', 'P'),
    (KeyCode::KEY_Q, 'q', 'Q'),
    (KeyCode::KEY_R, 'r', 'R'),
    (KeyCode::KEY_S, 's', 'S'),
    (KeyCode::KEY_T, 't', 'T'),
    (KeyCode::KEY_U, 'u', 'U'),
    (KeyCode::KEY_V, 'v', 'V'),
    (KeyCode::KEY_W, 'w', 'W'),
    (KeyCode::KEY_X, 'x', 'X'),
    (KeyCode::KEY_Y, 'y', 'Y'),
    (KeyCode::KEY_Z, 'z', 'Z'),
    (KeyCode::KEY_1, '1', '!'),
    (KeyCode::KEY_2, '2', '@'),
    (KeyCode::KEY_3, '3', '#'),
    (KeyCode::KEY_4, '4', '$'),
    (KeyCode::KEY_5, '5', '%'),
    (KeyCode::KEY_6, '6', '^'),
    (KeyCode::KEY_7, '7', '&'),
    (KeyCode::KEY_8, '8', '*'),
    (KeyCode::KEY_9, '9', '('),
    (KeyCode::KEY_0, '0', ')'),
    (KeyCode::KEY_MINUS, '-', '_'),
    (KeyCode::KEY_EQUAL, '=', '+'),
    (KeyCode::KEY_LEFTBRACE, '[', '{'),
    (KeyCode::KEY_RIGHTBRACE, ']', '}'),
    (KeyCode::KEY_BACKSLASH, '\\', '|'),
    (KeyCode::KEY_SEMICOLON, ';', ':'),
    (KeyCode::KEY_APOSTROPHE, '\'', '"'),
    (KeyCode::KEY_GRAVE, '`', '~'),
    (KeyCode::KEY_COMMA, ',', '<'),
    (KeyCode::KEY_DOT, '.', '>'),
    (KeyCode::KEY_SLASH, '/', '?'),
    (KeyCode::KEY_SPACE, ' ', ' '),
];

/// The character a key press makes. `caps` only flips letters, as Caps Lock does.
pub fn to_char(key: KeyCode, shift: bool, caps: bool) -> Option<char> {
    let (_, lower, upper) = TABLE.iter().find(|(k, _, _)| *k == key)?;
    let upper_wanted = if lower.is_ascii_alphabetic() {
        shift ^ caps
    } else {
        shift
    };
    Some(if upper_wanted { *upper } else { *lower })
}

/// The key, and whether Shift is needed, to type a character.
pub fn from_char(c: char) -> Option<(KeyCode, bool)> {
    match c {
        '\n' => return Some((KeyCode::KEY_ENTER, false)),
        '\t' => return Some((KeyCode::KEY_TAB, false)),
        _ => {}
    }
    TABLE.iter().find_map(|(k, lower, upper)| {
        if *lower == c {
            Some((*k, false))
        } else if *upper == c {
            Some((*k, true))
        } else {
            None
        }
    })
}

/// Every key omamacro's own virtual keyboard may press.
pub fn output_keys() -> Vec<KeyCode> {
    let mut keys: Vec<KeyCode> = TABLE.iter().map(|(k, _, _)| *k).collect();
    keys.extend([
        KeyCode::KEY_ENTER,
        KeyCode::KEY_TAB,
        KeyCode::KEY_BACKSPACE,
        KeyCode::KEY_LEFTSHIFT,
    ]);
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for c in "rdate 2026-12-24 164846 - {Comment) ~!@#$%^&*()_+|:\"<>?".chars() {
            let (key, shift) = from_char(c).unwrap_or_else(|| panic!("no key for {c:?}"));
            assert_eq!(to_char(key, shift, false), Some(c));
        }
    }

    #[test]
    fn caps_lock_flips_letters_only() {
        assert_eq!(to_char(KeyCode::KEY_A, false, true), Some('A'));
        assert_eq!(to_char(KeyCode::KEY_A, true, true), Some('a'));
        assert_eq!(to_char(KeyCode::KEY_1, false, true), Some('1'));
    }

    #[test]
    fn unknown_characters_have_no_key() {
        assert_eq!(from_char('é'), None);
    }
}
