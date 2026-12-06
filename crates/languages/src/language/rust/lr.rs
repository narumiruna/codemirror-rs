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
            SerializedTables, Specializer, SyntaxTree, TreeFragment, UNIT_FOLD, UNIT_INDENT,
            stock_unit_comment_fold, stock_unit_fold,
        },
        line_projection::NormalizedInput,
    },
    Node, RustNodeKind, highlight,
    indent::{stock_strategy, stock_unit_strategy},
    tables, tokens,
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
        &[Specializer::context_free(
            tables::IDENTIFIER,
            tables::KEYWORDS,
        )],
    )
    .expect("valid tables for the pinned Rust grammar")
});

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
    static FOLD_CALLBACK: LazyLock<LrFoldCallback> =
        LazyLock::new(|| Arc::new(|node, _| node.rust_fold_range()));
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| {
        let top = tables::TOP_RULE[1];
        NodeTypes::new(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            top,
            &[0, 6, 7, 264],
            |term, name, props| {
                if term == top {
                    props.insert(&LANGUAGE_DATA, Some(stock_data_facet().clone()));
                }
                if let Some(rule) = stock_strategy(term) {
                    props.insert(&INDENT, Some(rule.clone()));
                }
                if let Some(rule) = stock_unit_strategy(term) {
                    props.insert(&UNIT_INDENT, Some(rule));
                }
                // Fold rows from @codemirror/lang-rust 6.0.2 dist/index.js.
                let unit_fold = if name == "BlockComment" {
                    Some(stock_unit_comment_fold())
                } else if name.ends_with("Block")
                    || name.ends_with("edTokens")
                    || name.ends_with("List")
                {
                    Some(stock_unit_fold())
                } else {
                    None
                };
                if let Some(rule) = unit_fold {
                    props.insert(&FOLD, Some(FOLD_CALLBACK.clone()));
                    props.insert(&UNIT_FOLD, Some(rule));
                }
                // Structural properties from @lezer/rust 1.0.3 dist/index.js.
                let group = match term {
                    4
                    | 5
                    | 13..=18
                    | 35
                    | 37..=39
                    | 43
                    | 54
                    | 56
                    | 58
                    | 59
                    | 61
                    | 64
                    | 112
                    | 118
                    | 122
                    | 124
                    | 125
                    | 134
                    | 135
                    | 137
                    | 139
                    | 140
                    | 142
                    | 144..=146
                    | 148
                    | 150..=155
                    | 159
                    | 160
                    | 166
                    | 168
                    | 170 => Some("Expression"),
                    21 | 23..=26 | 28 | 240 | 252..=260 | 262 => Some("Type"),
                    52 | 53 | 69 | 71..=74 | 77 | 83..=84 | 86..=88 | 90 | 91 | 93 | 94 => {
                        Some("Pattern")
                    }
                    _ if tables::STATEMENTS.contains(&term) => Some("Statement"),
                    _ => None,
                };
                if let Some(group) = group {
                    props.insert(&GROUP, vec![group.into()]);
                }
                match term {
                    4 | 6 | 7 | 35 => props.insert(&ISOLATE, Some(Isolation::Auto)),
                    10 => props.insert(&OPENED_BY, vec!["[".into()]),
                    41 => props.insert(&OPENED_BY, vec!["{".into()]),
                    42 => props.insert(&CLOSED_BY, vec!["}".into()]),
                    48 => props.insert(&CLOSED_BY, vec![")".into()]),
                    50 => props.insert(&OPENED_BY, vec!["(".into()]),
                    85 => props.insert(&CLOSED_BY, vec!["]".into()]),
                    _ => {}
                }
            },
        )
        .extend(&[highlight::stock_style_tags()])
    });
    &TYPES
}

const MAX_RECOVERY_RETRY_BYTES: usize = 16 * 1024;
const MAX_STRUCT_REPAIR_BYTES: usize = 128 * 1024;

#[derive(Debug)]
pub(super) struct Cache {
    tree: SyntaxTree,
    pub(super) reuse: ReuseStats,
}

pub(super) struct Parsed {
    pub(super) nodes: Vec<Node>,
    pub(super) cache: Option<Cache>,
    pub(super) recovered: bool,
}

pub(crate) fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    if strict {
        return super::super::lezer::parse_byte_input(source, |units| parse_raw_utf16(units, true));
    }
    match finish_strict(source, PARSER.parse(source)) {
        Err(ParseError::UnexpectedToken { .. }) => PARSER.parse_recovering(source),
        result => result,
    }
}

/// Parse Rust syntax from exact UTF-16 units. Ranges and error offsets count
/// units. Do not project line endings, install editor properties, or retain
/// checkpoints. Permissive parsing uses bounded grammar recovery and can
/// repair one missing type parameter closer before a struct body.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    let tree = PARSER.raw().parse_lr_utf16(source, strict)?;
    let tree = if !strict && source.len() < MAX_STRUCT_REPAIR_BYTES / size_of::<u16>() {
        repair_unit_struct_type_parameters(source, tree.root()).unwrap_or(tree)
    } else {
        tree
    };
    Ok(SyntaxTree::from_raw(tree))
}

fn repair_unit_struct_type_parameters(
    source: &[u16],
    root: codemirror_syntax::SyntaxNode<'_>,
) -> Option<codemirror_syntax::SyntaxTree> {
    let mut pending = vec![(root, false)];
    let at = loop {
        let (node, in_parameters) = pending.pop()?;
        let span = node.range();
        if in_parameters
            && node.is_error()
            && span.len() == 1
            && source.get(span.start) == Some(&u16::from(b'{'))
        {
            break span.start;
        }
        pending.extend(node.children().rev().map(|child| {
            let enters_parameters = node.name() == "StructItem" && child.name() == "TypeParamList";
            (child, in_parameters || enters_parameters)
        }));
    };
    let mut attempted = Vec::with_capacity(source.len() + 1);
    attempted.extend_from_slice(&source[..at]);
    attempted.push(u16::from(b'>'));
    attempted.extend_from_slice(&source[at..]);
    let mut repaired = PARSER.raw().parse_lr_utf16(&attempted, true).ok()?;
    repaired
        .project_missing_unit(at, |root| verified_struct_type_close(root, at))
        .then_some(repaired)
}

/// Parse selected parts of exact UTF-16 input with the raw grammar. The
/// tree starts at the first range and retains gaps. Errors count absolute
/// units. This uses the same limits as [`parse_raw_utf16`].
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

fn finish_strict(
    source: &str,
    lr: Result<SyntaxTree, ParseError>,
) -> Result<SyntaxTree, ParseError> {
    match lr {
        Err(ParseError::Ambiguous { .. }) => PARSER.parse_glr(source),
        result => result,
    }
}

pub(super) fn parse(
    text: &Text,
    prefix: Option<(&Cache, usize)>,
    strict: bool,
    lone_cr_breaks: bool,
) -> Result<Parsed, ParseError> {
    let source = text.as_str();
    let input = NormalizedInput::for_text(text, lone_cr_breaks);
    let byte = |at| input.original_byte(at);
    let fragment = prefix.map(|(cache, mut end)| {
        // The edit can join or split CRLF at the prefix boundary.
        if end > 0 && source.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        let end = input.normalized_byte(end);
        TreeFragment {
            tree: &cache.tree,
            old_range: 0..end,
            new_range: 0..end,
        }
    });
    let lr = if strict {
        PARSER.parse(&input.text)
    } else {
        PARSER.parse_incremental(&input.text, fragment.clone())
    };
    let (tree, recovered) = match finish_strict(&input.text, lr) {
        Err(ParseError::UnexpectedToken { offset, state, .. }) if !strict => {
            let keep_prefix = source.len() <= MAX_RECOVERY_RETRY_BYTES;
            if source.len() <= MAX_STRUCT_REPAIR_BYTES
                // Preserve the small-input retry. For larger inputs, don't
                // retry at braces where the parser cannot act on a type closer.
                && (keep_prefix || PARSER.tables().has_action(state, tokens::TYPE_CLOSE).is_some())
                && let Some(tree) = repair_struct_type_parameters(&input.text, offset)
            {
                // Drop the temporary byte before mapping back to original lines.
                let original = |at| byte(at - usize::from(at > offset));
                return Ok(Parsed {
                    nodes: project(&tree, original, Some(offset)),
                    cache: None,
                    recovered: true,
                });
            }
            let tree = if keep_prefix {
                // Repeat strict LR to keep validated checkpoints for a later edit.
                PARSER.parse_incremental_recovering(&input.text, fragment.as_slice())
            } else {
                PARSER.parse_recovering(&input.text)
            };
            tree.map(|tree| (tree, true))
        }
        result => result.map(|tree| (tree, false)),
    }
    .map_err(|error| error.map_offset(byte))?;
    Ok(Parsed {
        nodes: project(&tree, byte, None),
        cache: tree.has_incremental_state().then(|| {
            let mut reuse = if recovered {
                ReuseStats::default()
            } else {
                tree.reuse_stats()
            };
            reuse.resumed_at = byte(reuse.resumed_at);
            Cache { tree, reuse }
        }),
        recovered,
    })
}

// Try one strict parse at the unexpected brace. Accept the repair only when
// the inserted `>` closes a struct's parameters immediately before its body.
fn repair_struct_type_parameters(text: &str, at: usize) -> Option<SyntaxTree> {
    if text.as_bytes().get(at) != Some(&b'{') {
        return None;
    }
    let mut repaired = text.to_owned();
    repaired.insert(at, '>');
    let tree = finish_strict(&repaired, PARSER.parse(&repaired)).ok()?;
    verified_struct_type_close(tree.raw().root(), at)
        .is_some()
        .then_some(tree)
}

fn verified_struct_type_close(
    mut parent: codemirror_syntax::SyntaxNode<'_>,
    at: usize,
) -> Option<codemirror_syntax::SyntaxNode<'_>> {
    loop {
        let child = parent.children().find(|node| node.range().contains(&at))?;
        if parent.name() == "StructItem" && child.name() == "TypeParamList" {
            let close = child.children().next_back()?;
            if close.term() == tokens::TYPE_CLOSE && close.range() == (at..at + 1) {
                let has_body = parent.children().any(|node| {
                    node.name() == "FieldDeclarationList" && node.range().start == at + 1
                });
                return has_body.then_some(close);
            }
        }
        parent = child;
    }
}

pub(super) fn published_nodes(tree: &SyntaxTree) -> Vec<Node> {
    project(tree, std::convert::identity, None)
}

fn project(
    tree: &SyntaxTree,
    byte: impl Fn(usize) -> usize,
    missing_type_close: Option<usize>,
) -> Vec<Node> {
    let mut stack = vec![(tree.root(), None::<usize>)];
    let mut nodes: Vec<Node> = Vec::new();
    while let Some((syntax, parent)) = stack.pop() {
        let id = nodes.len();
        let range = syntax.range();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        let (term, kind) =
            if syntax.term() == tokens::TYPE_CLOSE && missing_type_close == Some(range.start) {
                (0, RustNodeKind::Error)
            } else {
                (syntax.term(), RustNodeKind::from_name(syntax.name()))
            };
        nodes.push(Node {
            kind,
            term: Some(term),
            range: byte(range.start)..byte(range.end),
            parent,
            children: Vec::new(),
            statement: tables::STATEMENTS.contains(&term),
        });
        stack.extend(syntax.children().rev().map(|child| (child, Some(id))));
    }
    nodes
}

#[cfg(test)]
mod tests {
    #[test]
    fn glr_parses_an_unparenthesized_if_condition() {
        let source = "fn f() { if left && right { 1 } else { 0 } }";
        let parsed = super::parse(&crate::Text::new(source), None, false, true).unwrap();
        assert!(!parsed.recovered);
        assert!(parsed.cache.is_none());
        let nodes = parsed.nodes;
        use super::RustNodeKind::{BinaryExpression, IfExpression};
        assert!(nodes.iter().any(|node| node.kind == IfExpression));
        assert!(
            nodes.iter().any(|node| node.kind == BinaryExpression
                && &source[node.range.clone()] == "left && right")
        );
    }
}
