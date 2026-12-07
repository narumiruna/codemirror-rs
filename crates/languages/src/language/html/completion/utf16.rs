//! Direct completion on the published HTML UTF-16 snapshot.

use std::{
    collections::HashSet,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    EditError, LanguageData,
    autocomplete::utf16::{CompletionSource, CompletionSourceResult, PickedCompletion},
    language::{
        css::utf16::css_completion_support,
        html::{
            HtmlLanguage, auto_close_tag_input_utf16, completion_context::HtmlMarkupContext,
            html_language,
        },
        javascript::utf16::completion_support as javascript_completion_support,
        lezer::SyntaxNode,
        utf16::is_indent_whitespace,
    },
    utf16::{EditorState, Extension},
};

use super::{
    CompletionSchema, HtmlCompletionConfig, STOCK_SCHEMA, allowed_children, attribute_values,
};
/// Attach the stock HTML grammar and mounts, markup, CSS and JavaScript
/// completions, and automatic HTML tag closing. This does not install a
/// completion session or shape requests for host CSS property options.
pub fn html_extension() -> Extension {
    html_extension_with(
        &html_language().with_stock_mounts(),
        html_completion_source().clone(),
        true,
    )
}

/// Attach the configured grammar, a markup completion source, and the stock
/// sources for any CSS and JavaScript mounts. Enable input closing separately
/// from the grammar's matching and self-closing tag options.
pub fn html_extension_with(
    language: &HtmlLanguage,
    source: CompletionSource,
    auto_close_tags: bool,
) -> Extension {
    Extension::group([
        language.utf16_extension(),
        html_completion_support(source),
        if auto_close_tags {
            auto_close_tag_input_utf16()
        } else {
            Extension::default()
        },
        javascript_completion_support(false),
        css_completion_support(),
    ])
}

/// The stock source for direct and mounted HTML. It skips template roots
/// and excluded overlay gaps. It does not parse, rank, or register completions. Both endpoints are in document units. Closing labels retain the opening tag's
/// units and case. A query uses the node before the caret. The host can supply
/// explicit markup at a stylesheet body boundary without consulting CSS nodes.
/// Recovery follows the published native tree. This source does not reproduce
/// Lezer's query-order-dependent cursor cache at quotes. Invalid positions or
/// other active languages return no result.
pub fn html_completion_source() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(new_stock_source);
    &SOURCE
}

fn new_stock_source() -> CompletionSource {
    Arc::new(|state, pos, explicit| complete(state, pos, explicit, &STOCK_SCHEMA))
}

/// Create an owned source with extra or replacement schema entries. The
/// config uses Rust strings. Schema keys are case-sensitive and replacements
/// keep their key order. This does not change the parser or install handlers.
pub fn html_completion_source_with(config: HtmlCompletionConfig<'_>) -> CompletionSource {
    let schema = CompletionSchema::new(config);
    Arc::new(move |state, pos, explicit| complete(state, pos, explicit, &schema))
}

/// Register a stock or configured source on the stock HTML data facet. This
/// does not install a parser, start a completion session, or close tags. A
/// direct query does not require this registration. CSS data stays separate.
pub fn html_completion_support(source: CompletionSource) -> Extension {
    html_language().utf16_data(LanguageData::default().with("autocomplete", source))
}

pub(in crate::language) fn stock_completion_support() -> Extension {
    Extension::group([
        html_completion_support(html_completion_source().clone()),
        javascript_completion_support(false),
        css_completion_support(),
    ])
}

pub(in crate::language) fn markdown_html_completion_support() -> Extension {
    static SUPPORT: LazyLock<Extension> = LazyLock::new(fresh_completion_support);
    SUPPORT.clone()
}

/// Support of a fresh upstream `html()` call, not the shared default source.
pub(in crate::language) fn fresh_completion_support() -> Extension {
    Extension::group([
        html_completion_support(new_stock_source()),
        javascript_completion_support(false),
        css_completion_support(),
    ])
}

const LT: u16 = b'<' as u16;
const GT: u16 = b'>' as u16;
const SLASH: u16 = b'/' as u16;
const DOUBLE: u16 = b'"' as u16;
const SINGLE: u16 = b'\'' as u16;
const EQUALS: u16 = b'=' as u16;

type Options = Vec<Arc<PickedCompletion>>;

pub(in crate::language) fn stock_tag_options_utf16() -> &'static Arc<[Arc<PickedCompletion>]> {
    static TAGS: LazyLock<Arc<[Arc<PickedCompletion>]>> =
        LazyLock::new(|| opening_options(&STOCK_SCHEMA, None, &[LT]).into());
    &TAGS
}

fn opening_options(schema: &CompletionSchema, parent: Option<&str>, prefix: &[u16]) -> Options {
    allowed_children(&schema.tags, parent)
        .into_iter()
        .map(|name| plain(name, prefix, "type"))
        .collect()
}

#[derive(Clone, Copy)]
enum Valid {
    Identifier,
    OpenName,
    Markup,
    Quoted(u16),
    BareValue,
}

impl Valid {
    fn matches(self, text: &[u16]) -> bool {
        // The pin's identifier rule uses ASCII \w and a separate U+00B7–FFFF range.
        let identifier = |text: &[u16]| {
            text.iter().all(|unit| {
                matches!(*unit, 0x2d..=0x2e | 0x30..=0x3a | 0x41..=0x5a | 0x5f | 0x61..=0x7a | 0xb7..=0xffff)
            })
        };
        let open_name = |text: &[u16]| identifier(text.strip_prefix(&[SLASH]).unwrap_or(text));
        match self {
            Self::Identifier => identifier(text),
            Self::OpenName => open_name(text),
            Self::Markup => text.strip_prefix(&[LT]).is_some_and(open_name),
            Self::Quoted(quote) => !text.contains(&quote),
            Self::BareValue => text.iter().all(|&unit| {
                !is_indent_whitespace(unit) && !matches!(unit, LT | GT | EQUALS | SINGLE | DOUBLE)
            }),
        }
    }
}

fn complete(
    state: &EditorState,
    pos: usize,
    explicit: bool,
    schema: &CompletionSchema,
) -> Result<Option<CompletionSourceResult>, EditError> {
    let len = state.text().len();
    if pos > len {
        return Ok(None);
    }
    let context = HtmlMarkupContext::active(state)?;
    let Some(root) = context.as_ref().and_then(|context| {
        context.root_before(pos, |mount| {
            let range = mount.range();
            // Enter an overlay after its start, through its end. At a full
            // body endpoint, the host still supplies the explicit context.
            range.start < pos && (mount.is_overlay() || pos < range.end)
        })
    }) else {
        return Ok(None);
    };

    let mut path = vec![root];
    while let Some(child) = path.last().unwrap().children().find(|child| {
        let span = child.range();
        span.start < pos && pos <= span.end
    }) {
        path.push(child);
    }
    let mut around = path
        .iter()
        .rposition(|node| {
            let span = node.range();
            span.start < pos && pos < span.end
        })
        .unwrap_or(0);
    if around + 1 == path.len() {
        let mut scan = pos;
        // Lezer's recovery scan enters a preceding node ending in a missing
        // token, even when the caret is in the gap after that node.
        while let Some(before) = path
            .last()
            .unwrap()
            .children()
            .rfind(|child| child.range().start < scan)
        {
            let Some(last) = before
                .children()
                .next_back()
                .filter(|node| node.is_error() && node.range().is_empty())
            else {
                break;
            };
            path.push(before);
            around += 1;
            scan = last.range().start;
        }
    }
    let node = *path.last().unwrap();
    let parent = path.iter().rev().nth(1).copied();
    let start = node.range().start;
    let elements = || {
        path.iter()
            .rev()
            .copied()
            .filter(|node| node.name() == "Element")
    };
    let schema_name = |node| {
        let span = element_name(node)?;
        let units = state.text().iter_units(span).ok()?.collect::<Vec<_>>();
        String::from_utf16(&units).ok()
    };
    let tag = |name: &str| schema.tags.iter().find(|tag| tag.name.as_ref() == name);
    let closes = |prefix: &[u16], suffix: &[u16], insert_end: Option<&[u16]>| -> Options {
        let mut seen = HashSet::new();
        let mut options = Vec::new();
        for element in elements() {
            let mut children = element.children();
            let Some(open) = children.next() else {
                continue;
            };
            let Some(span) = tag_name(open) else { continue };
            if children
                .next_back()
                .is_some_and(|last| last.name() == "CloseTag")
            {
                break;
            }
            if node.name() != "EndTag" && start < open.range().end {
                continue;
            }
            let name: Vec<_> = state
                .text()
                .iter_units(span)
                .expect("HTML name in source")
                .collect();
            if !name.is_empty() && seen.insert(name.clone()) {
                let label = [prefix, &name, suffix].concat();
                let insert = insert_end.map(|end| [label.as_slice(), end].concat());
                let boost = 99 - i32::try_from(options.len()).unwrap_or(i32::MAX);
                options.push(item(label, "type", insert, Some(boost)));
            }
        }
        options
    };
    let openings = |prefix: &[u16], skip: bool| -> Options {
        let parent_name = schema_name(elements().nth(usize::from(skip)));
        opening_options(schema, parent_name.as_deref(), prefix)
    };
    // The search window is five document units, rendered with the state's
    // separator. The whitespace in upstream /\s*>/ is optional.
    let end = || -> Result<&[u16], EditError> {
        Ok(
            if state
                .slice_doc(pos..pos.saturating_add(5).min(len))?
                .contains(&GT)
            {
                &[]
            } else {
                &[GT]
            },
        )
    };
    let (from, options, valid) = match node.name() {
        "TagName" if parent.is_some_and(|p| p.name().ends_with("CloseTag")) => (
            start,
            closes(&[], &[], Some(end()?)),
            Some(Valid::Identifier),
        ),
        "StartCloseTag" | "IncompleteCloseTag" => {
            (pos, closes(&[], &[], Some(end()?)), Some(Valid::Identifier))
        }
        name @ ("TagName" | "StartTag" | "IncompleteTag") => {
            let mut options = openings(&[], name != "IncompleteTag");
            options.extend(closes(&[SLASH], &[], Some(end()?)));
            (
                if name == "TagName" { start } else { pos },
                options,
                Some(Valid::OpenName),
            )
        }
        name @ ("OpenTag" | "SelfClosingTag" | "AttributeName") => {
            let parent_name = schema_name(elements().next());
            let spec = parent_name.as_deref().and_then(tag);
            let local = spec.map_or(&[][..], |tag| tag.attributes.as_slice());
            let global = if spec.is_none_or(|tag| tag.global_attrs) {
                &schema.globals[..]
            } else {
                &[]
            };
            let options = local
                .iter()
                .chain(global)
                .map(|attr| plain(&attr.name, &[], "property"))
                .collect();
            (
                if name == "AttributeName" { start } else { pos },
                options,
                Some(Valid::Identifier),
            )
        }
        "Is" | "AttributeValue" | "UnquotedAttributeValue" => {
            let from = if node.name() == "Is" { pos } else { start };
            let attr =
                parent.and_then(|p| p.children().find(|child| child.name() == "AttributeName"));
            let attr = attr.map(|attr| state.slice_doc(attr.range())).transpose()?;
            let values = attr
                .as_deref()
                .and_then(|units| String::from_utf16(units).ok())
                .and_then(|attr| {
                    let parent_name = schema_name(elements().next());
                    let local = parent_name
                        .as_deref()
                        .and_then(tag)
                        .map_or(&[][..], |tag| tag.attributes.as_slice());
                    attribute_values(&schema.globals, &attr)
                        .or_else(|| attribute_values(local, &attr))
                });
            value_result(state, from, pos, values)?
        }
        _ if explicit && matches!(path[around].name(), "Element" | "Text" | "Document") => {
            let mut options = openings(&[LT], false);
            options.extend(closes(&[LT, SLASH], &[GT], None));
            (pos, options, Some(Valid::Markup))
        }
        _ => return Ok(None),
    };
    Ok(Some(CompletionSourceResult {
        from,
        to: Some(pos),
        options: options.into(),
        filter: true,
        commit_characters: Vec::new(),
        valid_for: valid.map(|valid| {
            Arc::new(move |text: &[u16], _: Range<usize>, _: &EditorState| valid.matches(text)) as _
        }),
    }))
}

fn tag_name(node: SyntaxNode<'_>) -> Option<Range<usize>> {
    Some(
        node.children()
            .find(|child| child.name() == "TagName")?
            .range(),
    )
}

fn element_name(element: Option<SyntaxNode<'_>>) -> Option<Range<usize>> {
    tag_name(element?.children().next()?)
}

fn value_result(
    state: &EditorState,
    from: usize,
    to: usize,
    values: Option<&[String]>,
) -> Result<(usize, Options, Option<Valid>), EditError> {
    let Some(values) = values else {
        return Ok((from, Vec::new(), None));
    };
    let first = if from < to {
        state.slice_doc(from..from + 1)?.first().copied()
    } else {
        None
    };
    let (from, prefix, suffix, valid) = if let Some(quote @ (DOUBLE | SINGLE)) = first {
        let next = state.slice_doc(to..(to + 1).min(state.text().len()))?;
        let suffix = if next == [quote] { None } else { Some(quote) };
        (from + 1, None, suffix, Valid::Quoted(quote))
    } else {
        (from, Some(DOUBLE), Some(DOUBLE), Valid::BareValue)
    };
    let options = values
        .iter()
        .map(|value| {
            let label: Vec<_> = value.encode_utf16().collect();
            let insert = prefix
                .into_iter()
                .chain(label.iter().copied())
                .chain(suffix)
                .collect();
            item(label, "constant", Some(insert), None)
        })
        .collect();
    Ok((from, options, Some(valid)))
}

fn plain(label: &str, prefix: &[u16], kind: &str) -> Arc<PickedCompletion> {
    item(
        prefix.iter().copied().chain(label.encode_utf16()).collect(),
        kind,
        None,
        None,
    )
}

fn item(
    label: Vec<u16>,
    kind: &str,
    insert: Option<Vec<u16>>,
    boost: Option<i32>,
) -> Arc<PickedCompletion> {
    Arc::new(PickedCompletion {
        label,
        kind: Some(kind.encode_utf16().collect()),
        insert,
        apply: None,
        snippet: None,
        commit_characters: None,
        boost,
        display_label: None,
        sort_text: None,
        detail: None,
        info: None,
        info_markdown: false,
        section: None,
    })
}
