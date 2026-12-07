//! Lossless XML typing rules from `@codemirror/lang-xml` 6.1.0.
//! See `docs/licenses/codemirror-lang-xml.txt`.

use std::sync::LazyLock;

use codemirror_view::view::utf16::{InputHandling, input_handler};

use crate::{
    Assoc, ConfigurationError, EditError, Transaction,
    language::{
        html::completion_context::HtmlMarkupContext, lezer::SyntaxNode,
        markdown::markdown_syntax_utf16,
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    language_data::xml_language,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, RangeEdit, StateConfig,
        TextInput, TransactionPlan,
    },
};

use super::{
    unit_syntax::{manual_viewport_xml_language, synchronous_xml_syntax_utf16},
    xml_syntax_utf16,
};

const LT: u16 = b'<' as u16;
const GT: u16 = b'>' as u16;
const SLASH: u16 = b'/' as u16;
const MAX_PREVIEW_UNITS: usize = 64 * 1024;
const MAX_PREVIEW_ROUNDS: usize = 4096;

/// Install automatic tag closing for ordinary lossless view input.
/// Install XML syntax separately: standalone, in a YAML front matter body,
/// or in a Markdown code overlay. The host excludes composition. For a handled
/// `>` or `/`, close tags from the accepted default edit's syntax, including
/// HTML at other selections. Publish typing and completion in one update,
/// with separate hooks.
///
/// A viewport requires a published starting tree. In a stock viewport, read
/// only the accepted default's published syntax, even if it is partial. A
/// manual viewport can instead try a private preview. That preview requires
/// both documents to fit in 64 Ki units and must finish in 4,096 rounds.
pub fn auto_close_tag_input_utf16() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| {
        input_handler(|input| {
            let start = input.state();
            let range = input.range();
            if !range.is_empty() || input.text().len() != 1 || start.context().read_only()? {
                return Ok(InputHandling::Pass);
            }
            let [typed @ (GT | SLASH)] = input.text().to_units()[..] else {
                return Ok(InputHandling::Pass);
            };
            if !xml_language().is_active_at_utf16(start, range.start, Assoc::Before)?
                || xml_syntax_utf16(start)?.is_none()
                    && yaml_frontmatter_syntax_utf16(start)?.is_none()
                    && markdown_syntax_utf16(start)?.is_none()
            {
                return Ok(InputHandling::Pass);
            }
            let post = input.default_transaction()?.state()?;
            Ok(plan_after_input(start.text().len(), post, typed)?
                .map_or(InputHandling::Pass, |plan| {
                    InputHandling::CompleteDefault(Box::new(plan))
                }))
        })
    });
    EXTENSION.clone()
}

fn plan_after_input(
    start_len: usize,
    post: &EditorState,
    typed: u16,
) -> Result<Option<TransactionPlan>, EditError> {
    if let Some(xml) = xml_syntax_utf16(post)? {
        return plan_close_tags(post, &post.text().to_units(), typed, |_| {
            Some(xml.tree().root())
        });
    }
    if let Some(wrapper) = yaml_frontmatter_syntax_utf16(post)? {
        return plan_close_tags(post, &post.text().to_units(), typed, |head| {
            let mount = wrapper.mount_at(head, Assoc::Before)?;
            mount.tree.root_at(mount.range.start)
        });
    }
    if let Some(markup) = HtmlMarkupContext::active(post)? {
        return plan_close_tags(post, &post.text().to_units(), typed, |head| {
            if let HtmlMarkupContext::Markdown(markdown) = &markup
                && let Some(mount) = markdown.code_overlay_at(head, Assoc::Before)
            {
                return mount.xml_root_before(head);
            }
            markup.root_before(head, |mount| mount.range().start < head)
        });
    }
    let len = post.text().len();
    if start_len > MAX_PREVIEW_UNITS || len > MAX_PREVIEW_UNITS {
        return Ok(None);
    }
    let Some(language) = manual_viewport_xml_language(post)? else {
        return Ok(None);
    };
    // A prefix cannot prove that the enclosing element has no closing tag.
    let source = post.text().to_units();
    let Ok(step) = language
        .parse_job_utf16(source.clone())
        .advance(len, MAX_PREVIEW_ROUNDS)
    else {
        return Ok(None);
    };
    let Some(output) = step.output.filter(|output| output.complete) else {
        return Ok(None);
    };
    plan_close_tags(post, &source, typed, |_| Some(output.tree.root()))
}

/// Plan a direct `>` or `/` input at the main caret in whole-document XML.
///
/// Call only when automatic closing is enabled and outside IME composition.
/// The winning syntax must be synchronous XML. Its root must keep the stock XML data
/// facet, as required by the upstream handler. Read-only states, nonempty
/// main selections, other input, and input with no close return `None`.
/// If handled, the plan includes the typed input at all selections, including
/// replacements of nonempty secondary ranges.
///
/// Use one preview parse with the winning handle's strictness and node rows.
/// The parser sees LF for each stored break and raw units for line content.
/// Keep structured lines in the edits; parse insertion strings with the
/// state's separator, as in CodeMirror. Parse or edit failures return an error.
/// Native recovery can differ from upstream for malformed XML.
///
/// This returns an unresolved plan, not a source-bound prepared candidate.
/// No transaction hooks run during planning (even for a discarded plan).
/// To accept it, call `state.prepare_transaction(&[plan.as_spec()])?.apply()`
/// on the same starting snapshot. Do not call `plan.apply(state)` if the
/// edit must run hooks. They see the combined edit, not the upstream pair
/// of typing and completion transactions. The plan requests scrolling with
/// the `input.complete` user event.
pub fn auto_close_tags_utf16(
    state: &EditorState,
    typed: &[u16],
) -> Result<Option<TransactionPlan>, EditError> {
    let &[typed @ (GT | SLASH)] = typed else {
        return Ok(None);
    };
    let main = state.selection().main();
    if state.context().read_only()? || !main.is_empty() {
        return Ok(None);
    }
    let Some(xml) = synchronous_xml_syntax_utf16(state)? else {
        return Ok(None);
    };
    if !xml_language().is_active_at_utf16(state, main.head(), Assoc::Before)? {
        return Ok(None);
    }

    let base = state.replace_selection(TextInput::Units(&[typed]))?;
    let text = base.changes.apply(state.text())?;
    // A selection-only state: no syntax field or host callbacks on the preview.
    let post = EditorState::new_with_config(
        TextInput::Text(&text),
        base.selection,
        StateConfig::new(
            state.config().line_separator(),
            state.config().allow_multiple_selections(),
        ),
    )?;
    let source = text.to_units();
    let tree = xml
        .language()
        .parse_utf16(&source)
        .map_err(ConfigurationError::StrictSyntax)?;
    let Some(mut plan) = plan_close_tags(&post, &source, typed, |_| Some(tree.root()))? else {
        return Ok(None);
    };
    plan.changes = base.changes.compose(&plan.changes)?;
    Ok(Some(plan))
}

fn plan_close_tags<'a>(
    post: &EditorState,
    source: &[u16],
    typed: u16,
    root_at: impl Fn(usize) -> Option<SyntaxNode<'a>>,
) -> Result<Option<TransactionPlan>, EditError> {
    let complete = post.change_by_range(|selection| {
        let head = selection.head();
        let Some(name) = root_at(head).and_then(|root| close_name(root, source, head, typed))
        else {
            return Ok(RangeEdit {
                changes: ChangeSet::of(post.text().len(), [])?,
                selection,
                effects: Vec::new(),
            });
        };
        let mut insert = Vec::new();
        if typed == GT {
            insert.extend([LT, SLASH]);
        }
        insert.extend_from_slice(name);
        insert.push(GT);
        let selection = if typed == SLASH {
            // The pin places the caret using the string length before splitting it.
            let caret = head
                .checked_add(insert.len())
                .ok_or(EditError::LengthOverflow)?;
            EditorSelection::cursor(caret, Some(Assoc::Before), None, None)
        } else {
            selection
        };
        let end = head + usize::from(source.get(head) == Some(&GT));
        Ok(RangeEdit {
            changes: ChangeSet::of(
                post.text().len(),
                [Change::new(head..end, post.to_text(&insert)?)],
            )?,
            selection,
            effects: Vec::new(),
        })
    })?;
    if complete.changes.is_empty() {
        return Ok(None);
    }
    let mut plan = complete.into_plan();
    plan.annotations
        .push(Transaction::user_event_annotation().of("input.complete".to_owned()));
    plan.scroll_into_view = true;
    Ok(Some(plan))
}

fn close_name<'s>(
    mut node: SyntaxNode<'_>,
    source: &'s [u16],
    head: usize,
    typed: u16,
) -> Option<&'s [u16]> {
    if source.get(head.checked_sub(1)?) != Some(&typed) {
        return None;
    }
    let (mut parent, mut grandparent) = (None, None);
    // Enter the selected root on the left of the caret. Ignore zero-width
    // recovery nodes and keep the ancestors of the terminal node.
    while let Some(child) = node.children().find(|child| {
        let range = child.range();
        range.start < head && head <= range.end
    }) {
        (node, parent, grandparent) = (child, Some(node), parent);
    }
    let candidate = match (typed, node.name()) {
        (GT, "EndTag") => grandparent?,
        (SLASH, "StartCloseTag") if head.checked_sub(2) == Some(node.range().start) => parent?,
        _ => return None,
    };
    if candidate
        .children()
        .next_back()
        .is_some_and(|child| child.name() == "CloseTag")
    {
        return None;
    }
    let name = candidate
        .children()
        .next()?
        .children()
        .find(|child| child.name() == "TagName")?
        .range();
    source
        .get(name.start..name.end.min(head))
        .filter(|name| !name.is_empty())
}
