use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{Text, language::line_projection::NormalizedInput};

use super::{
    super::lezer::{
        CLOSED_BY, FOLD, GROUP, GrammarSpec, INDENT, ISOLATE, Isolation, LANGUAGE_DATA,
        LanguageFacet, LrFoldCallback, NodeTypes, OPENED_BY, ParseError, Parser, ReuseStats,
        SerializedTables, Specializer, SyntaxTree, TreeFragment, UNIT_FOLD, UNIT_INDENT,
        stock_fold, stock_unit_comment_fold, stock_unit_fold,
    },
    GoNodeKind, Node, has_inside_fold, highlight, indent, tables, tokens, unit_indent,
};

pub(super) static PARSER: LazyLock<Parser> = LazyLock::new(|| {
    use codemirror_syntax::Parser as RawParser;

    let parser = RawParser::deserialize_with_hooks(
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
            tokenizers: RawParser::stock_go_tokenizers(),
            top_rule: tables::TOP_RULE,
            token_prec: tables::TOKEN_PREC,
        },
        &[Specializer::context_free(
            tokens::IDENTIFIER,
            tables::SPECIALIZATIONS,
        )],
    )
    .and_then(|parser| parser.with_dynamic_precedence(tables::DYNAMIC_PRECEDENCES))
    .expect("valid tables for the pinned Go grammar")
    .with_stock_go_context();
    Parser::from_raw(parser)
        .with_go_glr_profile()
        .with_packed_unit_output()
});

#[test]
fn forked_range_and_completed_prefix_jobs_keep_packed_output() {
    use super::super::lezer::{packed_job_tests, session::RecoveringSession};
    packed_job_tests::verify(&PARSER, "go");
    packed_job_tests::verify_completed_prefix("var v=f[T](0)\nvar before=1\nvar tail=1\n", |s| {
        RecoveringSession::new_contextual(PARSER.raw(), s.to_owned(), false, true)
    });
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
        let comment: LrFoldCallback = Arc::new(|node, _| node.go_fold_range());
        NodeTypes::new(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            top,
            tables::SKIPPED,
            |term, name, props| {
                if term == top {
                    props.insert(&LANGUAGE_DATA, Some(stock_data_facet().clone()));
                }
                if let Some(strategy) = indent::stock_strategy(term, name) {
                    props.insert(&INDENT, Some(strategy.clone()));
                }
                if let Some(strategy) = unit_indent::stock_strategy(term, name) {
                    props.insert(&UNIT_INDENT, Some(strategy));
                }
                if has_inside_fold(name) {
                    props.insert(&FOLD, Some(stock_fold()));
                    props.insert(&UNIT_FOLD, Some(stock_unit_fold()));
                } else if name == "BlockComment" {
                    props.insert(&FOLD, Some(comment.clone()));
                    props.insert(&UNIT_FOLD, Some(stock_unit_comment_fold()));
                }
                let group = if tables::EXPRESSIONS.contains(&term) {
                    Some("Expr")
                } else if tables::TYPES.contains(&term) {
                    Some("Type")
                } else if tables::STATEMENTS.contains(&term) {
                    Some("Statement")
                } else {
                    None
                };
                if let Some(group) = group {
                    props.insert(&GROUP, vec![group.into()]);
                }
                match term {
                    2 | 12 | 20 => props.insert(&ISOLATE, Some(Isolation::Auto)),
                    13 => props.insert(&OPENED_BY, vec!["(".into()]),
                    14 => props.insert(&CLOSED_BY, vec![")".into()]),
                    25 => props.insert(&OPENED_BY, vec!["{".into()]),
                    26 => props.insert(&CLOSED_BY, vec!["}".into()]),
                    53 => props.insert(&OPENED_BY, vec!["[".into()]),
                    54 => props.insert(&CLOSED_BY, vec!["]".into()]),
                    _ => {}
                }
            },
        )
        .extend(&[highlight::stock_style_tags()])
    });
    &TYPES
}

pub(crate) fn parse_raw(source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    super::super::lezer::parse_byte_input(source, |units| parse_raw_utf16(units, strict))
}

pub(crate) fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_go_units(source, strict)
        .map(SyntaxTree::from_raw)
}

pub(crate) fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_go_unit_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

pub(super) fn parse_editor_strict(
    source: &Text,
    lone_cr_breaks: bool,
) -> Result<Vec<Node>, ParseError> {
    let input = NormalizedInput::for_text(source, lone_cr_breaks);
    let tree = PARSER
        .parse_editor_strict(&input.text)
        .map_err(|error| error.map_offset(|at| input.original_byte(at)))?;
    Ok(nodes(&tree, input.text.len(), source.len(), &input))
}

#[derive(Debug)]
pub(super) struct Cache {
    tree: SyntaxTree,
    pub(super) reuse: ReuseStats,
}

pub(super) struct Parsed {
    pub(super) nodes: Vec<Node>,
    pub(super) recovered: bool,
    pub(super) verified: bool,
    pub(super) cache: Option<Cache>,
}

impl Parsed {
    fn fallback(nodes: Vec<Node>) -> Self {
        Self {
            nodes,
            recovered: true,
            verified: false,
            cache: None,
        }
    }
}

pub(super) fn parse(
    source: &Text,
    prefix: Option<(&Cache, usize)>,
    lone_cr_breaks: bool,
) -> Parsed {
    let input = NormalizedInput::for_text(source, lone_cr_breaks);
    let fragment = prefix.map(|(cache, mut end)| {
        // Stop before a CR that the edit could join to or split from an LF.
        if end > 0 && source.as_str().as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        let end = input.normalized_byte(end);
        TreeFragment {
            tree: &cache.tree,
            old_range: 0..end,
            new_range: 0..end,
        }
    });
    let text = &input.text;
    let strict = PARSER.parse_incremental(text, fragment.clone());
    let (failure, ambiguous) = match strict {
        Ok(tree) => return published(tree, &input, source.len(), false),
        Err(ParseError::Ambiguous { .. }) => match PARSER.parse_glr(text) {
            Ok(tree) => return published(tree, &input, source.len(), false),
            Err(error) => (error, true),
        },
        Err(error) => (error, false),
    };

    // Do not retry a strict parse that hit its work or progress limit.
    if let ParseError::UnexpectedToken { offset, term, .. } = failure {
        let recovered = if ambiguous {
            PARSER.parse_recovering(text)
        } else {
            // Repeat deterministic LR to retain its checked prefix seed.
            PARSER.parse_incremental_recovering(text, fragment.as_slice())
        };
        if let Ok(tree) = recovered {
            return published(tree, &input, source.len(), true);
        }
        if let Some(tree) = recover_selector_field(text, offset, term) {
            return Parsed {
                nodes: project_nodes(
                    &tree,
                    text.len() + 1,
                    source.len(),
                    |at| input.original_byte(at - usize::from(at > offset)),
                    Some(offset),
                ),
                recovered: true,
                verified: true,
                cache: None,
            };
        }

        // Bounded recovery did not finish. Keep the previous Go fallback:
        // try missing closers at EOF, then before the line with the error.
        let (last_end, suffix) = recovery_delimiters(text);
        // A specialization can leave a statement without its final
        // semicolon. Try an explicit one at EOF if no delimiter is missing.
        let end_suffix = if suffix.is_empty() { ";" } else { &suffix };
        if offset >= last_end
            && let Some(tree) = close_prefix(text, end_suffix)
        {
            return Parsed::fallback(nodes(&tree, text.len(), source.len(), &input));
        }
        if let Some(at) = text.as_bytes()[..offset.min(text.len().saturating_sub(1))]
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map(|at| at + 1)
        {
            let (_, suffix) = recovery_delimiters(&text[..at]);
            if let Some(tree) = close_prefix(&text[..at], &suffix) {
                return Parsed::fallback(nodes(&tree, at, source.len(), &input));
            }
        }
    }
    let mut root = vec![Node {
        term: tables::TOP_RULE[1],
        range: 0..source.len(),
        parent: None,
        children: Vec::new(),
    }];
    error_node(&mut root, 0, 0..source.len());
    Parsed::fallback(root)
}

// Try one strict parse with a placeholder only at a real argument boundary.
// Keep the result only when the placeholder is the sole missing selector field.
fn recover_selector_field(text: &str, at: usize, term: Option<u16>) -> Option<SyntaxTree> {
    use GoNodeKind::*;
    const MAX_REPAIR_BYTES: usize = 64 * 1024;
    const CLOSE_PAREN: u16 = 13;
    const COMMA: u16 = 30;
    let boundary = match (term, text.as_bytes().get(at)) {
        (Some(CLOSE_PAREN), Some(b')')) => CLOSE_PAREN,
        (Some(COMMA), Some(b',')) => COMMA,
        _ => return None,
    };
    if text.len() > MAX_REPAIR_BYTES
        || !text
            .get(..at)?
            .trim_end_matches([' ', '\t', '\n'])
            .ends_with('.')
    {
        return None;
    }
    let mut repaired = text.to_owned();
    repaired.insert(at, 'x');
    let tree = parse_tree(&repaired).ok()?;
    let field = at..at + 1;
    let mut parent = tree.root();
    let mut grandparent = None;
    loop {
        let child = parent
            .children()
            .find(|node| node.range().start <= at && at < node.range().end)?;
        if GoNodeKind::from_term(child.term()) == FieldName && child.range() == field {
            break;
        }
        grandparent = Some(parent);
        parent = child;
    }
    let args = grandparent?;
    (GoNodeKind::from_term(parent.term()) == SelectorExpr
        && parent
            .children()
            .map(|child| GoNodeKind::from_term(child.term()))
            .eq([VariableName, Dot, FieldName])
        && GoNodeKind::from_term(args.term()) == Arguments
        && args
            .children()
            .any(|child| child.term() == boundary && child.range().start == field.end))
    .then_some(tree)
}

fn published(
    tree: SyntaxTree,
    input: &NormalizedInput<'_>,
    original_len: usize,
    recovered: bool,
) -> Parsed {
    let nodes = nodes(&tree, input.text.len(), original_len, input);
    let mut reuse = tree.reuse_stats();
    reuse.resumed_at = input.original_byte(reuse.resumed_at);
    let cache = tree
        .has_incremental_state()
        .then_some(Cache { tree, reuse });
    Parsed {
        nodes,
        recovered,
        verified: true,
        cache,
    }
}

fn recovery_delimiters(source: &str) -> (usize, String) {
    tokens::recovery_delimiters(PARSER.tables().token_data(), source)
}

fn parse_tree(source: &str) -> Result<SyntaxTree, ParseError> {
    PARSER.parse(source).or_else(|error| try_glr(source, error))
}

fn try_glr(source: &str, error: ParseError) -> Result<SyntaxTree, ParseError> {
    match error {
        ParseError::Ambiguous { .. } => PARSER.parse_glr(source),
        _ => Err(error),
    }
}

fn close_prefix(source: &str, suffix: &str) -> Option<SyntaxTree> {
    if suffix.is_empty() {
        return parse_tree(source).ok();
    }
    let prefix = if suffix.starts_with("*/") {
        format!("{source}{suffix}")
    } else {
        // A line comment must not consume a synthetic delimiter.
        format!("{source}\n{suffix}")
    };
    parse_tree(&prefix).ok()
}

fn nodes(
    tree: &SyntaxTree,
    cutoff: usize,
    original_len: usize,
    input: &NormalizedInput<'_>,
) -> Vec<Node> {
    project_nodes(
        tree,
        cutoff,
        original_len,
        |at| input.original_byte(at),
        None,
    )
}

pub(super) fn published_nodes(tree: &SyntaxTree) -> Vec<Node> {
    let end = tree.root().range().end;
    project_nodes(tree, end, end, |at| at, None)
}

fn project_nodes(
    tree: &SyntaxTree,
    cutoff: usize,
    source_end: usize,
    original: impl Fn(usize) -> usize,
    selector_field: Option<usize>,
) -> Vec<Node> {
    let mut stack = vec![(tree.root(), None::<usize>)];
    let mut nodes: Vec<Node> = Vec::new();
    while let Some((syntax, parent)) = stack.pop() {
        let id = nodes.len();
        let range = syntax.range();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        let missing = (range.start >= cutoff && range.end > cutoff)
            || selector_field.is_some_and(|field| {
                range == (field..field + 1)
                    && GoNodeKind::from_term(syntax.term()) == GoNodeKind::FieldName
            });
        let start = original(range.start.min(cutoff));
        let node_end = original(range.end.min(cutoff));
        nodes.push(Node {
            term: if missing { 0 } else { syntax.term() },
            range: start..node_end,
            parent,
            children: Vec::new(),
        });
        if !missing {
            if range.end > cutoff
                && GoNodeKind::from_term(syntax.term()) == GoNodeKind::BlockComment
            {
                // Block comment delimiters are anonymous in the grammar.
                error_node(&mut nodes, id, node_end..node_end);
            }
            stack.extend(syntax.children().rev().map(|child| (child, Some(id))));
        }
    }
    let parsed_end = original(cutoff);
    nodes[0].range = 0..source_end;
    if parsed_end < source_end {
        error_node(&mut nodes, 0, parsed_end..source_end);
    }
    nodes
}

fn error_node(nodes: &mut Vec<Node>, parent: usize, range: std::ops::Range<usize>) {
    let id = nodes.len();
    nodes[parent].children.push(id);
    nodes.push(Node {
        term: 0,
        range,
        parent: Some(parent),
        children: Vec::new(),
    });
}
