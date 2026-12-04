//! Generated parser tables from @lezer/json 1.0.3.
//! See docs/licenses/codemirror-lang-json.txt.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use super::{JsonNodeKind, Node};
use crate::language::lezer::{
    CLOSED_BY, FOLD, INDENT, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, NodeTypes,
    OPENED_BY, ParseError, Parser, STYLE_RULES, StyleRules, SyntaxTree, UNIT_FOLD, UNIT_INDENT,
    indent::stock_json_indent, stock_fold, stock_unit_fold,
};

use codemirror_syntax::STOCK_JSON_GRAMMAR;

pub(super) static PARSER: LazyLock<Parser> =
    LazyLock::new(|| Parser::from_raw(codemirror_syntax::Parser::stock_json()));

/// Parse the full JSON source without editor line normalization. Ranges use
/// UTF-8 bytes. Strict mode stops when no branch can advance. Both modes are
/// bounded and may fail without producing a tree. This is not JSON lint.
///
/// The tree has grammar bracket roles, highlight tags, and bidi isolation,
/// but no CodeMirror fold, indent, or language data properties.
pub fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    let tree = if strict {
        PARSER.parse_editor_strict(source)
    } else {
        PARSER.parse_incremental_json_recovering(source, &[])
    }?;
    Ok(with_grammar_node_types(tree))
}

/// Parse disjoint parts of the original bytes with the bare grammar. Check
/// nonoverlapping, ordered ranges with both endpoints on scalar boundaries.
/// Tree positions count from the first range and retain gaps. Errors use
/// absolute bytes. A recovery position inside a pair maps to its scalar's
/// first byte. No line breaks are normalized. Work limits still apply.
pub fn parse_raw_ranges(
    source: &str,
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    super::parse_byte_ranges(source, ranges, |units, ranges| {
        parse_raw_utf16_ranges(units, ranges, strict)
    })
}

/// Parse the full sequence of UTF-16 units, including lone surrogates. Node
/// ranges and error offsets use code units. This path does not reuse fragments.
/// Ordinary parses use the pinned packed layout only when it preserves exact
/// UTF-16 offsets and keeps lookahead records out of the named tree.
/// The tree has the same grammar properties as [`parse_raw`].
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_json_units(source, strict)
        .map(|tree| with_grammar_node_types(SyntaxTree::from_raw(tree)))
}

pub(crate) fn parse_unit_fragments(
    source: Vec<u16>,
    strict: bool,
    fragments: &[codemirror_syntax::TreeFragment<'_>],
    revision: Option<(&SyntaxTree, &crate::utf16::Text, &crate::utf16::ChangeDesc)>,
) -> Result<SyntaxTree, ParseError> {
    let parser = PARSER.raw();
    let result = if !strict
        && let Some((tree, before, changes)) = revision
        && tree.raw().has_json_recovery_candidate()
    {
        parser.parse_json_unit_attachment_revision(
            source,
            strict,
            fragments,
            (tree.raw(), &before.to_units(), changes),
        )
    } else {
        parser.parse_incremental_json_units(source, strict, fragments)
    };
    result.map(SyntaxTree::from_raw)
}

/// Parse only the selected ranges of a UTF-16 input with the bare grammar.
/// Skipped units are not tokenized. Tree positions count from the start of
/// the first range and include gaps. Errors use absolute input offsets.
/// Ranges must be ordered, nonoverlapping, and within the input. An empty
/// list selects an empty input. Work limits still apply.
pub fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_json_unit_ranges(source, ranges, strict)
        .map(|tree| with_grammar_node_types(SyntaxTree::from_raw(tree)))
}

fn with_grammar_node_types(tree: SyntaxTree) -> SyntaxTree {
    tree.with_grammar_rows(grammar_node_types().clone())
}

const KINDS: [JsonNodeKind; 17] = {
    use JsonNodeKind::*;
    [
        Error,
        JsonText,
        True,
        False,
        Null,
        Number,
        String,
        CloseBrace,
        OpenBrace,
        Object,
        Property,
        PropertyName,
        Colon,
        Comma,
        CloseBracket,
        OpenBracket,
        Array,
    ]
};

pub(crate) fn stock_data_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::with_utf16_default(
            Some(super::editor_language_data()),
            Some(super::unit_syntax::stock_data()),
        )
    });
    &FACET
}

fn grammar_node_types() -> &'static NodeTypes {
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| {
        NodeTypes::new(
            STOCK_JSON_GRAMMAR.node_names,
            STOCK_JSON_GRAMMAR.repeat_node_count,
            STOCK_JSON_GRAMMAR.top_rule[1],
            &[0],
            |term, _, props| {
                let Some(&kind) = KINDS.get(usize::from(term)) else {
                    return;
                };
                use JsonNodeKind::*;
                match kind {
                    CloseBrace => props.insert(&OPENED_BY, vec!["{".into()]),
                    OpenBrace => props.insert(&CLOSED_BY, vec!["}".into()]),
                    CloseBracket => props.insert(&OPENED_BY, vec!["[".into()]),
                    OpenBracket => props.insert(&CLOSED_BY, vec!["]".into()]),
                    _ => (),
                }
                if kind.isolates_direction() {
                    props.insert(&ISOLATE, Some(Isolation::Auto));
                }
                if let Some(tags) = kind.highlight() {
                    props.insert(&STYLE_RULES, StyleRules::normal(tags));
                }
            },
        )
    });
    &TYPES
}

pub(crate) fn stock_node_types() -> &'static NodeTypes {
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| {
        let indent = stock_json_indent();
        let unit_indent = super::unit_syntax::stock_indent_rules();
        let mounted_indent = super::unit_syntax::stock_lr_indent_rules();
        let unit_fold: super::JsonUnitFold = Arc::new(|node, _| node.fold_inside());
        let container_index = |name: &str| match name {
            "Object" => Some(0),
            "Array" => Some(1),
            _ => None,
        };
        grammar_node_types().extend(&[
            LANGUAGE_DATA.add(|row| row.is_top().then(|| Some(stock_data_facet().clone()))),
            FOLD.add(move |row| container_index(row.name()).map(|_| Some(stock_fold()))),
            INDENT.add(move |row| container_index(row.name()).map(|i| Some(indent[i].clone()))),
            super::UNIT_FOLD
                .add(move |row| container_index(row.name()).map(|_| Some(unit_fold.clone()))),
            super::UNIT_INDENT
                .add(move |row| container_index(row.name()).map(|i| Some(unit_indent[i].clone()))),
            UNIT_FOLD.add(move |row| container_index(row.name()).map(|_| Some(stock_unit_fold()))),
            UNIT_INDENT.add(move |row| {
                container_index(row.name()).map(|i| Some(mounted_indent[i].clone()))
            }),
        ])
    });
    &TYPES
}

pub(super) fn term(kind: JsonNodeKind) -> u16 {
    KINDS
        .iter()
        .position(|&row| row == kind)
        .expect("JSON kind has a grammar term") as u16
}

pub(super) fn nodes(tree: &SyntaxTree) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut pending = vec![(None::<usize>, tree.root())];
    while let Some((parent, node)) = pending.pop() {
        let id = nodes.len();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        nodes.push(Node {
            kind: KINDS[usize::from(node.term())],
            range: node.range(),
            parent,
            children: Vec::with_capacity(node.children().len()),
        });
        pending.extend(node.children().rev().map(|child| (Some(id), child)));
    }
    nodes
}
