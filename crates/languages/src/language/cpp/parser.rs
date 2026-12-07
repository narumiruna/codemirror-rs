use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::Text;

use super::{
    super::{
        lezer::{
            CLOSED_BY, FOLD, GROUP, GrammarSpec, INDENT, ISOLATE, Isolation, LANGUAGE_DATA,
            LanguageFacet, LrFoldCallback, NodeTypes, OPENED_BY, ParseError, Parser, ReuseStats,
            SerializedTables, Specialization, Specializer, SyntaxTree, TreeFragment, UNIT_FOLD,
            UNIT_INDENT, stock_fold, stock_unit_comment_fold, stock_unit_fold,
        },
        line_projection::NormalizedInput,
    },
    Node, highlight, indent, recovery, tables, tokens, unit_indent, unit_syntax,
};

pub(super) static PARSER: LazyLock<Parser> = LazyLock::new(|| {
    Parser::deserialize_with_hooks(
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
        &[
            Specializer::context_free(362, tables::IDENTIFIERS),
            Specializer::context_free(33, &[("<", Specialization::Extend(383))]),
            Specializer::context_free(66, &[(">", Specialization::Extend(67))]),
            Specializer::context_free(369, tables::SCOPED_IDENTIFIERS),
        ],
    )
    .and_then(|parser| parser.with_dynamic_precedence(tables::DYNAMIC_PRECEDENCES))
    .expect("valid tables for the pinned C++ grammar")
    .with_cpp_recovery()
    .with_forward_unit_fragments()
});

#[test]
fn forked_range_and_completed_prefix_jobs_keep_packed_output() {
    use super::super::lezer::{packed_job_tests, session::RecoveringSession};
    packed_job_tests::verify(&PARSER, "cpp");
    packed_job_tests::verify_completed_prefix("T1 a(T2 *b);\nint before=1;\nint tail=1;", |s| {
        RecoveringSession::new_tracked_lezer(PARSER.raw(), s.to_owned(), false)
    });
}

pub(crate) fn stock_data_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::with_utf16_default(
            Some(super::language_data()),
            Some(unit_syntax::stock_data()),
        )
    });
    &FACET
}

pub(crate) fn stock_node_types() -> &'static NodeTypes {
    static COMMENT_FOLD: LazyLock<LrFoldCallback> =
        LazyLock::new(|| Arc::new(|node, _| node.cpp_fold_range()));
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| {
        let top = tables::TOP_RULE[1];
        // Structural properties from SHA-512-pinned @lezer/cpp 1.1.6.
        NodeTypes::new(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            top,
            &[
                0, 3, 4, 5, 6, 7, 10, 297, 298, 299, 300, 301, 302, 303, 304, 305, 306, 308, 349,
                350,
            ],
            |term, name, props| {
                if let Some(rule) = indent::stock_strategy(term, name) {
                    props.insert(&INDENT, Some(rule.clone()));
                }
                if let Some(rule) = unit_indent::stock_strategy(term, name) {
                    props.insert(&UNIT_INDENT, Some(rule));
                }
                if term == top {
                    props.insert(&LANGUAGE_DATA, Some(stock_data_facet().clone()));
                }
                // Exact fold rows from SHA-512-pinned @codemirror/lang-cpp 6.0.3.
                match term {
                    5 => {
                        props.insert(&FOLD, Some(COMMENT_FOLD.clone()));
                        props.insert(&UNIT_FOLD, Some(stock_unit_comment_fold()));
                    }
                    78 | 126 | 136 | 260 => {
                        props.insert(&FOLD, Some(stock_fold()));
                        props.insert(&UNIT_FOLD, Some(stock_unit_fold()));
                    }
                    _ => {}
                }
                let group = match term {
                    1
                    | 8
                    | 11
                    | 15..=17
                    | 19
                    | 71
                    | 72
                    | 100..=102
                    | 104
                    | 191
                    | 208
                    | 229
                    | 242
                    | 243
                    | 270..=272
                    | 277
                    | 280..=282
                    | 284..=287
                    | 290
                    | 292..=296 => Some("Expression"),
                    18 | 25..=27 | 43 | 255..=258 | 262 | 263 | 265 | 266 => Some("Type"),
                    126 | 129 | 147 | 150 | 152 | 153 | 158 | 160 | 163 | 164 | 166 | 168 | 170
                    | 172 | 174 | 176 | 178 | 179 | 188 => Some("Statement"),
                    _ => None,
                };
                if let Some(group) = group {
                    props.insert(&GROUP, vec![group.into()]);
                }
                match term {
                    4 | 5 | 8 | 10 => props.insert(&ISOLATE, Some(Isolation::Auto)),
                    12 => props.insert(&OPENED_BY, vec!["(".into()]),
                    13 => props.insert(&CLOSED_BY, vec![")".into()]),
                    51 => props.insert(&CLOSED_BY, vec!["}".into()]),
                    52 => props.insert(&OPENED_BY, vec!["{".into()]),
                    53 => props.insert(&CLOSED_BY, vec!["]".into()]),
                    54 => props.insert(&OPENED_BY, vec!["[".into()]),
                    _ => {}
                }
            },
        )
        .extend(&[highlight::stock_style_tags()])
    });
    &TYPES
}

const MAX_RECOVERY_SEED_BYTES: usize = 16 * 1024;

#[derive(Debug)]
pub(super) struct Cache {
    tree: SyntaxTree,
    pub(super) reuse: ReuseStats,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ParseKind {
    Complete,
    Recovered,
    // Local repairs can introduce markers that are not real grammar rows.
    Fallback,
}

pub(super) fn parse(
    source: &Text,
    prefix: Option<(&Cache, usize)>,
    lone_cr_breaks: bool,
) -> (Vec<Node>, ParseKind, Option<Cache>) {
    let normalized = NormalizedInput::for_text(source, lone_cr_breaks);
    let byte = |at| normalized.original_byte(at);
    let fragment = prefix.map(|(cache, mut end)| {
        // The edit can join or split CRLF at the prefix boundary.
        if end > 0 && source.as_str().as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        let end = normalized.normalized_byte(end);
        TreeFragment {
            tree: &cache.tree,
            old_range: 0..end,
            new_range: 0..end,
        }
    });
    let input = normalized.text.as_ref();
    let failure = match PARSER.parse_incremental(input, fragment.clone()) {
        Ok(tree) => {
            let mut reuse = tree.reuse_stats();
            reuse.resumed_at = byte(reuse.resumed_at);
            let nodes = project(&tree, input.len(), source.len(), None, byte);
            return (nodes, ParseKind::Complete, Some(Cache { tree, reuse }));
        }
        Err(error) => match try_glr(input, error) {
            Ok(tree) => {
                return (
                    project(&tree, input.len(), source.len(), None, byte),
                    ParseKind::Complete,
                    None,
                );
            }
            Err(error) => error,
        },
    };
    if let ParseError::UnexpectedToken { offset, .. } = failure {
        // The size limit applies to repeating strict LR for checkpoints,
        // not to bounded recovery. Large inputs keep no recovery seed.
        let recovered = if input.len() <= MAX_RECOVERY_SEED_BYTES {
            PARSER.parse_incremental_recovering(input, fragment.as_slice())
        } else {
            PARSER.parse_recovering(input)
        };
        if let Ok(tree) = recovered {
            let nodes = project(&tree, input.len(), source.len(), None, byte);
            let cache = tree.has_incremental_state().then_some(Cache {
                tree,
                reuse: ReuseStats::default(),
            });
            return (nodes, ParseKind::Recovered, cache);
        }
        if let Some((tree, cutoff, hole)) = recovery::recover(input, offset) {
            return (
                project(&tree, cutoff, source.len(), hole, byte),
                ParseKind::Fallback,
                None,
            );
        }
    }
    let mut nodes = vec![Node {
        term: tables::TOP_RULE[1],
        range: 0..source.len(),
        parent: None,
        children: Vec::new(),
    }];
    add_node(&mut nodes, 0, 0..source.len(), Some(0));
    (nodes, ParseKind::Fallback, None)
}

pub(crate) fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    super::super::lezer::parse_byte_input(source, |units| parse_raw_utf16(units, strict))
}

/// Parse the original UTF-16 units. Ranges and strict error offsets count
/// units. Do not retain checkpoints or project editor line endings.
/// Permissive parsing uses bounded grammar recovery, without editor fallback.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

pub(crate) fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

pub(super) fn parse_editor_strict(
    source: &Text,
    lone_cr_breaks: bool,
) -> Result<Vec<Node>, ParseError> {
    let input = NormalizedInput::for_text(source, lone_cr_breaks);
    let byte = |at| input.original_byte(at);
    let tree = parse_tree(&input.text).map_err(|error| error.map_offset(byte))?;
    Ok(project(&tree, input.text.len(), source.len(), None, byte))
}

pub(super) fn parse_tree(source: &str) -> Result<SyntaxTree, ParseError> {
    PARSER.parse(source).or_else(|error| try_glr(source, error))
}

fn try_glr(source: &str, error: ParseError) -> Result<SyntaxTree, ParseError> {
    match error {
        ParseError::Ambiguous { .. } => PARSER.parse_glr_pruned(source),
        other => Err(other),
    }
}

pub(super) fn published_nodes(tree: &SyntaxTree) -> Vec<Node> {
    let end = tree.root().range().end;
    project(tree, end, end, None, |at| at)
}

fn project(
    tree: &SyntaxTree,
    cutoff: usize,
    source_len: usize,
    hole: Option<Range<usize>>,
    byte: impl Fn(usize) -> usize,
) -> Vec<Node> {
    let hole = hole.map(|range| byte(range.start)..byte(range.end));
    let mut pending = vec![(tree.root(), None::<usize>)];
    let mut nodes = Vec::new();
    let mut missing = Vec::new();
    while let Some((syntax, parent)) = pending.pop() {
        let range = syntax.range();
        let synthesized = parent.is_some() && range.start >= cutoff && range.end > cutoff;
        let term = if synthesized { 0 } else { syntax.term() };
        let start = byte(range.start.min(cutoff));
        let end = byte(range.end.min(cutoff));
        let id = add_node(&mut nodes, term, start..end, parent);
        if !synthesized {
            // A synthetic anonymous terminator is not in the shared tree.
            if parent.is_some()
                && range.end > cutoff
                && !syntax
                    .children()
                    .any(|child| child.range().end == range.end)
            {
                missing.push((id, end));
            }
            pending.extend(syntax.children().rev().map(|child| (child, Some(id))));
        }
    }
    for (id, end) in missing {
        add_node(&mut nodes, 0, end..end, Some(id));
    }
    nodes[0].range = 0..source_len;
    let parsed_end = byte(cutoff);
    if parsed_end < source_len {
        add_node(&mut nodes, 0, parsed_end..source_len, Some(0));
    }
    if let Some(hole) = hole {
        let mut parent = 0;
        while let Some(inner) = nodes[parent]
            .children
            .iter()
            .copied()
            .find(|&id| nodes[id].range.start < hole.start && hole.end < nodes[id].range.end)
        {
            parent = inner;
        }
        let at = nodes[parent]
            .children
            .partition_point(|&id| nodes[id].range.start < hole.start);
        let id = add_node(&mut nodes, 0, hole, None);
        nodes[id].parent = Some(parent);
        nodes[parent].children.insert(at, id);
    }
    nodes
}

fn add_node(nodes: &mut Vec<Node>, term: u16, range: Range<usize>, parent: Option<usize>) -> usize {
    let id = nodes.len();
    nodes.push(Node {
        term,
        range,
        parent,
        children: Vec::new(),
    });
    if let Some(parent) = parent {
        nodes[parent].children.push(id);
    }
    id
}
