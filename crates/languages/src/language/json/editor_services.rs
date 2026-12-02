use std::{ops::Range, sync::Arc};

use crate::{
    Assoc, EditError, EditorSelection, EditorState, RangeSet, Transaction,
    commands::{
        CommandResult,
        logical::{ParentQuery, choose_parent, resolve_parent},
    },
    language::{BidiIsolateOptions, lezer::LrPublication},
    language_data::{NativeSyntax, attached_language_snapshot},
    view::{MarkDecoration, Viewport},
};

use super::{JsonDocument, JsonNode};

impl JsonDocument {
    /// Test CodeMirror's 50-unit margin before folding an unfinished node in a
    /// viewport tree. Only recorded raw CRLF endings count as one unit. A
    /// literal CR next to a stored LF still counts as content.
    pub(in crate::language) fn fold_tail_exceeds_window(&self, end: usize) -> bool {
        let text = self.text();
        let Some(tail) = text.slice(end..self.root().range().end) else {
            return false;
        };
        let mut units = 0;
        for (offset, ch) in tail.char_indices() {
            if ch == '\r' && text.splits_raw_crlf(end + offset + 1) {
                continue;
            }
            units += ch.len_utf16();
            if units > 50 {
                return true;
            }
        }
        false
    }
}

/// Expand the selection using current JSON syntax. Explicit syntax takes
/// precedence. A viewport parse can expand inside its published prefix, but
/// cannot select an endpoint outside that coverage. This does no parse work.
pub fn select_json_parent_syntax(
    state: &EditorState,
    explicit: Option<&NativeSyntax>,
) -> CommandResult {
    if let Some(syntax) = explicit {
        return select_from_syntax(state, syntax);
    }
    if let Some(attached) = attached_language_snapshot(state) {
        return select_from_syntax(state, attached.syntax());
    }
    let Some((doc, output)) = LrPublication::json_document(state) else {
        return Ok(None);
    };
    expand(state, doc, |at| output.covers(at, state.text().len()))
}

fn select_from_syntax(state: &EditorState, syntax: &NativeSyntax) -> CommandResult {
    match syntax {
        NativeSyntax::Json(doc) if doc.text() == state.text() => expand(state, doc, |_| true),
        _ => Ok(None),
    }
}

fn expand(
    state: &EditorState,
    doc: &JsonDocument,
    covered: impl Fn(usize) -> bool,
) -> CommandResult {
    let text = state.text();
    let boundary = |at| covered(at) && text.is_char_boundary(at) && !text.splits_raw_crlf(at);
    let valid = |range: &Range<usize>| boundary(range.start) && boundary(range.end);
    let start = state.selection();
    let selection = EditorSelection::new(
        start
            .ranges()
            .iter()
            .map(|&range| {
                let span = range.range();
                if !valid(&span) {
                    return range;
                }
                choose_parent(&span, |side: Assoc| {
                    resolve_parent(
                        doc.root(),
                        ParentQuery {
                            selection: &span,
                            at: span.start,
                            side,
                            include_root: false,
                        },
                        JsonNode::range,
                        JsonNode::children,
                        |range| valid(&range).then_some(range),
                    )
                })
                .map_or(range, |parent| {
                    EditorSelection::undirectional_range(parent.start, parent.end)
                })
            })
            .collect(),
        start.main_index(),
    )?;
    Ok((&selection != start).then(|| {
        Transaction::default()
            .with_selection(selection)
            .with_user_event("select")
            .with_scroll_into_view()
    }))
}

/// Plan JSON isolation marks from the current published viewport syntax.
/// Return an empty set without a publication. Never mark a node past the
/// published prefix. This does not install isolation or measure the viewport.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((doc, output)) = LrPublication::json_document(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    output.covered_bidi_marks(doc.bidi_isolate_marks(viewport, options))
}
