use crate::view::keymap::{KeyEvent, KeyModifiers, KeyPlatform};

pub(crate) fn assigned_keys<I: Iterator<Item = u8>>(
    names: impl Iterator<Item = I>,
) -> impl Iterator<Item = Option<char>> {
    let mut used = [false; 26];
    names.map(move |mut name| {
        name.find(|byte| {
            byte.is_ascii_alphabetic()
                && !std::mem::replace(
                    &mut used[usize::from(byte.to_ascii_lowercase() - b'a')],
                    true,
                )
        })
        .map(char::from)
    })
}

pub(crate) enum Movement {
    Up,
    Down,
    Home,
    End,
}
impl Movement {
    pub(crate) fn target(self, index: usize, len: usize) -> usize {
        match self {
            Self::Up => index.checked_sub(1).unwrap_or(len - 1),
            Self::Down => (index + 1) % len,
            Self::Home => 0,
            Self::End => len - 1,
        }
    }
}

pub(crate) enum PanelKey {
    Close,
    Focus,
    Move(Movement),
    Access(char),
}
impl PanelKey {
    pub(crate) fn from_event(event: KeyEvent<'_>) -> Option<Self> {
        let m = event.modifiers;
        if m.control || m.alt || m.meta || event.modifier_only {
            return None;
        }
        Some(match event.base_name.unwrap_or(event.name) {
            "Escape" => Self::Close,
            "Enter" => Self::Focus,
            "ArrowUp" | "PageUp" => Self::Move(Movement::Up),
            "ArrowDown" | "PageDown" => Self::Move(Movement::Down),
            "Home" => Self::Move(Movement::Home),
            "End" => Self::Move(Movement::End),
            name => match name.as_bytes() {
                [b] if b.is_ascii_alphabetic() => Self::Access(char::from(*b)),
                _ => return None,
            },
        })
    }
}

pub(crate) fn legacy_event(code: u16, modifiers: KeyModifiers) -> Option<KeyEvent<'static>> {
    // Unlike the editor keymap, the panel doesn't match aliases (e.g. 10 for Enter).
    matches!(code, 13 | 27 | 33..=36 | 38 | 40 | 65..=90)
        .then(|| KeyEvent::from_legacy_key_code(None, code, modifiers, KeyPlatform::Other))
}
