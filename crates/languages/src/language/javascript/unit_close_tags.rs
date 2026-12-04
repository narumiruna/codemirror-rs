//! JSX and TSX closing-tag input in lossless editor states.

use std::sync::LazyLock;

use codemirror_view::view::utf16::{InputHandling, input_handler};

use crate::{
    Assoc, EditError, Transaction,
    language::{html::html_syntax_utf16, lezer::SyntaxNode},
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, RangeEdit, TransactionPlan,
    },
};

use super::{JavascriptOptions, javascript_language, javascript_syntax_utf16};

const LT: u16 = b'<' as u16;
const GT: u16 = b'>' as u16;
const SLASH: u16 = b'/' as u16;

/// Install JSX and TSX tag closing for direct typing outside composition.
/// Install a lossless syntax attachment separately. The handler reads the
/// accepted default transaction, then publishes the default and closing
/// edit together. This also works with JavaScript-family HTML mounts.
pub fn auto_close_tag_input_utf16() -> Extension {
    static HANDLER: LazyLock<Extension> = LazyLock::new(|| {
        input_handler(|input| {
            let state = input.state();
            let at = input.range();
            if !at.is_empty() || input.text().len() != 1 || state.context().read_only()? {
                return Ok(InputHandling::Pass);
            }
            let [typed @ (GT | SLASH)] = input.text().to_units()[..] else {
                return Ok(InputHandling::Pass);
            };
            if !javascript_language(JavascriptOptions::default()).is_active_at_utf16(
                state,
                at.start,
                Assoc::Before,
            )? {
                return Ok(InputHandling::Pass);
            }
            let post = input.default_transaction()?.state()?;
            let result = if let Some(js) = javascript_syntax_utf16(post)? {
                plan(post, typed, |_| Some(js.tree().root()))?
            } else if let Some(html) = html_syntax_utf16(post)? {
                plan(post, typed, |at| {
                    let mount = html.mount_at(at, Assoc::Before)?;
                    mount.local_scopes()?;
                    mount.tree().root_at(mount.range().start)
                })?
            } else {
                None
            };
            Ok(result.map_or(InputHandling::Pass, |plan| {
                InputHandling::CompleteDefault(Box::new(plan))
            }))
        })
    });
    HANDLER.clone()
}

fn plan<'a>(
    state: &EditorState,
    typed: u16,
    root_at: impl Fn(usize) -> Option<SyntaxNode<'a>>,
) -> Result<Option<TransactionPlan>, EditError> {
    let source = state.text().to_units();
    let len = source.len();
    let complete = state.change_by_range(|selection| {
        let head = selection.head();
        let Some(insertion) = head
            .checked_sub(1)
            .and_then(&root_at)
            .and_then(|root| close_text(root, &source, head, typed))
        else {
            return Ok(RangeEdit {
                changes: ChangeSet::of(len, [])?,
                selection,
                effects: Vec::new(),
            });
        };
        let selection = if typed == SLASH {
            let caret = head
                .checked_add(insertion.len())
                .ok_or(EditError::LengthOverflow)?;
            EditorSelection::cursor(caret, Some(Assoc::Before), None, None)
        } else {
            selection
        };
        Ok(RangeEdit {
            changes: ChangeSet::of(len, [Change::new(head..head, state.to_text(&insertion)?)])?,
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

fn close_text(root: SyntaxNode<'_>, source: &[u16], head: usize, typed: u16) -> Option<Vec<u16>> {
    let at = head.checked_sub(1)?;
    if source.get(at) != Some(&typed) {
        return None;
    }
    let mut path: Vec<_> = std::iter::successors(Some(root), |node| {
        node.children().find(|child| {
            let range = child.range();
            range.start < at && at <= range.end
        })
    })
    .collect();
    let mut around = path.pop()?;
    if around.name() == "JSXStartTag" {
        around = path.pop()?;
    }
    if around.name() == "JSXAttributeValue" && around.range().end > head {
        return None;
    }
    let name = if typed == SLASH && around.name() == "JSXStartCloseTag" {
        let empty = path.pop()?;
        let base = path.pop()?;
        if head.checked_sub(2)? != empty.range().start {
            return None;
        }
        let open = base.children().next()?;
        if open.name() == "JSXFragmentTag" {
            &[]
        } else {
            tag_name(open, source, head)?
        }
    } else if typed == GT && around.name() == "JSXFragmentTag" {
        &[]
    } else if typed == GT {
        let open = std::iter::once(around)
            .chain(path.into_iter().rev())
            .find(|node| {
                matches!(
                    node.name(),
                    "JSXOpenTag" | "JSXSelfClosingTag" | "JSXFragmentTag" | "JSXEscape"
                )
            })?;
        if open.name() != "JSXOpenTag"
            || matches!(
                source.get(head..)?.get(..2),
                Some([SLASH, GT] | [LT, SLASH])
            )
            || source.get(head) == Some(&GT)
        {
            return None;
        }
        tag_name(open, source, head)?
    } else {
        return None;
    };
    let mut insertion = Vec::new();
    if typed == GT {
        insertion.extend([LT, SLASH]);
    }
    insertion.extend_from_slice(name);
    insertion.push(GT);
    Some(insertion)
}

fn tag_name<'s>(tag: SyntaxNode<'_>, source: &'s [u16], head: usize) -> Option<&'s [u16]> {
    let range = tag
        .children()
        .find(|child| {
            matches!(
                child.name(),
                "JSXIdentifier" | "JSXBuiltin" | "JSXNamespacedName" | "JSXMemberExpression"
            )
        })?
        .range();
    source
        .get(range.start..range.end.min(head))
        .filter(|name| !name.is_empty())
}
