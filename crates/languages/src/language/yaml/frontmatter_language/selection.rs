use std::ops::Range;

use crate::{
    Assoc, EditorSelection, EditorState, Transaction,
    commands::{
        CommandResult,
        logical::{ParentResolution, choose_parent},
    },
    language::{
        lezer::{LrPublication, LrSyntaxNode, SyntaxTree},
        line_projection::splits_crlf,
        markdown::markdown_snapshot,
        parent_selection::{PathSite, SyntaxRoot, contains},
        wast::WastPublication,
    },
    language_data::{NativeSyntax, attached_language_snapshot},
};

use super::YamlFrontmatterDocument;

/// Expand selection through a tracked YAML front matter wrapper, including its
/// mounted header and body. Read only the accepted snapshot. Explicit syntax,
/// a whole-document language, or a published viewport tree takes precedence.
pub fn select_yaml_frontmatter_parent_syntax(
    state: &EditorState,
    explicit: Option<&NativeSyntax>,
) -> CommandResult {
    if explicit.is_some()
        || attached_language_snapshot(state).is_some()
        || markdown_snapshot(state).is_some()
        || state.publication::<LrPublication>().is_some()
        || state.publication::<WastPublication>().is_some()
    {
        return Ok(None);
    }
    let snapshot = YamlFrontmatterDocument::state_snapshot(state);
    let Some(doc) = snapshot.as_deref().and_then(Option::as_ref) else {
        return Ok(None);
    };
    let Some(tree) = doc
        .wrapper_tree()
        .ok()
        .filter(|_| doc.text() == state.text())
    else {
        return Ok(None);
    };
    let raw = state.text().as_str();
    let valid = |range: &Range<usize>| {
        state.text().is_valid_range(range.clone())
            && !splits_crlf(raw, range.start)
            && !splits_crlf(raw, range.end)
    };
    let start = state.selection();
    let ranges = start
        .ranges()
        .iter()
        .map(|&range| {
            let span = range.range();
            if !valid(&span) {
                return range;
            }
            choose_parent(&span, |side| resolve(doc, tree, &span, side, valid))
                .map_or(range, |target| {
                    EditorSelection::undirectional_range(target.start, target.end)
                })
        })
        .collect();
    let selection = EditorSelection::new(ranges, start.main_index())?;
    Ok((&selection != start).then(|| {
        Transaction::default()
            .with_selection(selection)
            .with_user_event("select")
            .with_scroll_into_view()
    }))
}

fn resolve(
    doc: &YamlFrontmatterDocument,
    tree: &SyntaxTree,
    span: &Range<usize>,
    side: Assoc,
    valid: impl Fn(&Range<usize>) -> bool,
) -> ParentResolution {
    let at = span.start;
    let contains = |candidate: &Range<usize>| contains(at, side, candidate);
    let mut node = tree.root();
    let mut path = Vec::new();
    while let Some(child) = node.children().find(|child| contains(&child.range())) {
        path.push(child.range());
        node = child;
    }
    let raw = node.range();
    // The raw tree can start a mount at the LF of CRLF. The native mount
    // starts one byte later and cannot be queried in the gap.
    let matches_mount = |mount: Range<usize>| {
        contains(&mount)
            && (raw.start == mount.start
                || raw.start + 1 == mount.start && splits_crlf(doc.text().as_str(), raw.start))
            && (raw.end == mount.end
                || node.name() == "Body" && doc.pending.is_some() && mount.end < raw.end)
    };
    let child = match node.name() {
        "FrontmatterContent" => doc.frontmatter().and_then(|front| {
            let root = LrSyntaxNode::yaml(front.yaml().service_root()?);
            matches_mount(root.range()).then_some((SyntaxRoot::Lr(root), 0))
        }),
        "Body" if matches_mount(doc.body_range()) => {
            SyntaxRoot::from_syntax(doc.body()).map(|root| (root, doc.body_start))
        }
        _ => None,
    };
    if let Some((root, origin)) = child {
        let project = |range: Range<usize>| origin + range.start..origin + range.end;
        let (inner, _) = root.path(&project, &contains, PathSite::Standalone(at - origin, side));
        if !inner.is_empty() {
            // The wrapper grammar replaces Body and FrontmatterContent; it
            // does not add either raw node above the mounted root.
            path.pop();
            path.extend(inner);
        }
    }
    let leaf = path
        .iter()
        .rev()
        .find(|range| valid(range))
        .cloned()
        .or_else(|| Some(tree.root().range()));
    let larger = path
        .into_iter()
        .rev()
        .find(|range| valid(range) && range.start <= at && span.end <= range.end && range != span);
    ParentResolution { leaf, larger }
}
