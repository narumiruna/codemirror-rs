//! Lossless HTML tag closing on the accepted default typing transaction.

use std::sync::LazyLock;

use codemirror_view::view::utf16::{InputHandling, input_handler};

use crate::{
    Assoc, EditError, Transaction,
    language::{lezer::SyntaxNode, xml::xml_syntax_utf16},
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, RangeEdit, TransactionPlan,
    },
};

use super::{
    completion_context::{
        HtmlCompletionContext::{Angular, Html, Vue},
        HtmlMarkupContext::{self, Host, Markdown, Sparse},
    },
    html_language, lexer,
};

const LT: u16 = b'<' as u16;
const GT: u16 = b'>' as u16;
const SLASH: u16 = b'/' as u16;

/// Install automatic HTML tag closing for host-routed direct input outside
/// composition. Install direct lossless HTML syntax or a lossless HTML
/// overlay in Markdown, PHP, Jinja, or Liquid separately. The handler reads the
/// accepted default edit, then plans the closing text as a second
/// transaction in the same update. Both transactions run the state's hooks.
pub fn auto_close_tag_input_utf16() -> Extension {
    static HANDLER: LazyLock<Extension> = LazyLock::new(|| {
        handler(|context| matches!(context, Host(Html(_)) | Markdown(_) | Sparse(_)))
    });
    HANDLER.clone()
}

pub(in crate::language) fn template_tag_input_utf16() -> Extension {
    static HANDLER: LazyLock<Extension> =
        LazyLock::new(|| handler(|context| matches!(context, Host(Angular(_) | Vue(_)))));
    HANDLER.clone()
}

pub(in crate::language) fn markdown_tag_input_utf16() -> Extension {
    static HANDLER: LazyLock<Extension> =
        LazyLock::new(|| handler(|context| matches!(context, Markdown(_))));
    HANDLER.clone()
}

fn handler(start_in: fn(&HtmlMarkupContext) -> bool) -> Extension {
    input_handler(move |input| {
        let state = input.state();
        let range = input.range();
        if !range.is_empty() || input.text().len() != 1 || state.context().read_only()? {
            return Ok(InputHandling::Pass);
        }
        let [typed @ (GT | SLASH)] = input.text().to_units()[..] else {
            return Ok(InputHandling::Pass);
        };
        if !html_language().is_active_at_utf16(state, range.start, Assoc::Before)? {
            return Ok(InputHandling::Pass);
        }
        let Some(before) = HtmlMarkupContext::active(state)? else {
            return Ok(InputHandling::Pass);
        };
        if !start_in(&before) {
            return Ok(InputHandling::Pass);
        }

        // The initial data route is not the route for the closing edit. Resolve
        // each caret on the accepted tree, without entering bracketed edges.
        let post = input.default_transaction()?.state()?;
        let closing = if let Some(after) = HtmlMarkupContext::active(post)? {
            plan(post, typed, |head| {
                after.root_before(head, |mount| mount.range().start < head)
            })?
        } else if let Some(xml) = xml_syntax_utf16(post)? {
            // A switch to XML changes the tree, not the original HTML policy.
            plan(post, typed, |_| Some(xml.tree().root()))?
        } else {
            None
        };
        Ok(closing.map_or(InputHandling::Pass, |plan| {
            InputHandling::CompleteDefault(Box::new(plan))
        }))
    })
}

fn plan<'a>(
    state: &EditorState,
    typed: u16,
    root_at: impl Fn(usize) -> Option<SyntaxNode<'a>>,
) -> Result<Option<TransactionPlan>, EditError> {
    let source = state.text().to_units();
    let len = source.len();
    let complete = state.change_by_range(|selection| {
        let unchanged = || {
            Ok(RangeEdit {
                changes: ChangeSet::of(len, [])?,
                selection,
                effects: Vec::new(),
            })
        };
        let Some(before) = selection.from().checked_sub(1) else {
            return unchanged();
        };
        if source.get(before..selection.to()) != Some(&[typed]) {
            return unchanged();
        }
        let head = selection.head();
        let Some(name) = root_at(head).and_then(|root| close_name(root, &source, head, typed))
        else {
            return unchanged();
        };
        let mut insertion = Vec::new();
        if typed == GT {
            insertion.extend([LT, SLASH]);
        }
        insertion.extend_from_slice(name);
        insertion.push(GT);
        let selection = if typed == SLASH {
            let caret = head
                .checked_add(insertion.len())
                .ok_or(EditError::LengthOverflow)?;
            EditorSelection::cursor(caret, Some(Assoc::Before), None, None)
        } else {
            selection
        };
        let end = head + usize::from(source.get(head) == Some(&GT));
        Ok(RangeEdit {
            changes: ChangeSet::of(len, [Change::new(head..end, state.to_text(&insertion)?)])?,
            selection,
            effects: Vec::new(),
        })
    })?;
    if complete.changes.is_empty() {
        return Ok(None);
    }
    let mut plan = complete.into_plan();
    plan.annotations
        .push(Transaction::user_event_annotation().of("input.complete".into()));
    plan.scroll_into_view = true;
    Ok(Some(plan))
}

fn close_name<'s>(
    mut node: SyntaxNode<'_>,
    source: &'s [u16],
    head: usize,
    typed: u16,
) -> Option<&'s [u16]> {
    let mut ancestors = Vec::new();
    while let Some(child) = node.children().find(|child| {
        let span = child.range();
        span.start < head && span.end >= head
    }) {
        ancestors.push(node);
        node = child;
    }
    let element = match (typed, node.name()) {
        (GT, "EndTag") => {
            ancestors.pop()?;
            ancestors.pop()?
        }
        (SLASH, "IncompleteCloseTag") if head.checked_sub(2) == Some(node.range().start) => {
            let tag = ancestors.pop()?;
            if has_close(tag) {
                return None;
            }
            tag
        }
        _ => return None,
    };
    let name = element_name(element, source, head)?;
    if name.is_empty() || String::from_utf16(name).is_ok_and(|name| lexer::is_void(&name)) {
        return None;
    }
    if typed == GT {
        let mut current = element;
        while has_close(current) {
            current = ancestors
                .pop()
                .filter(|&node| element_name(node, source, source.len()) == Some(name))?;
        }
    }
    Some(name)
}

fn has_close(node: SyntaxNode<'_>) -> bool {
    node.children()
        .next_back()
        .is_some_and(|last| last.name() == "CloseTag")
}

fn element_name<'s>(node: SyntaxNode<'_>, source: &'s [u16], max: usize) -> Option<&'s [u16]> {
    let opening = node.children().next()?;
    let name = opening
        .children()
        .find(|child| child.name() == "TagName")?
        .range();
    source.get(name.start..name.end.min(max))
}
