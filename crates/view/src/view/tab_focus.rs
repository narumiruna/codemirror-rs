//! Tab focus policy from CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt`.

use std::time::Duration;

use super::keymap::KeyEvent;

/// Whether Tab and Shift+Tab bypass the editor and use the host's focus order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TabFocusMode {
    #[default]
    Disabled,
    Enabled,
    /// Use the same monotonic clock as [`super::events::HostEvent::keydown`].
    /// The deadline is inclusive; another nonmodifier key can end it early.
    Until(Duration),
}

impl TabFocusMode {
    pub(super) fn configure(&mut self, mode: Option<Self>) {
        *self = match mode {
            Some(Self::Until(_)) if *self == Self::Enabled => return,
            Some(mode) => mode,
            None if *self == Self::Disabled => Self::Enabled,
            None => Self::Disabled,
        };
    }

    pub(super) fn bypass(&mut self, key: FocusKey, time: Duration) -> bool {
        if key == FocusKey::Tab
            && match *self {
                Self::Enabled => true,
                Self::Until(deadline) => time <= deadline,
                Self::Disabled => false,
            }
        {
            return true;
        }
        if matches!(*self, Self::Until(_)) && matches!(key, FocusKey::Tab | FocusKey::Other) {
            *self = Self::Disabled;
        }
        false
    }

    pub(super) fn unhandled_key(&mut self, key: FocusKey, time: Duration) {
        if key == FocusKey::Escape {
            self.configure(Some(Self::Until(
                time.saturating_add(Duration::from_secs(2)),
            )));
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum FocusKey {
    Tab,
    Escape,
    Modifier,
    Other,
}

impl From<KeyEvent<'_>> for FocusKey {
    fn from(key: KeyEvent<'_>) -> Self {
        match key.name {
            "Tab" => Self::Tab,
            "Escape" => Self::Escape,
            "AltGraph" | "CapsLock" => Self::Modifier,
            _ if key.modifier_only => Self::Modifier,
            _ => Self::Other,
        }
    }
}
