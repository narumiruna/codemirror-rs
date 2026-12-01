use std::ops::Range;

use crate::{
    EditorSelection, EditorState, Transaction,
    commands::{
        CommandResult,
        logical::{ParentQuery, choose_parent, resolve_parent},
    },
    language::line_projection::splits_crlf,
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot},
};

use super::{LrPublication, LrSyntaxNode, SyntaxNode};

/// Expand to a larger non-root node of current C++, Go, Java, Lezer, Rust,
/// XML, or YAML syntax. JSON and mounted syntax have separate command paths.
/// Explicit syntax takes precedence and must match the current text.
/// Viewport queries use only published coverage, without doing parse work.
pub fn select_lr_parent_syntax(
    state: &EditorState,
    explicit: Option<&NativeSyntax>,
) -> CommandResult {
    let tracked = explicit
        .is_none()
        .then(|| attached_language_snapshot(state))
        .flatten();
    if let Some(syntax) = explicit.or_else(|| tracked.as_deref().map(|doc| doc.syntax())) {
        if syntax.text() != state.text() || matches!(syntax, NativeSyntax::Json(_)) {
            return Ok(None);
        }
        let root = match syntax {
            NativeSyntax::Rust(doc) => Some(LrSyntaxNode::rust(doc.root())),
            _ => syntax.lr_editor_root(),
        };
        return match root {
            Some(root) => expand(
                state,
                root,
                LrSyntaxNode::range,
                LrSyntaxNode::children,
                |_| true,
            ),
            None => Ok(None),
        };
    }
    let Some(publication) = state.publication::<LrPublication>() else {
        return Ok(None);
    };
    let output = &publication.output;
    if output.language() == NativeLanguage::Json {
        return Ok(None);
    }
    expand(
        state,
        output.tree.root(),
        SyntaxNode::range,
        SyntaxNode::children,
        |end| output.covers(end, state.text().len()),
    )
}

fn expand<N: Copy, I: IntoIterator<Item = N>>(
    state: &EditorState,
    root: N,
    node_range: impl Fn(N) -> Range<usize>,
    children: impl Fn(N) -> I,
    covered: impl Fn(usize) -> bool,
) -> CommandResult {
    let text = state.text();
    let valid = |span: &Range<usize>| {
        text.is_valid_range(span.clone())
            && covered(span.end)
            && !splits_crlf(text.as_str(), span.start)
            && !splits_crlf(text.as_str(), span.end)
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
                        &node_range,
                        &children,
                        |candidate| valid(&candidate).then_some(candidate),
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
