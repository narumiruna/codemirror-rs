//! Effective rows of the stock HTML Document before mixed parsing.

use std::sync::{Arc, LazyLock};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    Assoc, LanguageData,
    language::{
        HighlightTag,
        lezer::{
            CLOSED_BY, GROUP, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet,
            LrUnitBracketHandle, LrUnitFold, LrUnitIndent, LrUnitIndentContext, NodeTypes,
            OPENED_BY, UNIT_BRACKET_MATCHING_HANDLE, UNIT_FOLD, UNIT_INDENT, style_tags,
        },
        utf16::is_indent_whitespace,
    },
};

use super::{BLOCK_COMMENT, WORD_CHARS, tables};

const CLOSE_TAG_START: [u16; 2] = [b'<' as u16, b'/' as u16];

pub(crate) static HTML_DATA: LazyLock<LanguageFacet> = LazyLock::new(|| {
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    LanguageFacet::with_utf16_default(
        Some(super::language_data()),
        Some(
            LanguageData::default()
                .with(
                    "commentTokens",
                    CommentTokens {
                        line: None,
                        block: Some((units(BLOCK_COMMENT.0), units(BLOCK_COMMENT.1))),
                    },
                )
                .with("wordChars", units(WORD_CHARS))
                .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool),
        ),
    )
});

// The upstream regexp has no Unicode flag: its final non-word is one unit.
fn indent_on_input(prefix: &[u16]) -> bool {
    let space = leading_space(prefix);
    let Some((last, name)) = prefix[space..]
        .strip_prefix(&CLOSE_TAG_START)
        .and_then(<[_]>::split_last)
    else {
        return false;
    };
    let word = |&unit| matches!(unit, 48..=57 | 65..=90 | 95 | 97..=122);
    !word(last) && !name.is_empty() && name.iter().all(word)
}

pub(super) fn stock_rows() -> NodeTypes {
    let element: LrUnitIndent = Arc::new(element_indent);
    let document: LrUnitIndent = Arc::new(document_indent);
    let tag: LrUnitIndent = Arc::new(|cx| {
        let context = cx.context();
        let column = context.column(cx.node().range().start, Assoc::After)?;
        usize::try_from(column + context.unit() as i128).ok()
    });
    let fold: LrUnitFold = Arc::new(|node, _| {
        let first = node
            .children()
            .next()
            .filter(|child| child.name() == "OpenTag")?;
        let last = node.children().next_back()?;
        let end = if last.name() == "CloseTag" {
            last.range().start
        } else {
            node.range().end
        };
        Some(first.range().end..end)
    });
    let handle: LrUnitBracketHandle =
        Arc::new(|node| node.children().find(|child| child.name() == "TagName"));
    let names = |value: &str| value.split(' ').map(str::to_owned).collect::<Vec<_>>();
    NodeTypes::new(
        tables::NODE_NAMES,
        tables::REPEAT_NODE_COUNT,
        tables::TOP_RULE[1],
        &[0],
        |term, name, props| {
            // Use term IDs, since several rows that have different properties
            // share the same name (e.g. StartTag and CloseTag).
            match term {
                1..=3 | 7..=13 => props.insert(&CLOSED_BY, names("EndTag")),
                6 => props.insert(&CLOSED_BY, names("EndTag SelfClosingEndTag")),
                22 | 31 | 34 | 37 => props.insert(&CLOSED_BY, names("CloseTag")),
                4 => props.insert(&OPENED_BY, names("StartTag StartCloseTag")),
                5 => props.insert(&OPENED_BY, names("StartTag")),
                30 | 33 | 36 | 38 => props.insert(&OPENED_BY, names("OpenTag")),
                _ => (),
            }
            match term {
                14 | 15 | 18..=21 | 40..=43 => props.insert(&GROUP, names("Entity")),
                17 => props.insert(&GROUP, names("Entity TextContent")),
                29 | 32 | 35 => props.insert(&GROUP, names("TextContent Entity")),
                _ => (),
            }
            match term {
                22 | 30 | 31 | 33 | 34 | 36..=39 | 42 | 43 => {
                    props.insert(&ISOLATE, Some(Isolation::Ltr));
                }
                27 | 28 | 40 => props.insert(&ISOLATE, Some(Isolation::Auto)),
                _ => (),
            }
            match name {
                "Document" => {
                    props.insert(&LANGUAGE_DATA, Some(HTML_DATA.clone()));
                    props.insert(&UNIT_INDENT, Some(document.clone()));
                }
                "Element" => {
                    props.insert(&UNIT_FOLD, Some(fold.clone()));
                    props.insert(&UNIT_INDENT, Some(element.clone()));
                }
                "OpenTag" | "CloseTag" | "SelfClosingTag" => {
                    props.insert(&UNIT_INDENT, Some(tag.clone()));
                    if name != "SelfClosingTag" {
                        props.insert(&UNIT_BRACKET_MATCHING_HANDLE, Some(handle.clone()));
                    }
                }
                _ => (),
            }
        },
    )
    .extend(&[style_tags(
        [
            (
                "Text RawText IncompleteTag IncompleteCloseTag",
                &["content"][..],
            ),
            (
                "StartTag StartCloseTag SelfClosingEndTag EndTag",
                &["angleBracket"],
            ),
            ("TagName", &["tagName"]),
            ("MismatchedCloseTag/TagName", &["tagName", "invalid"]),
            ("AttributeName", &["attributeName"]),
            ("AttributeValue UnquotedAttributeValue", &["attributeValue"]),
            ("Is", &["definitionOperator"]),
            ("EntityReference CharacterReference", &["character"]),
            ("Comment", &["blockComment"]),
            ("ProcessingInst", &["processingInstruction"]),
            ("DoctypeDecl", &["documentMeta"]),
        ]
        .map(|(selector, tags)| {
            (
                selector,
                tags.iter().copied().map(HighlightTag::new).collect(),
            )
        }),
    )
    .expect("stock HTML style selectors")])
}

fn leading_space(text: &[u16]) -> usize {
    text.iter()
        .copied()
        .take_while(|&unit| is_indent_whitespace(unit))
        .count()
}

fn element_indent(cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
    let context = cx.context();
    let after = context.text_after_pos(cx.position(), Assoc::After)?;
    let space = leading_space(&after);
    let closing = after[space..].starts_with(&CLOSE_TAG_START);
    let range = cx.node().range();
    if range.end <= cx.position() + space + if closing { 2 } else { 0 } {
        return cx.continue_indentation();
    }
    let base = context.line_indent(range.start, Assoc::After)?;
    Some(base.saturating_add(if closing { 0 } else { context.unit() }))
}

fn document_indent(cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
    let context = cx.context();
    let after = context.text_after_pos(cx.position(), Assoc::After)?;
    let root = cx.node();
    if cx.position() + leading_space(&after) < root.range().end {
        return cx.continue_indentation();
    }
    let mut end = root;
    while let Some(last) = end
        .children()
        .next_back()
        .filter(|last| last.name() == "Element" && last.range().end == end.range().end)
    {
        end = last;
    }
    if end.name() != "Element"
        || end
            .children()
            .next_back()
            .is_some_and(|last| matches!(last.name(), "CloseTag" | "SelfClosingTag"))
    {
        return None;
    }
    Some(
        context
            .line_indent(end.range().start, Assoc::After)?
            .saturating_add(context.unit()),
    )
}
