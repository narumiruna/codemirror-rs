use std::sync::Arc;

use crate::{ConfigurationError, utf16::EditorState};

use super::{Side, Utf16Chunk, Utf16MergeSession, Utf16UnifiedMerge, unified_merge_state_utf16};

/// Read the merge context of a native pane or standalone editor. A pane
/// belongs to a session, not to an `EditorState` identity: two views can
/// share a state. Use `Pane` when querying a mounted side-by-side editor.
#[derive(Debug)]
pub enum Utf16MergeContext<'a> {
    Pane(&'a Utf16MergeSession, Side),
    Unified(Arc<Utf16UnifiedMerge>),
    Plain,
}

impl<'a> Utf16MergeContext<'a> {
    /// Resolve a standalone editor (plain or unified).
    pub fn standalone(state: &EditorState) -> Result<Self, ConfigurationError> {
        Ok(unified_merge_state_utf16(state)?.map_or(Self::Plain, Self::Unified))
    }

    /// None without merge; Some with a possibly empty chunk list otherwise.
    /// The 6.13.0 runtime reports side B for a unified editor.
    pub fn chunks(&self) -> Option<(&[Utf16Chunk], Side)> {
        match self {
            Self::Plain => None,
            Self::Unified(merge) => Some((merge.chunks(), Side::B)),
            Self::Pane(merge, side) => Some((merge.chunks(), *side)),
        }
    }

    /// Current editor states in A, B order from either pane. A standalone
    /// editor, including a unified editor, does not have a sibling.
    pub fn siblings(&self) -> Option<[&'a EditorState; 2]> {
        match self {
            Self::Pane(merge, _) => Some([merge.state(Side::A), merge.state(Side::B)]),
            _ => None,
        }
    }
}
