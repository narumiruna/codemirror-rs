//! Legacy code names from `w3c-keyname` 2.2.8, used by `@codemirror/view`.
//! See `docs/licenses/w3c-keyname.txt`.

pub(super) fn names(code: u16) -> Option<(&'static str, &'static str)> {
    const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
    const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const DIGITS: &str = "0123456789";
    const SHIFT_DIGITS: &str = ")!@#$%^&*(";
    const FUNCTION_KEYS: [&str; 24] = [
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14",
        "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
    ];
    let base = match code {
        65..=90 => {
            let at = usize::from(code - 65);
            return Some((&LOWER[at..=at], &UPPER[at..=at]));
        }
        48..=57 => {
            let at = usize::from(code - 48);
            return Some((&DIGITS[at..=at], &SHIFT_DIGITS[at..=at]));
        }
        96..=105 => {
            let at = usize::from(code - 96);
            &DIGITS[at..=at]
        }
        112..=135 => FUNCTION_KEYS[usize::from(code - 112)],
        8 => "Backspace",
        9 => "Tab",
        10 | 13 => "Enter",
        12 | 144 => "NumLock",
        16 | 160 | 161 => "Shift",
        17 | 162 | 163 => "Control",
        18 | 164 | 165 => "Alt",
        20 => "CapsLock",
        27 => "Escape",
        32 => " ",
        33 => "PageUp",
        34 => "PageDown",
        35 => "End",
        36 => "Home",
        37 => "ArrowLeft",
        38 => "ArrowUp",
        39 => "ArrowRight",
        40 => "ArrowDown",
        44 => "PrintScreen",
        45 => "Insert",
        46 => "Delete",
        91 | 92 => "Meta",
        106 => "*",
        107 => "+",
        108 => ",",
        109 => "-",
        110 => ".",
        111 => "/",
        145 => "ScrollLock",
        59 | 186 => return Some((";", ":")),
        61 | 187 => return Some(("=", "+")),
        188 => return Some((",", "<")),
        173 | 189 => return Some(("-", "_")),
        190 => return Some((".", ">")),
        191 => return Some(("/", "?")),
        192 => return Some(("`", "~")),
        219 => return Some(("[", "{")),
        220 => return Some(("\\", "|")),
        221 => return Some(("]", "}")),
        222 => return Some(("'", "\"")),
        _ => return None,
    };
    Some((base, base))
}

pub(super) fn canonical(name: &str) -> &str {
    match name {
        "Esc" => "Escape",
        "Del" => "Delete",
        "Left" => "ArrowLeft",
        "Up" => "ArrowUp",
        "Right" => "ArrowRight",
        "Down" => "ArrowDown",
        _ => name,
    }
}
