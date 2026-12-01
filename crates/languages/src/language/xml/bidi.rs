use std::sync::Arc;

use crate::{
    EditError, EditorState, RangeSet,
    language::{
        BidiIsolateOptions,
        bidi::{IsolateRanges, Isolation},
        lezer::{ISOLATE, LrPublication},
    },
    view::{MarkDecoration, Viewport},
};

use super::{XmlDocument, XmlNodeKind};

/// Plan XML isolation marks from published viewport syntax and configured
/// node rows. A staged tree or uncovered node does not supply marks.
/// The host supplies the visible ranges and renders the result.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::xml_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}

impl XmlNodeKind {
    /// Whether the pinned XML grammar marks this node for automatic bidi isolation.
    pub const fn isolates_direction(self) -> bool {
        matches!(
            self,
            Self::OpenTag
                | Self::CloseTag
                | Self::SelfClosingTag
                | Self::MismatchedCloseTag
                | Self::AttributeValue
                | Self::Comment
        )
    }
}

impl XmlDocument {
    /// Build opt-in bidi isolation marks over full XML nodes that touch the
    /// visible ranges. A tag and its attribute values can have nested marks.
    /// Default options restrict marks to the pinned RTL line optimization.
    /// All ranges use original UTF-8 bytes. Invalid viewport bounds return
    /// [`EditError::InvalidRange`].
    ///
    /// The host can install the marks in [`crate::view::bidi::BIDI_ISOLATED_RANGES`]
    /// at lowest precedence and use the same marks as outer decorations. It
    /// must refresh the marks after changes to the snapshot, view, or direction.
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self.isolate_ranges.get_or_init(|| {
            IsolateRanges::new(self.nodes().filter_map(|node| {
                let direction = match node.node_type() {
                    Some(row) => row.prop(&ISOLATE).copied().flatten(),
                    None => node.kind().isolates_direction().then_some(Isolation::Auto),
                }?;
                Some((node.range(), direction))
            }))
        });
        ranges.marks(self.text(), self.editor_lines(), viewport, options)
    }
}
