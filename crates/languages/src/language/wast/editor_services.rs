use std::{ops::Range, sync::Arc};

use crate::{
    EditError, EditorSelection, EditorState, RangeSet, Transaction,
    commands::{
        CommandResult,
        logical::{ParentQuery, choose_parent, resolve_parent},
    },
    language::{BidiIsolateOptions, line_projection::splits_crlf},
    language_data::{NativeSyntax, attached_language_snapshot},
    view::{MarkDecoration, Viewport},
};

use super::{WastNode, WastPublication, brackets::indentation_gap};

/// Expand selection using a current WAST attachment. Explicit syntax takes
/// precedence. Viewport queries may expand only inside published coverage.
/// Do not parse or publish a new tree.
pub fn select_wast_parent_syntax(
    state: &EditorState,
    explicit: Option<&NativeSyntax>,
) -> CommandResult {
    let attached;
    let syntax = if let Some(explicit) = explicit {
        Some(explicit)
    } else {
        attached = attached_language_snapshot(state);
        attached.as_deref().map(|attached| attached.syntax())
    };
    if let Some(syntax) = syntax {
        return match syntax {
            NativeSyntax::Wast(doc) if doc.text() == state.text() => {
                expand(state, doc.root(), |_| true)
            }
            _ => Ok(None),
        };
    }
    let Some(publication) = state.publication::<WastPublication>() else {
        return Ok(None);
    };
    expand(state, publication.root(), |at| {
        publication.output.covers(at, state.text().len())
    })
}

fn expand(
    state: &EditorState,
    root: WastNode<'_>,
    covered: impl Fn(usize) -> bool,
) -> CommandResult {
    let valid = |span: &Range<usize>| {
        state.text().is_valid_range(span.clone())
            && covered(span.end)
            && !splits_crlf(state.text().as_str(), span.start)
            && !splits_crlf(state.text().as_str(), span.end)
    };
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
                choose_parent(&span, |side| {
                    resolve_parent(
                        root,
                        ParentQuery {
                            selection: &span,
                            at: span.start,
                            side,
                            include_root: false,
                        },
                        WastNode::range,
                        WastNode::children,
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

/// Return a delimiter gap from covered WAST syntax. Staged trees and tokens
/// ending past published coverage cannot supply a gap.
pub fn viewport_bracket_gap(state: &EditorState, at: usize) -> Option<Range<usize>> {
    let publication = state.publication::<WastPublication>()?;
    let text = state.text();
    indentation_gap(publication.root(), text, at, |pos| {
        publication.output.covers(pos, text.len())
    })
}

/// Plan WAST isolation marks from the published tree. Nodes beyond coverage
/// are excluded. The host supplies geometry and draws the result.
pub fn viewport_bidi_isolate_marks(
    state: &EditorState,
    viewport: &Viewport,
    options: BidiIsolateOptions,
) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
    let Some((publication, lines)) = WastPublication::syntax_lines(state) else {
        return Ok(Arc::new(RangeSet::empty()));
    };
    publication
        .isolate_ranges()
        .marks(state.text(), lines, viewport, options)
}
