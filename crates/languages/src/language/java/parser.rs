use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use super::{
    super::lezer::{
        CLOSED_BY, FOLD, GROUP, GrammarSpec, INDENT, ISOLATE, Isolation, LANGUAGE_DATA,
        LanguageFacet, LrFoldCallback, NodeTypes, OPENED_BY, ParseError, Parser, SerializedTables,
        Specializer, SyntaxTree, Tokenizer, TreeFragment, UNIT_FOLD, UNIT_INDENT, parse_byte_input,
        stock_fold, stock_unit_comment_fold, stock_unit_fold,
    },
    FoldRule, Node, closed_by, fold_rule, group, highlight, indent, isolates_direction,
    language_data, opened_by, tables, unit_indent,
};

static PROGRAM: LazyLock<Parser> = LazyLock::new(|| build(tables::PROGRAM));
static CLASS_CONTENT: LazyLock<Parser> = LazyLock::new(|| build(tables::CLASS_CONTENT));
static NAMES: LazyLock<Vec<&'static str>> =
    LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());

/// The strict parser for the upstream `Program` top rule. Use
/// [`Parser::parse_glr`] for input with ambiguous LR actions.
pub fn parser() -> &'static Parser {
    &PROGRAM
}

/// The parser for the upstream `ClassContent` top rule. Use
/// [`Parser::parse_glr`] for ambiguity or [`Parser::parse_recovering`] for
/// malformed input. Checkpoints from this root cannot seed `Program` parses.
pub fn class_content_parser() -> &'static Parser {
    &CLASS_CONTENT
}

pub(super) fn name(term: u16) -> &'static str {
    NAMES[usize::from(term)]
}

pub(crate) fn stock_data_facet() -> &'static LanguageFacet {
    static FACET: LazyLock<LanguageFacet> = LazyLock::new(|| {
        LanguageFacet::with_utf16_default(
            Some(language_data()),
            Some(super::unit_syntax::stock_data()),
        )
    });
    &FACET
}

pub(crate) fn stock_node_types() -> &'static NodeTypes {
    static TYPES: LazyLock<NodeTypes> = LazyLock::new(|| {
        let roots = [Mode::Program.term(), Mode::ClassContent.term()];
        let comment: LrFoldCallback = Arc::new(|node, _| node.java_fold_range());
        NodeTypes::with_tops(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            &roots,
            &[0, 1, 2],
            |term, name, props| {
                if let Some(rule) = indent::stock_strategy(term, name) {
                    props.insert(&INDENT, Some(rule.clone()));
                }
                if let Some(rule) = unit_indent::stock_strategy(term, name) {
                    props.insert(&UNIT_INDENT, Some(rule));
                }
                match fold_rule(name) {
                    Some(FoldRule::Comment) => {
                        props.insert(&FOLD, Some(comment.clone()));
                        props.insert(&UNIT_FOLD, Some(stock_unit_comment_fold()));
                    }
                    Some(FoldRule::Inside) => {
                        props.insert(&FOLD, Some(stock_fold()));
                        props.insert(&UNIT_FOLD, Some(stock_unit_fold()));
                    }
                    None => (),
                }
                if let Some(group) = group(term) {
                    props.insert(&GROUP, vec![group.to_owned()]);
                }
                if let Some(name) = opened_by(term) {
                    props.insert(&OPENED_BY, vec![name.to_owned()]);
                }
                if let Some(name) = closed_by(term) {
                    props.insert(&CLOSED_BY, vec![name.to_owned()]);
                }
                if isolates_direction(term) {
                    props.insert(&ISOLATE, Some(Isolation::Auto));
                }
                if roots.contains(&term) {
                    props.insert(&LANGUAGE_DATA, Some(stock_data_facet().clone()));
                }
            },
        )
        .extend(&[highlight::stock_style_tags()])
    });
    &TYPES
}

fn build(top_rule: [u16; 2]) -> Parser {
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
            tokenizers: &[0, 1, 2, 3].map(Tokenizer::Internal),
            top_rule,
            token_prec: tables::TOKEN_PREC,
        },
        &[Specializer::context_free(
            tables::IDENTIFIER,
            tables::KEYWORDS,
        )],
    )
    .and_then(|parser| parser.with_dynamic_precedence(tables::DYNAMIC_PRECEDENCE))
    .expect("valid tables for the pinned Java grammar")
    .with_pruned_recovery()
}

/// The top rule for a Java parse.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    /// Parse a complete Java source file.
    #[default]
    Program,
    /// Parse members without an enclosing class.
    ClassContent,
}

impl Mode {
    pub(super) fn parser(self) -> &'static Parser {
        match self {
            Self::Program => parser(),
            Self::ClassContent => class_content_parser(),
        }
    }

    /// The top rule's term ID in the pinned grammar.
    pub fn term(self) -> u16 {
        match self {
            Self::Program => tables::PROGRAM[1],
            Self::ClassContent => tables::CLASS_CONTENT[1],
        }
    }
}

pub(crate) fn parse_raw(top: Mode, source: &str, strict: bool) -> Result<SyntaxTree, ParseError> {
    if strict {
        return parse_byte_input(source, |units| parse_raw_utf16(top, units, true));
    }
    let parser = top.parser();
    match parse(parser, source) {
        Err(ParseError::UnexpectedToken { .. }) => parser.parse_recovering(source),
        result => result,
    }
}

/// Parse exact UTF-16 code units with the selected top rule. Ranges and error
/// offsets count units, including unpaired surrogates. Line breaks are not
/// normalized. This bare tree has no configured node properties.
/// Strict mode skips recovery. Permissive mode uses bounded grammar recovery,
/// not the local editor fallback. Either mode can reach a native parser limit.
pub fn parse_raw_utf16(top: Mode, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    top.parser()
        .raw()
        .parse_dfa_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

/// Parse ordered, nonoverlapping ranges of original UTF-16 units with the
/// selected top rule and no configured node properties. The ranges must be
/// in bounds and cannot contain empty ranges when there is more than one.
/// Gaps are not read. Tree positions start at the first range and retain
/// gaps; error offsets count units from the start of the original source.
/// This uses the same strictness and limits as [`parse_raw_utf16`].
pub fn parse_raw_utf16_ranges(
    top: Mode,
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    top.parser()
        .raw()
        .parse_dfa_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

fn parse(parser: &Parser, source: &str) -> Result<SyntaxTree, ParseError> {
    parser
        .parse(source)
        .or_else(|error| try_glr(parser, source, error))
}

fn try_glr(parser: &Parser, source: &str, error: ParseError) -> Result<SyntaxTree, ParseError> {
    match error {
        // Use the editor's bounded frontier for ambiguous actions in both
        // raw and projected input. The caller selects the line policy.
        ParseError::Ambiguous { .. } => parser.parse_editor_strict(source),
        _ => Err(error),
    }
}

pub(super) struct Parsed {
    pub nodes: Vec<Node>,
    pub parse_error: Option<ParseError>,
    pub incremental: Option<SyntaxTree>,
    pub grammar_tree: bool,
}

impl Parsed {
    pub(super) fn from_tree(
        tree: SyntaxTree,
        parse_error: Option<ParseError>,
        keep_checkpoints: bool,
    ) -> Self {
        Self {
            nodes: collect(&tree, None),
            parse_error,
            incremental: (keep_checkpoints && tree.has_incremental_state()).then_some(tree),
            grammar_tree: true,
        }
    }

    fn fallback(nodes: Vec<Node>, error: ParseError) -> Self {
        Self {
            nodes,
            parse_error: Some(error),
            incremental: None,
            grammar_tree: false,
        }
    }
}

pub(super) fn document_nodes(
    top: Mode,
    source: &str,
    original_len: usize,
    prefix: Option<(&SyntaxTree, usize)>,
) -> Parsed {
    let fragment = prefix.map(|(tree, end)| TreeFragment {
        tree,
        old_range: 0..end,
        new_range: 0..end,
    });
    let parser = top.parser();
    let error = match parser.parse_incremental(source, fragment.clone()) {
        Ok(tree) => return Parsed::from_tree(tree, None, true),
        Err(error) => match try_glr(parser, source, error) {
            Ok(tree) => return Parsed::from_tree(tree, None, false),
            Err(error) => error,
        },
    };
    let mut nodes = vec![Node {
        term: top.term(),
        range: 0..source.len(),
        parent: None,
        children: Vec::new(),
    }];
    // The size cap limits replay and fallback attempts, not bounded recovery.
    // Do not retry work-limit errors.
    if let ParseError::UnexpectedToken { offset, .. } = error {
        let can_replay = original_len <= 16 * 1024;
        let recovered = if can_replay {
            parser.parse_incremental_recovering(source, fragment.as_slice())
        } else {
            parser.parse_recovering(source)
        };
        if let Ok(tree) = recovered {
            return Parsed::from_tree(tree, Some(error), true);
        }
        // If bounded recovery hits a limit, try only end punctuation or a
        // strict prefix. These fallback trees cannot seed the next parse.
        if can_replay
            && offset == source.len()
            && let Some(tree) = close_at_end(parser, source)
        {
            return Parsed::fallback(collect(&tree, Some(offset)), error);
        }
        if can_replay
            && offset < source.len()
            && let Some(prefix) = source.get(..offset)
            && let Ok(tree) = parse(parser, prefix)
        {
            nodes = collect(&tree, None);
            nodes[0].range.end = source.len();
            add_error(&mut nodes, 0, offset..source.len());
            return Parsed::fallback(nodes, error);
        }
    }
    add_error(&mut nodes, 0, 0..source.len());
    Parsed::fallback(nodes, error)
}

fn close_at_end(parser: &Parser, source: &str) -> Option<SyntaxTree> {
    let mut probe = String::with_capacity(source.len() + 9);
    probe.push_str(source);
    // A closing token must not become part of a trailing line comment.
    probe.push('\n');
    for _ in 0..8 {
        let mut advanced = false;
        for token in ['}', ')', ']', ';'] {
            probe.push(token);
            match parse(parser, &probe) {
                Ok(tree) => return Some(tree),
                Err(ParseError::UnexpectedToken { offset, .. }) if offset == probe.len() => {
                    advanced = true;
                    break;
                }
                Err(_) => {
                    probe.pop();
                }
            }
        }
        if !advanced {
            break;
        }
    }
    None
}

fn add_error(nodes: &mut Vec<Node>, parent: usize, range: std::ops::Range<usize>) {
    let id = nodes.len();
    nodes[parent].children.push(id);
    nodes.push(Node {
        term: 0,
        range,
        parent: Some(parent),
        children: Vec::new(),
    });
}

pub(super) fn collect(tree: &SyntaxTree, cutoff: Option<usize>) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut pending = vec![(Some(tree.root()), None)];
    while let Some((syntax, parent)) = pending.pop() {
        let Some(syntax) = syntax else {
            let end = cutoff.expect("clipped trailing token");
            add_error(&mut nodes, parent.expect("error parent"), end..end);
            continue;
        };
        let id = nodes.len();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        let range = syntax.range();
        if let Some(end) = cutoff
            && range.end > end
            && syntax
                .children()
                .next_back()
                .is_some_and(|last| last.range().start >= end)
        {
            pending.push((None, Some(id)));
        }
        pending.extend(syntax.children().rev().filter_map(|child| {
            cutoff
                .is_none_or(|end| child.range().start < end)
                .then_some((Some(child), Some(id)))
        }));
        nodes.push(Node {
            term: syntax.term(),
            range: range.start..cutoff.map_or(range.end, |end| range.end.min(end)),
            parent,
            children: Vec::new(),
        });
    }
    nodes
}
