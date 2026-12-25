//! US keyboard layout: which key makes which character.
//!
//! Hyprland reports key codes, which say which physical key moved, not which
//! character came out. This table turns one into the other for the US layout
//! only. The codes are XKB ones, as `input.keyboard.key` gives them.

pub const TABLE: &[(u8, char, char)] = &[
    (38, 'a', 'A'),
    (56, 'b', 'B'),
    (54, 'c', 'C'),
    (40, 'd', 'D'),
    (26, 'e', 'E'),
    (41, 'f', 'F'),
    (42, 'g', 'G'),
    (43, 'h', 'H'),
    (31, 'i', 'I'),
    (44, 'j', 'J'),
    (45, 'k', 'K'),
    (46, 'l', 'L'),
    (58, 'm', 'M'),
    (57, 'n', 'N'),
    (32, 'o', 'O'),
    (33, 'p', 'P'),
    (24, 'q', 'Q'),
    (27, 'r', 'R'),
    (39, 's', 'S'),
    (28, 't', 'T'),
    (30, 'u', 'U'),
    (55, 'v', 'V'),
    (25, 'w', 'W'),
    (53, 'x', 'X'),
    (29, 'y', 'Y'),
    (52, 'z', 'Z'),
    (10, '1', '!'),
    (11, '2', '@'),
    (12, '3', '#'),
    (13, '4', '$'),
    (14, '5', '%'),
    (15, '6', '^'),
    (16, '7', '&'),
    (17, '8', '*'),
    (18, '9', '('),
    (19, '0', ')'),
    (20, '-', '_'),
    (21, '=', '+'),
    (34, '[', '{'),
    (35, ']', '}'),
    (51, '\\', '|'),
    (47, ';', ':'),
    (48, '\'', '"'),
    (49, '`', '~'),
    (59, ',', '<'),
    (60, '.', '>'),
    (61, '/', '?'),
    (65, ' ', ' '),
];

/// Whether a character can be part of a trigger.
pub fn can_type(c: char) -> bool {
    TABLE.iter().any(|(_, a, b)| *a == c || *b == c)
}
