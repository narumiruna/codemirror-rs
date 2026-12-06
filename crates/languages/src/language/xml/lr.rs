use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{Text, language::line_projection::NormalizedInput};

use super::{
    super::lezer::{
        BRACKET_MATCHING_HANDLE, CLOSED_BY, FOLD, INDENT, ISOLATE, Isolation, LANGUAGE_DATA,
        LanguageFacet, LrBracketHandle, LrFoldCallback, LrIndentStrategy, LrSyntaxNode,
        LrUnitBracketHandle, LrUnitFold, LrUnitIndent, NodeTypes, OPENED_BY, ParseError, Parser,
        ReuseStats, SyntaxNode, SyntaxTree, TreeFragment, UNIT_BRACKET_MATCHING_HANDLE, UNIT_FOLD,
        UNIT_INDENT, parse_byte_input,
    },
    Node,
    XmlNodeKind::{self, *},
    highlight, parser, tables,
};

pub(super) static PARSER: LazyLock<Parser> = LazyLock::new(tables::parser);

pub(crate) fn stock_data_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::with_utf16_default(
            Some(super::language_data()),
            Some(super::unit_syntax::stock_data()),
        )
    });
    &FACET
}

pub(crate) fn stock_node_types() -> &'static NodeTypes {
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| {
        let top = tables::TOP_RULE[1];
        let fold: LrFoldCallback = Arc::new(|node, _| node.xml_fold_range());
        let element: LrIndentStrategy =
            Arc::new(|cx| super::element_indentation(cx.line_context(), cx.node().range().start));
        let tag: LrIndentStrategy =
            Arc::new(|cx| super::tag_indentation(cx.line_context(), cx.node().range().start));
        let unit_fold: LrUnitFold = Arc::new(|node, _| {
            let first = node
                .children()
                .next()
                .filter(|child| child.name() == "OpenTag")?;
            let last = node.children().next_back()?;
            let to = if last.name() == "CloseTag" {
                last.range().start
            } else {
                node.range().end
            };
            Some(first.range().end..to)
        });
        let unit_element: LrUnitIndent = Arc::new(super::unit_syntax::element_indentation);
        let unit_tag: LrUnitIndent = Arc::new(super::unit_syntax::tag_indentation);
        let handle: LrBracketHandle = Arc::new(|node: LrSyntaxNode<'_>| {
            node.children().find(|child| child.name() == "TagName")
        });
        let unit_handle: LrUnitBracketHandle =
            Arc::new(|node| node.children().find(|child| child.name() == "TagName"));
        NodeTypes::new(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            top,
            &[0],
            |term, _, props| {
                if term <= 25 && kind(term).isolates_direction() {
                    props.insert(&ISOLATE, Some(Isolation::Auto));
                }
                if term == 11 {
                    props.insert(&FOLD, Some(fold.clone()));
                    props.insert(&INDENT, Some(element.clone()));
                    props.insert(&UNIT_FOLD, Some(unit_fold.clone()));
                    props.insert(&UNIT_INDENT, Some(unit_element.clone()));
                } else if matches!(term, 13 | 19 | 21) {
                    props.insert(&INDENT, Some(tag.clone()));
                    props.insert(&UNIT_INDENT, Some(unit_tag.clone()));
                }
                if matches!(term, 13 | 19) {
                    props.insert(&BRACKET_MATCHING_HANDLE, Some(handle.clone()));
                    props.insert(&UNIT_BRACKET_MATCHING_HANDLE, Some(unit_handle.clone()));
                }
                match term {
                    1 => props.insert(&CLOSED_BY, vec!["SelfCloseEndTag".into(), "EndTag".into()]),
                    12 => props.insert(&OPENED_BY, vec!["StartTag".into(), "StartCloseTag".into()]),
                    13 => props.insert(
                        &CLOSED_BY,
                        vec!["CloseTag".into(), "MissingCloseTag".into()],
                    ),
                    19 => props.insert(&OPENED_BY, vec!["OpenTag".into()]),
                    20 => props.insert(&OPENED_BY, vec!["StartTag".into()]),
                    _ if term == top => {
                        props.insert(&LANGUAGE_DATA, Some(stock_data_facet().clone()))
                    }
                    _ => {}
                }
            },
        )
        .extend(&[highlight::stock_style_tags()])
    });
    &TYPES
}

pub(crate) fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    if strict {
        parse_byte_input(source, |units| parse_raw_utf16(units, true))
    } else {
        PARSER
            .parse(source)
            .or_else(|_| PARSER.parse_recovering(source))
    }
}

pub(crate) fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

pub(crate) fn parse_unit_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

#[derive(Debug)]
pub(super) struct Cache {
    tree: SyntaxTree,
    pub(super) reuse: ReuseStats,
}

pub(super) fn parse_strict(text: &Text, lone_cr_breaks: bool) -> Result<Vec<Node>, ParseError> {
    let input = NormalizedInput::for_text(text, lone_cr_breaks);
    let byte = |at| input.original_byte(at);
    let tree = parse_raw(&input.text, true).map_err(|error| error.map_offset(byte))?;
    Ok(nodes(&tree, None, byte))
}

pub(super) fn parse(
    original: &Text,
    prefix: Option<(&Cache, usize)>,
    editor_policy: Option<bool>,
) -> (Vec<Node>, Option<Cache>) {
    let source = original.as_str();
    let input = editor_policy.map(|policy| NormalizedInput::for_text(original, policy));
    let text = input.as_ref().map_or(source, |input| input.text.as_ref());
    let byte = |at| input.as_ref().map_or(at, |input| input.original_byte(at));
    let fragment = prefix.map(|(cache, mut end)| {
        if let Some(input) = &input {
            // An edit can join or split CRLF at the checkpoint boundary.
            if end > 0 && source.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            end = input.normalized_byte(end);
        }
        TreeFragment {
            tree: &cache.tree,
            old_range: 0..end,
            new_range: 0..end,
        }
    });
    if let Ok(tree) = PARSER.parse_incremental(text, fragment) {
        let nodes = nodes(&tree, None, byte);
        let mut reuse = tree.reuse_stats();
        reuse.resumed_at = byte(reuse.resumed_at);
        (nodes, Some(Cache { tree, reuse }))
    } else if let Ok(tree) = PARSER.parse_recovering(text) {
        (nodes(&tree, Some(text), byte), None)
    } else {
        (parser::parse(source), None)
    }
}

pub(super) fn published_nodes(tree: &SyntaxTree) -> Vec<Node> {
    nodes(tree, None, std::convert::identity)
}

fn nodes(
    tree: &SyntaxTree,
    recovered_source: Option<&str>,
    byte: impl Fn(usize) -> usize,
) -> Vec<Node> {
    let root = tree.root();
    let eof = root.range().end;
    let mut pending = vec![(Some(root), None::<usize>)];
    let mut nodes: Vec<Node> = Vec::new();
    while let Some((syntax, parent)) = pending.pop() {
        let id = nodes.len();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        let (term, range) = syntax.map_or((0, eof..eof), |node| (node.term(), node.range()));
        let kind = kind(term);
        nodes.push(Node {
            kind,
            term: Some(term),
            range: byte(range.start)..byte(range.end),
            parent,
            children: Vec::new(),
        });
        if let Some(syntax) = syntax {
            if kind == AttributeValue
                && recovered_source.is_some_and(|source| missing_quote_at_eof(syntax, source))
            {
                pending.push((None, Some(id)));
            }
            pending.extend(syntax.children().rev().map(|child| (Some(child), Some(id))));
        }
    }
    nodes
}

// Bounded recovery can merge the missing quote at EOF with a preceding
// error on a bad reference because the text between them is hidden.
fn missing_quote_at_eof(node: SyntaxNode<'_>, source: &str) -> bool {
    let range = node.range();
    if range.end != source.len() {
        return false;
    }
    let [quote @ (b'\'' | b'"'), .., last] = &source.as_bytes()[range] else {
        return false;
    };
    quote != last
        && node
            .children()
            .next_back()
            .is_some_and(|child| child.is_error() && child.range().end < source.len())
}

fn kind(term: u16) -> XmlNodeKind {
    match term {
        0 => Error,
        1 => StartTag,
        2 | 4 | 5 => StartCloseTag,
        3 => MissingCloseTag,
        6 => Document,
        7 => Text,
        8 => EntityReference,
        9 => CharacterReference,
        10 => Cdata,
        11 => Element,
        12 => EndTag,
        13 => OpenTag,
        14 => TagName,
        15 => Attribute,
        16 => AttributeName,
        17 => Is,
        18 => AttributeValue,
        19 => CloseTag,
        20 => SelfCloseEndTag,
        21 => SelfClosingTag,
        22 => Comment,
        23 => ProcessingInst,
        24 => MismatchedCloseTag,
        25 => DoctypeDecl,
        _ => unreachable!("unnamed XML term {term}"),
    }
}
