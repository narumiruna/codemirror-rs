use std::{ops::Range, sync::Arc};

use crate::{
    EditError, EditorState, RangeSet,
    language::{
        BidiIsolateOptions,
        bidi::{IsolateRanges, Isolation},
        lezer::{ISOLATE, LrPublication},
    },
    view::{MarkDecoration, Viewport},
};

use super::YamlDocument;

/// Plan YAML isolation marks from the published viewport tree and its
/// configured rows. A private stage or uncovered node cannot supply a mark.
/// The host supplies visible ranges and renders the result.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::yaml_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}

pub(super) fn isolate_direction(name: &str) -> Option<Isolation> {
    matches!(name, "Literal" | "QuotedLiteral" | "Comment").then_some(Isolation::Auto)
}

impl YamlDocument {
    /// Build bidirectional isolation marks for the selected YAML syntax.
    /// Configured grammar rows can set, replace, or remove directions. Local
    /// fallback nodes use stock isolation rules. The viewport selects whole
    /// nodes. Default options limit marks to RTL line ranges. Ranges use
    /// original UTF-8 bytes, including for front matter.
    /// An invalid viewport returns [`EditError::InvalidRange`].
    /// This query does not install an extension or paint the marks.
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self
            .isolate_ranges
            .get_or_init(|| IsolateRanges::new(self.isolate_nodes().into_iter()));
        ranges.marks(self.text(), self.syntax_lines(), viewport, options)
    }

    pub(super) fn isolate_nodes(&self) -> Vec<(Range<usize>, Isolation)> {
        let mut isolates = Vec::new();
        let mut pending = vec![self.root()];
        while let Some(node) = pending.pop() {
            let direction = match node.term() {
                Some(term) => self
                    .node_type(term)
                    .and_then(|row| row.prop(&ISOLATE))
                    .copied()
                    .flatten(),
                None => isolate_direction(node.kind().name()),
            };
            if let Some(direction) = direction {
                isolates.push((node.range(), direction));
            }
            pending.extend(node.children().iter().rev());
        }
        // Recovered or skipped nodes can overlap their siblings.
        isolates.sort_by_key(|(range, _)| range.start);
        isolates
    }
}
