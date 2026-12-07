use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{Text, language::line_projection::NormalizedInput};

use super::{
    super::lezer::{
        CLOSED_BY, FOLD, GrammarSpec, INDENT, ISOLATE, LANGUAGE_DATA, LanguageFacet,
        LrFoldCallback, LrIndentStrategy, LrSyntaxNode, LrUnitFold, LrUnitIndent, NodeType,
        NodeTypes, OPENED_BY, ParseError, Parser, ReuseStats, SerializedTables, SyntaxNode,
        SyntaxTree, TreeFragment, UNIT_FOLD, UNIT_INDENT, stock_fold, stock_unit_fold,
    },
    YamlNode as Node,
    YamlNodeKind::*,
    bidi::isolate_direction,
    parser, tables, tokens, unit_syntax,
};

pub(super) static PARSER: LazyLock<Parser> = LazyLock::new(|| parser(false));
pub(super) static PHYSICAL: LazyLock<Parser> = LazyLock::new(|| parser(true));

fn parser(physical: bool) -> Parser {
    let parser = Parser::deserialize_with_hooks(
        GrammarSpec {
            tables: SerializedTables {
                version: 14,
                states: tables::STATES,
                state_data: tables::STATE_DATA,
                goto: tables::GOTO,
                token_data: tables::TOKEN_DATA,
            },
            node_names: tables::NODE_NAMES,
            max_term: tables::MAX_TERM,
            repeat_node_count: tables::REPEAT_NODE_COUNT,
            tokenizers: &tokens::tokenizers(),
            top_rule: tables::TOP_RULE,
            token_prec: tables::TOKEN_PREC,
        },
        &[],
    )
    .expect("valid tables for the pinned YAML grammar")
    .with_compact_transitions()
    .with_pruned_recovery();
    let tracker = tokens::tracker();
    if physical {
        parser
            .with_deterministic_context_tracker(tracker.with_cold_hash(|cx| cx.hash))
            .with_indent_unit_fragments()
    } else {
        parser.with_deterministic_context_tracker(tracker)
    }
}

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
        let flow_fold = stock_fold();
        let block_fold: LrFoldCallback =
            Arc::new(|node: LrSyntaxNode<'_>, state| node.yaml_block_fold(state));
        let root_indent: LrIndentStrategy = Arc::new(super::service_node::indent_stream);
        let unit_flow_fold = stock_unit_fold();
        let unit_block_fold: LrUnitFold = Arc::new(unit_syntax::fold_block);
        let unit_root_indent: LrUnitIndent = Arc::new(unit_syntax::indent_stream);
        // YAML's explicit rules check the text after the query position. The
        // text can start with a closer inside a scalar or an unfinished flow.
        let [(map_indent, unit_map_indent), (seq_indent, unit_seq_indent)] =
            ['}', ']'].map(|closer| {
                let byte: LrIndentStrategy = Arc::new(move |cx| {
                    let node = cx.node();
                    super::flow_indent(
                        cx.line_context(),
                        closer,
                        node.range().start,
                        node.children()
                            .map(|child| (child.range(), child.name() == "⚠")),
                        || cx.base_indent(),
                    )
                });
                let unit: LrUnitIndent =
                    Arc::new(move |cx| unit_syntax::indent_flow(cx, closer as u16));
                (byte, unit)
            });
        NodeTypes::new(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            top,
            &[0],
            |term, name, props| {
                if let Some(direction) = isolate_direction(name) {
                    props.insert(&ISOLATE, Some(direction));
                }
                match name {
                    "FlowMapping" => {
                        props.insert(&INDENT, Some(map_indent.clone()));
                        props.insert(&UNIT_INDENT, Some(unit_map_indent.clone()));
                    }
                    "FlowSequence" => {
                        props.insert(&INDENT, Some(seq_indent.clone()));
                        props.insert(&UNIT_INDENT, Some(unit_seq_indent.clone()));
                    }
                    "Stream" => {
                        props.insert(&INDENT, Some(root_indent.clone()));
                        props.insert(&UNIT_INDENT, Some(unit_root_indent.clone()));
                    }
                    _ => (),
                }
                match name {
                    "FlowMapping" | "FlowSequence" => {
                        props.insert(&FOLD, Some(flow_fold.clone()));
                        props.insert(&UNIT_FOLD, Some(unit_flow_fold.clone()));
                    }
                    "Item" | "Pair" | "BlockLiteral" => {
                        props.insert(&FOLD, Some(block_fold.clone()));
                        props.insert(&UNIT_FOLD, Some(unit_block_fold.clone()));
                    }
                    _ => (),
                }
                match term {
                    18 => props.insert(&OPENED_BY, vec!["[".into()]),
                    19 => props.insert(&CLOSED_BY, vec!["]".into()]),
                    32 => props.insert(&OPENED_BY, vec!["{".into()]),
                    33 => props.insert(&CLOSED_BY, vec!["}".into()]),
                    _ if term == top => {
                        props.insert(&LANGUAGE_DATA, Some(stock_data_facet().clone()))
                    }
                    _ => (),
                }
            },
        )
        .extend(&[super::highlight::stock_style_tags()])
    });
    &TYPES
}

pub(super) fn stock_root_type() -> &'static NodeType {
    stock_node_types()
        .get(tables::TOP_RULE[1])
        .expect("YAML top term")
}

const MAX_PARSE_BYTES: usize = 1 << 20;
const MAX_PARSE_UNITS: usize = 1 << 20;
const MAX_TREE_DEPTH: usize = 128;
const LEZER_BUFFER_UNITS: usize = 1024;

#[derive(Debug)]
pub(super) struct Cache {
    tree: SyntaxTree,
    pub(super) reuse: ReuseStats,
}

pub(super) struct Parsed {
    pub(super) root: Node,
    pub(super) strict: Option<Cache>,
    pub(super) recovered: bool,
}

pub(super) fn parse(
    text: &Text,
    prefix: Option<(&Cache, Option<usize>)>,
    lone_cr_breaks: bool,
) -> Parsed {
    parse_pinned(text, prefix, false, lone_cr_breaks).unwrap_or_else(|_| Parsed {
        root: parser::parse(text.as_str()),
        strict: None,
        recovered: true,
    })
}

pub(super) fn parse_strict(text: &Text, lone_cr_breaks: bool) -> Result<Parsed, ParseError> {
    parse_pinned(text, None, true, lone_cr_breaks)
}

pub(crate) fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    check_size(source)?;
    let (mut tree, _) = finish_tree(source, PARSER.parse(source), strict)?;
    // Match the pinned unbuffered tree. The packed tree can wrap starts
    // that precede the buffer base. Keep the original byte ranges instead.
    move_leading_comments(&mut tree);
    Ok(tree)
}

pub(crate) fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    check_unit_size(source.len())?;
    // Only the stock hooks run here. Their cursor math counts units,
    // and they classify surrogates without decoding source text.
    PARSER
        .raw()
        .parse_lr_utf16(source, strict)
        .map(raw_unit_tree)
}

pub(crate) fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    if let (Some(first), Some(last)) = (ranges.first(), ranges.last())
        && let Some(span) = source.get(first.start..last.end)
    {
        // The LR engine's work and tree extent count the span, including gaps.
        check_unit_size(span.len()).map_err(|error| error.map_offset(|at| at + first.start))?;
    }
    PARSER
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(raw_unit_tree)
}

fn raw_unit_tree(raw: codemirror_syntax::SyntaxTree) -> SyntaxTree {
    let mut tree = SyntaxTree::from_raw(raw);
    move_leading_comments(&mut tree);
    tree
}

pub(in crate::language) fn move_leading_comments(tree: &mut SyntaxTree) {
    // Physical output has already placed the skipped tokens. Rewriting its
    // children would also discard the fragment proof for the next edit.
    if !tree.raw().has_fragment_objects() {
        tree.move_preceding_children(raw_comment_mapping);
    }
}

fn raw_comment_mapping<'a>(
    comment: SyntaxNode<'a>,
    mut node: SyntaxNode<'a>,
) -> Option<SyntaxNode<'a>> {
    if comment.name() != "Comment" {
        return None;
    }
    let comment = comment.range();
    // The zero-width implicit map start puts the last skipped comment
    // before the first Pair, inside the mapping, in the pinned tree.
    loop {
        let range = node.range();
        if range.start > comment.start || range.end < comment.end {
            return None;
        }
        let first = node.children().next()?;
        if node.name() == "BlockMapping"
            && first.name() == "Pair"
            && first.range().start >= comment.end
        {
            return Some(node);
        }
        node = first;
    }
}

pub(super) fn check_size(source: &str) -> Result<(), ParseError> {
    if source.len() > MAX_PARSE_BYTES {
        return Err(ParseError::LimitExceeded { offset: 0 });
    }
    Ok(())
}

pub(super) fn check_unit_size(length: usize) -> Result<(), ParseError> {
    if length > MAX_PARSE_UNITS {
        return Err(ParseError::LimitExceeded { offset: 0 });
    }
    Ok(())
}

fn parse_pinned(
    text: &Text,
    prefix: Option<(&Cache, Option<usize>)>,
    strict: bool,
    lone_cr_breaks: bool,
) -> Result<Parsed, ParseError> {
    let original = text.as_str();
    check_size(original)?;
    let input = NormalizedInput::for_text(text, lone_cr_breaks);
    let source = &input.text;
    let fragment = prefix.map(|(cache, first_edit)| {
        let end = first_edit.map_or(source.len(), |at| {
            // A boundary after CR may join or split a CRLF pair.
            let at = at - usize::from(at > 0 && original.as_bytes()[at - 1] == b'\r');
            input.normalized_byte(at)
        });
        TreeFragment {
            tree: &cache.tree,
            old_range: 0..end,
            new_range: 0..end,
        }
    });
    let (tree, recovered) = if strict {
        finish_tree(source, PARSER.parse(source), true)
    } else {
        // Recover separately, but retain any proven strict checkpoints before
        // the error. A later edit can resume there without reusing error nodes.
        PARSER
            .parse_incremental_with_glr(source, fragment.as_slice())
            .map(|(tree, error)| (tree, error.is_some()))
    }
    .map_err(|error| error.map_offset(|at| input.original_byte(at)))?;
    let root = convert(
        tree.root(),
        &|at| input.original_byte(at),
        input.text.as_ref(),
        false,
        0,
    )?;
    let cache = tree.has_incremental_state().then(|| {
        let mut reuse = tree.reuse_stats();
        reuse.resumed_at = input.original_byte(reuse.resumed_at);
        Cache { tree, reuse }
    });
    Ok(Parsed {
        root,
        strict: cache,
        recovered,
    })
}

fn finish_tree(
    source: &str,
    lr: Result<SyntaxTree, ParseError>,
    strict: bool,
) -> Result<(SyntaxTree, bool), ParseError> {
    let result = match lr {
        Err(ParseError::Ambiguous { .. }) => PARSER.parse_glr(source),
        result => result,
    };
    match result {
        Err(ParseError::UnexpectedToken { .. }) if !strict => {
            PARSER.parse_recovering(source).map(|tree| (tree, true))
        }
        result => result.map(|tree| (tree, false)),
    }
}

pub(super) fn project_published(tree: &SyntaxTree, original: &str) -> Result<Parsed, ParseError> {
    let root = convert(tree.root(), &std::convert::identity, original, true, 0)?;
    Ok(Parsed {
        root,
        strict: None,
        recovered: false,
    })
}

fn convert(
    node: SyntaxNode<'_>,
    original_byte: &impl Fn(usize) -> usize,
    source: &str,
    collapse_crlf: bool,
    depth: usize,
) -> Result<Node, ParseError> {
    if depth == MAX_TREE_DEPTH {
        return Err(ParseError::LimitExceeded {
            offset: original_byte(node.range().start),
        });
    }
    let kind = match node.name() {
        "⚠" => Error,
        "DirectiveEnd" => DirectiveEnd,
        "DocEnd" => DocEnd,
        "-" => Dash,
        "?" => Question,
        "Literal" => Literal,
        "QuotedLiteral" => QuotedLiteral,
        "Anchor" => Anchor,
        "Alias" => Alias,
        "Tag" => Tag,
        "BlockLiteralContent" => BlockLiteralContent,
        "Comment" => Comment,
        "Stream" => Stream,
        "BOM" => Bom,
        "Document" => Document,
        "]" => CloseBracket,
        "[" => OpenBracket,
        "FlowSequence" => FlowSequence,
        "Item" => Item,
        "Tagged" => Tagged,
        "Anchored" => Anchored,
        "FlowMapping" => FlowMapping,
        "Pair" => Pair,
        "Key" => Key,
        ":" => Colon,
        "," => Comma,
        "}" => CloseBrace,
        "{" => OpenBrace,
        "BlockSequence" => BlockSequence,
        "BlockMapping" => BlockMapping,
        "BlockLiteral" => BlockLiteral,
        "BlockLiteralHeader" => BlockLiteralHeader,
        "Directive" => Directive,
        "DirectiveName" => DirectiveName,
        "DirectiveContent" => DirectiveContent,
        _ => unreachable!("named node from the pinned YAML grammar"),
    };
    let parsed_range = node.range();
    let range = original_byte(parsed_range.start)..original_byte(parsed_range.end);
    let mut children: Vec<Node> = Vec::new();
    for child in node.children() {
        let mut child = convert(child, original_byte, source, collapse_crlf, depth + 1)?;
        if let Some(comment) = children.last().filter(|node| node.kind == Comment)
            && let Some(mapping) = leading_mapping(&mut child, comment)
        {
            // Lezer inserts a context record before trailing skipped nodes on
            // the zero-width map-start shift. This puts the last skipped
            // comment inside the mapping in the published tree.
            mapping.children.insert(0, children.pop().unwrap());
        }
        children.push(child);
    }
    let mut converted = Node::new(kind, range, children);
    converted.term = Some(node.term());
    if kind != Stream
        && converted.child_order == super::ChildOrder::Overlapping
        && fits_lezer_buffer(&source[parsed_range], collapse_crlf)
    {
        converted.child_order = super::ChildOrder::BufferedOverlap;
    }
    Ok(converted)
}

fn fits_lezer_buffer(source: &str, collapse_crlf: bool) -> bool {
    let mut units = source.encode_utf16().peekable();
    let mut count = 0;
    while let Some(unit) = units.next() {
        if collapse_crlf && unit == u16::from(b'\r') && units.peek() == Some(&u16::from(b'\n')) {
            continue;
        }
        count += 1;
        if count > LEZER_BUFFER_UNITS {
            return false;
        }
    }
    true
}

fn leading_mapping<'a>(mut node: &'a mut Node, comment: &Node) -> Option<&'a mut Node> {
    loop {
        if node.range.start > comment.range.start || node.range.end < comment.range.end {
            return None;
        }
        let first = node.children.first()?;
        if node.kind == BlockMapping && first.kind == Pair && first.range.start >= comment.range.end
        {
            return Some(node);
        }
        node = node.children.first_mut()?;
    }
}
