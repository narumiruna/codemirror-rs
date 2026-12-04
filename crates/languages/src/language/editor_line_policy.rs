use crate::{Text, language::line_projection::NormalizedInput};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EditorLinePolicy {
    Default,
    Explicit,
    ExplicitLf,
}

impl EditorLinePolicy {
    pub(crate) fn for_editor(separator: Option<&str>) -> Self {
        match separator {
            None | Some("") => Self::Default,
            Some("\n") => Self::ExplicitLf,
            _ => Self::Explicit,
        }
    }

    pub(crate) fn from_lone_cr_breaks(lone_cr_breaks: bool) -> Self {
        if lone_cr_breaks {
            Self::Default
        } else {
            Self::Explicit
        }
    }

    pub(crate) fn lone_cr_breaks(self) -> bool {
        self == Self::Default
    }

    pub(crate) fn input(self, text: &Text) -> NormalizedInput<'_> {
        if self == Self::ExplicitLf && !text.has_explicit_lines() {
            // Preserve CR for syntax, without changing native CRLF geometry.
            NormalizedInput {
                text: text.as_str().into(),
                offsets: Default::default(),
            }
        } else {
            NormalizedInput::for_text(text, self.lone_cr_breaks())
        }
    }
}
