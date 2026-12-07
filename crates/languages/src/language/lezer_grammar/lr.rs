use std::{ops::Range, sync::LazyLock};

use crate::{ChangeSet, Text};

use super::{
    super::{
        editor_line_policy::EditorLinePolicy,
        lezer::{
            CLOSED_BY, FOLD, GROUP, LANGUAGE_DATA, LanguageFacet, NodeTypes, OPENED_BY, ParseError,
            Parser, ReuseStats, SyntaxTree, UNIT_FOLD, UnitIndex, parse_byte_input, stock_fold,
            stock_unit_fold,
        },
    },
    LezerNodeKind, Node, highlight, parser, tables,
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
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| node_types(true));
    &TYPES
}

fn grammar_node_types() -> &'static NodeTypes {
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| node_types(false));
    &TYPES
}

fn node_types(editor_props: bool) -> NodeTypes {
    NodeTypes::new(
        tables::NODE_NAMES,
        tables::REPEAT_NODE_COUNT,
        tables::TOP_TERM,
        &[0, 1, 2],
        |term, name, props| match term {
            tables::TOP_TERM if editor_props => {
                props.insert(&LANGUAGE_DATA, Some(stock_data_facet().clone()));
            }
            4 => props.insert(&GROUP, vec!["Declaration".into(), "Declaration".into()]),
            5 | 13 | 20..=24 | 26 | 28 | 30 | 32 | 33 | 36 | 37 | 40 | 46 => {
                props.insert(&GROUP, vec!["Expression".into()]);
            }
            48 | 50 | 57 | 60 | 62 | 65 | 66 | 72 | 79 | 82 | 84 | 87 | 89 | 92 | 94 | 96 => {
                props.insert(&GROUP, vec!["Declaration".into()]);
            }
            6 => props.insert(&OPENED_BY, vec!["[".into()]),
            7 => props.insert(&CLOSED_BY, vec!["]".into()]),
            15 => props.insert(&OPENED_BY, vec!["{".into()]),
            16 => props.insert(&CLOSED_BY, vec!["}".into()]),
            34 => props.insert(&OPENED_BY, vec!["(".into()]),
            35 => props.insert(&CLOSED_BY, vec![")".into()]),
            _ if editor_props
                && matches!(name, "Body" | "TokensBody" | "SkipBody" | "PrecedenceBody") =>
            {
                props.insert(&FOLD, Some(stock_fold()));
                props.insert(&UNIT_FOLD, Some(stock_unit_fold()));
            }
            _ => (),
        },
    )
    .extend(&[highlight::stock_styles()])
}

#[derive(Debug)]
pub(super) struct Cache {
    pub(super) tree: SyntaxTree,
    pub(super) reuse: ReuseStats,
    pub(super) unit_coordinates: bool,
}

/// Parse original grammar source without normalizing editor line breaks.
/// Ranges use the source's UTF-8 bytes. A line comment ends at LF or EOF.
/// Strict parsing skips recovery after a stall. Either mode can reach a
/// native parser limit. Unlike [`super::LezerDocument`], this API does not
/// fall back to a local parser. It has the same grammar properties as
/// [`parse_raw_utf16`]. Project the unit layout to byte ranges in both modes.
pub fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    parse_byte_input(source, |units| parse_raw_utf16(units, strict))
}

/// Parse the full source as exact UTF-16 code units, including lone surrogates.
/// Node ranges and error offsets count units. Line breaks are not normalized.
/// Strict mode does not recover. Recovery is bounded and can return a partial
/// tree. Either mode can reach a parser limit. There is no fragment reuse or
/// local-parser fallback.
///
/// The tree has grammar node properties, including bracket roles, groups,
/// and highlight tags, but no editor language scope, fold rules, or data facet.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    let tree = PARSER.raw().parse_dfa_utf16(source, strict)?;
    Ok(SyntaxTree::from_raw(tree).with_grammar_rows(grammar_node_types().clone()))
}

/// Parse selected units of one document. The DFA skips gaps, and keyword
/// specialization reads only selected units. Tree positions retain the gaps.
pub(crate) fn parse_unit_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_dfa_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

pub(crate) fn parse_unit_attachment(
    text: &crate::utf16::Text,
    strict: bool,
    previous: Option<(&SyntaxTree, &crate::utf16::Text, &crate::utf16::ChangeDesc)>,
) -> Result<SyntaxTree, ParseError> {
    let previous = previous.map(|(tree, text, changes)| (tree.raw(), text, changes));
    PARSER
        .raw()
        .parse_lezer_unit_attachment(&text.to_units(), strict, previous)
        .map(SyntaxTree::from_raw)
}

pub(super) fn parse_physical_editor(
    text: &Text,
    line_policy: EditorLinePolicy,
    strict: bool,
    previous: Option<(&Cache, &Text, &ChangeSet)>,
    open_edges: [bool; 2],
) -> Result<(Vec<Node>, Cache), ParseError> {
    // Even a short donor can supply an object after an insertion. The
    // fragment cursor tests eligibility against the new input length.
    let current = line_policy.input(text);
    let (index, units) = UnitIndex::new(&current.text);
    let mut gaps = Vec::new();
    if let Some((cache, before, changes)) = previous.filter(|(cache, _, _)| cache.unit_coordinates)
    {
        let prior = line_policy.input(before);
        let (old_index, _) = UnitIndex::new(&prior.text);
        let desc = changes.desc(before.len()).expect("accepted edits");
        for (a, b) in desc.gaps() {
            let gap = &text.as_str()[b.clone()];
            let left = usize::from(b.start != 0 && gap.starts_with('\n'));
            let right = usize::from(b.end != text.len() && gap.ends_with('\r'));
            if gap.len() > left + right {
                let old = old_index.unit_at_boundary(prior.normalized_byte(a.start + left))
                    ..old_index.unit_at_boundary(prior.normalized_byte(a.end - right));
                let new = index.unit_at_boundary(current.normalized_byte(b.start + left))
                    ..index.unit_at_boundary(current.normalized_byte(b.end - right));
                gaps.push((cache.tree.raw(), old, new));
            }
        }
    }
    let byte = |at| current.original_byte(index.byte_at(at));
    PARSER
        .raw()
        .parse_forward_unit_fragments(&units, strict, gaps.into_iter(), open_edges)
        .map_err(|e| e.map_offset(byte))
        .map(|tree| {
            let tree = SyntaxTree::from_raw(tree);
            (
                nodes(&tree, byte),
                Cache {
                    tree,
                    reuse: ReuseStats::default(),
                    unit_coordinates: true,
                },
            )
        })
}

pub(super) fn parse(
    text: &Text,
    reuse: Option<(&SyntaxTree, &Text, &ChangeSet)>,
    line_policy: EditorLinePolicy,
) -> (Vec<Node>, Option<Cache>) {
    let input = line_policy.input(text);
    let fragments = reuse.map_or_else(Vec::new, |(tree, before, changes)| {
        let old_input = line_policy.input(before);
        let desc = changes.desc(before.len()).expect("validated Lezer edits");
        desc.gaps()
            .filter_map(|(old, new)| {
                // A changed neighbor can split or join CRLF. Exclude that unit
                // before mapping either end to normalized parser coordinates.
                let gap = &text.as_str()[new.clone()];
                let left = usize::from(new.start != 0 && gap.starts_with('\n'));
                let right = usize::from(new.end != text.len() && gap.ends_with('\r'));
                (gap.len() > left + right).then(|| codemirror_syntax::TreeFragment {
                    tree: tree.raw(),
                    old_range: old_input.normalized_byte(old.start + left)
                        ..old_input.normalized_byte(old.end - right),
                    new_range: input.normalized_byte(new.start + left)
                        ..input.normalized_byte(new.end - right),
                })
            })
            .collect()
    });
    if let Ok(tree) = PARSER
        .raw()
        .parse_incremental_lezer_recovering(&input.text, &fragments)
        .map(SyntaxTree::from_raw)
    {
        let mut reuse = tree.reuse_stats();
        reuse.resumed_at = input.original_byte(reuse.resumed_at);
        let nodes = nodes(&tree, |at| input.original_byte(at));
        (
            nodes,
            tree.has_incremental_state().then_some(Cache {
                tree,
                reuse,
                unit_coordinates: false,
            }),
        )
    } else {
        let mut nodes = parser::parse(&input.text);
        for node in &mut nodes {
            node.range = input.original_byte(node.range.start)..input.original_byte(node.range.end);
        }
        (nodes, None)
    }
}

pub(super) fn nodes(tree: &SyntaxTree, byte: impl Fn(usize) -> usize) -> Vec<Node> {
    let mut stack = vec![(tree.root(), None::<usize>)];
    let mut nodes: Vec<Node> = Vec::new();
    while let Some((syntax, parent)) = stack.pop() {
        let id = nodes.len();
        let range = syntax.range();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        nodes.push(Node {
            kind: LezerNodeKind::from_name(syntax.name()),
            term: Some(syntax.term()),
            range: byte(range.start)..byte(range.end),
            parent,
            children: Vec::new(),
        });
        stack.extend(syntax.children().rev().map(|child| (child, Some(id))));
    }
    nodes
}

#[cfg(test)]
mod tests {
    #[test]
    fn published_tables_parse_specialized_tokens() {
        use super::LezerNodeKind::*;
        let source = "// 😀\r\n@top Main { @digit+ }\r\n@external propSource p from 'src'";
        let (nodes, cache) = super::parse(
            &crate::Text::new(source),
            None,
            super::EditorLinePolicy::Default,
        );
        assert!(cache.is_some());
        let leaves: Vec<_> = nodes
            .iter()
            .filter(|node| node.children.is_empty())
            .map(|node| (node.kind, &source[node.range.clone()]))
            .collect();
        assert_eq!(
            leaves,
            [
                (LineComment, "// 😀"),
                (AtTop, "@top"),
                (RuleName, "Main"),
                (OpenBrace, "{"),
                (CharClass, "@digit"),
                (Plus, "+"),
                (CloseBrace, "}"),
                (AtExternal, "@external"),
                (PropSource, "propSource"),
                (Name, "p"),
                (From, "from"),
                (Literal, "'src'"),
            ]
        );
        assert_eq!(nodes[0].range, 0..source.len());
    }
}
