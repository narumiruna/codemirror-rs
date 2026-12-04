use std::{ops::Range, sync::LazyLock};

use regex::Regex;

use crate::{EditError, EditorState, Transaction, utf16};

use super::{
    MarkdownDocument, MarkdownNode, MarkdownSyntaxSource, MarkdownUnitNode, MarkdownUnitSyntax,
};

/// Wrap the main Markdown selection as in CodeMirror's `pasteURLAsLink`.
///
/// Pass the clipboard's plain text and a Markdown parse of the current state.
/// A raw CRLF break has no interior position, but a content CR before a
/// stored LF remains selectable. This only builds a text edit. It does not
/// validate or open the link target. The caller controls whether paste is
/// enabled, including in read-only views.
pub fn paste_url_as_link(
    document: &MarkdownDocument,
    state: &EditorState,
    clipboard: &str,
) -> Option<Transaction> {
    let selection = state.selection().main().range();
    if selection.is_empty() {
        return None;
    }
    let prefix = url_prefix(|prefix| clipboard.starts_with(prefix))?;

    let text = state.text();
    if document.text() != text || !text.is_valid_range(selection.clone()) {
        return None;
    }
    let Range { start, end } = selection;
    if text.splits_raw_crlf(start)
        || text.splits_raw_crlf(end)
        || !plain_selection(document.root(), &selection)
    {
        return None;
    }

    let suffix = format!("]({prefix}{clipboard})");
    let changes = state
        .changes([(start..start, "["), (end..end, suffix.as_str())])
        .ok()?;
    Some(
        Transaction::new(changes)
            .with_user_event("input.paste")
            .with_scroll_into_view(),
    )
}

/// Plan a URL paste over a nonempty selection in the lossless CommonMark
/// syntax slice. The syntax must use the current state's exact stored text.
/// Clipboard and label units remain unchanged, including surrogate halves.
/// The host checks paste permission and dispatches through transaction hooks.
pub fn paste_url_as_link_utf16(
    syntax: &MarkdownUnitSyntax,
    state: &utf16::EditorState,
    clipboard: &[u16],
) -> Result<Option<utf16::TransactionPlan>, EditError> {
    let main = state.selection().main();
    let selection = main.from()..main.to();
    if selection.is_empty()
        || !matches!(syntax.source(), MarkdownSyntaxSource::Stored(text) if text == state.text())
    {
        return Ok(None);
    }
    let starts_with = |prefix: &str| {
        clipboard
            .iter()
            .copied()
            .take(prefix.len())
            .eq(prefix.encode_utf16())
    };
    let Some(prefix) = url_prefix(starts_with) else {
        return Ok(None);
    };
    fn plain(node: MarkdownUnitNode<'_>, selection: &Range<usize>) -> bool {
        let range = node.range();
        !touches(&range, selection)
            || (covers_plain(node.kind().name(), &range, selection)
                && node.children().all(|child| plain(child, selection)))
    }
    if !plain(syntax.root(), &selection) {
        return Ok(None);
    }
    let mut suffix: Vec<_> = "](".encode_utf16().chain(prefix.encode_utf16()).collect();
    suffix.extend_from_slice(clipboard);
    suffix.push(b')' as u16);
    let changes = utf16::ChangeSet::of(
        state.text().len(),
        [
            utf16::Change::new(
                selection.start..selection.start,
                state.to_text(&[b'[' as u16])?,
            ),
            utf16::Change::new(selection.end..selection.end, state.to_text(&suffix)?),
        ],
    )?;
    let mut plan = utf16::TransactionPlan::new(changes);
    plan.annotations
        .push(Transaction::user_event_annotation().of("input.paste".into()));
    plan.scroll_into_view = true;
    Ok(Some(plan))
}

fn url_prefix(starts_with: impl Fn(&str) -> bool) -> Option<&'static str> {
    if starts_with("www.") {
        Some("https://")
    } else if ["http://", "https://", "mailto:", "xmpp:"]
        .into_iter()
        .any(starts_with)
    {
        Some("")
    } else {
        None
    }
}

fn plain_selection(node: &MarkdownNode, selection: &Range<usize>) -> bool {
    !touches(&node.range, selection)
        || (covers_plain(node.kind.name(), &node.range, selection)
            && node
                .children()
                .all(|child| plain_selection(child, selection)))
}

fn touches(range: &Range<usize>, selection: &Range<usize>) -> bool {
    // Lezer includes nodes that only touch a selection endpoint.
    range.end >= selection.start && range.start <= selection.end
}

fn covers_plain(name: &str, range: &Range<usize>, selection: &Range<usize>) -> bool {
    static NON_PLAIN_TEXT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i:code|horizontalrule|html|link|comment|processing|escape|entity|image|mark|url)",
        )
        .unwrap()
    });

    range.start <= selection.start && range.end >= selection.end && !NON_PLAIN_TEXT.is_match(name)
}
