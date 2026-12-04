use std::ops::Range;

use crate::{
    Assoc, EditError, EditorSelection, EditorState, Transaction,
    commands::{
        CommandResult,
        logical::{ParentResolution, choose_parent},
    },
    language::{
        lezer::{LrPublication, UnitNode, select_unit_parent, select_unit_parent_by},
        line_projection::splits_crlf,
        parent_selection::{PathSite, SyntaxRoot, contains, next_layer},
        sass::SassDialect,
        wast::WastPublication,
    },
    language_data::{NativeSyntax, attached_language_snapshot},
    utf16,
};

use super::{
    MarkdownDocument, MarkdownMount, MarkdownUnitNode, MarkdownUnitSyntax, markdown_snapshot,
    markdown_syntax_utf16, unit_html::overlay_on_outer_stack,
};

/// Expand each selection through published Markdown and mounted nodes in
/// exact UTF-16 units. This command does not parse.
pub fn select_markdown_parent_syntax_utf16(
    state: &utf16::EditorState,
) -> Result<Option<utf16::TransactionPlan>, EditError> {
    let Some(syntax) = markdown_syntax_utf16(state)? else {
        return Ok(None);
    };
    if syntax.code_overlays().is_empty()
        && syntax
            .html_overlays()
            .map_or(true, |overlays| overlays.is_empty())
    {
        return select_unit_parent(
            state,
            syntax.root(),
            MarkdownUnitNode::range,
            MarkdownUnitNode::children,
        );
    }
    select_unit_parent_by(state, |span, side| resolve_unit_parent(&syntax, span, side))
}

fn resolve_unit_parent(
    syntax: &MarkdownUnitSyntax,
    span: &Range<usize>,
    side: Assoc,
) -> ParentResolution {
    let at = span.start;
    let root = syntax.root();
    let mut host = std::iter::successors(Some(root), |node| {
        node.children()
            .find(|child| contains(at, side, &child.range()))
    })
    .skip(1)
    .map(MarkdownUnitNode::range)
    .collect();
    let owned = syntax.mounted_root_at(at, Some(side));
    let mut inner = owned
        .or_else(|| {
            syntax
                .code_on_outer_stack(at, Some(side))
                .map(|code| UnitNode::unmounted(code.root_in_source()))
        })
        .or_else(|| overlay_on_outer_stack(syntax, at, Some(side)).map(UnitNode::markdown_html))
        .map_or_else(Vec::new, |root| {
            root.parent_stack(at, side, span.is_empty())
                .into_iter()
                .rev()
                .map(UnitNode::range)
                .collect()
        });
    let mut result = ParentResolution::default();
    while let Some(range) = next_layer(&mut host, &mut inner, owned.is_some()) {
        result.leaf.get_or_insert_with(|| range.clone());
        if range.start <= span.start && range.end >= span.end && range != *span {
            result.larger = Some(range);
            break;
        }
    }
    result.leaf.get_or_insert_with(|| root.range());
    result
}

/// Expand each range through Markdown and supported mounted syntax nodes.
/// This includes the stock JavaScript and CSS children of mounted HTML. Leave
/// ranges in unsupported mounts unchanged. Explicit Markdown syntax has no
/// mounts and must match the current text. Return no transaction when no range
/// expands. Do not parse new syntax.
pub fn select_markdown_parent_syntax(
    state: &EditorState,
    explicit: Option<&NativeSyntax>,
) -> CommandResult {
    let snapshot;
    let (doc, snapshot) = match explicit {
        Some(NativeSyntax::Markdown(doc)) if doc.text() == state.text() => (doc, None),
        Some(_) => return Ok(None),
        None => {
            if attached_language_snapshot(state).is_some()
                || state.publication::<LrPublication>().is_some()
                || state.publication::<WastPublication>().is_some()
            {
                return Ok(None);
            }
            snapshot = markdown_snapshot(state);
            let Some(snapshot) = snapshot.as_deref() else {
                return Ok(None);
            };
            let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
                return Ok(None);
            };
            (doc, Some(snapshot))
        }
    };
    let valid = |span: &Range<usize>| {
        state.text().is_valid_range(span.clone())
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
                let mount = snapshot.and_then(|snapshot| {
                    snapshot.markdown_mounts().find(|mount| {
                        let bounds = mount.source_map().bounds();
                        bounds.contains(&span.start) || bounds.end == span.start
                    })
                });
                let mounted = match mount {
                    Some(mount) => {
                        let Some(root) = SyntaxRoot::from_syntax(mount.syntax()) else {
                            return range;
                        };
                        Some((mount, root))
                    }
                    None => None,
                };
                choose_parent(&span, |side| resolve(doc, mounted, &span, side, valid))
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

fn resolve(
    doc: &MarkdownDocument,
    mounted: Option<(&MarkdownMount, SyntaxRoot<'_>)>,
    span: &Range<usize>,
    side: Assoc,
    valid: impl Fn(&Range<usize>) -> bool,
) -> ParentResolution {
    let at = span.start;
    let mut host: Vec<_> = doc
        .path(at, side == Assoc::Before)
        .skip(1)
        .map(|(node, _)| node.range())
        .collect();
    let (mut inner, inner_first) = mounted.map_or_else(
        || (Vec::new(), false),
        |(mount, root)| {
            let map = mount.source_map();
            let end_before_gap = matches!(mount.syntax(), NativeSyntax::Html(_) | NativeSyntax::Angular(_) | NativeSyntax::Vue(_))
                || matches!(mount.syntax(), NativeSyntax::Sass(doc) if doc.dialect() == SassDialect::Indented);
            let project = |range: Range<usize>| {
                // An indented Sass block or an HTML script can end before
                // the excluded markup on the next source line.
                let end_side = if end_before_gap && !range.is_empty() { Assoc::Before } else { Assoc::After };
                map.source_offset(range.start)..map.source_offset_with_side(range.end, end_side)
            };
            let contains = |range: &Range<usize>| contains(at, side, range);
            let local = map.segment_at(at, side).map(|(range, start)| (start + at - range.start, side));
            let (inner, terminal_overlay) = root.path(&project, &contains, PathSite::Mounted(local));
            if terminal_overlay {
                host.clear();
            }
            let inner_first = !inner.is_empty() && local.is_some();
            (inner, inner_first)
        },
    );
    let mut result = ParentResolution::default();
    while let Some(next) = next_layer(&mut host, &mut inner, inner_first) {
        if !valid(&next) {
            continue;
        }
        result.leaf.get_or_insert_with(|| next.clone());
        if next.start <= span.start && span.end <= next.end && next != *span {
            result.larger = Some(next);
            break;
        }
    }
    result.leaf.get_or_insert_with(|| doc.root().range());
    result
}
