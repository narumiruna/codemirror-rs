use std::{ops::Range, sync::LazyLock};

use crate::language::css::{
    incremental::{self, Boundary, History},
    input::Input,
};

use super::{
    super::lezer::{GrammarSpec, ParseError, Parser, SerializedTables, Specializer, SyntaxTree},
    Node, SassDialect, tables, tokens,
};

static SCSS: LazyLock<Parser> = LazyLock::new(|| parser(false, tables::TOP_RULE));
static INDENTED: LazyLock<Parser> = LazyLock::new(|| indented_parser(tables::TOP_RULE));
static SCSS_STYLES: LazyLock<Parser> = LazyLock::new(|| parser(false, tables::STYLES_RULE));
static INDENTED_STYLES_UNITS: LazyLock<Parser> =
    LazyLock::new(|| indented_parser(tables::STYLES_RULE));
static NAMES: LazyLock<Vec<&str>> = LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());

pub(super) fn name(term: u16) -> &'static str {
    NAMES[usize::from(term)]
}

/// The top rule for a raw Sass or SCSS parse.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SassTop {
    /// Parse a full stylesheet (`StyleSheet`).
    #[default]
    Sheet,
    /// Parse block contents (`Styles`).
    Styles,
}

impl SassTop {
    pub(super) const fn term(self) -> u16 {
        match self {
            Self::Sheet => tables::TOP_RULE[1],
            Self::Styles => tables::STYLES_RULE[1],
        }
    }
}

/// Parse one complete buffer of exact UTF-16 units, including lone surrogates.
/// Node ranges and error offsets count units from the start of the buffer.
/// The parser does not normalize line breaks or project stored editor lines.
/// The bare tree has no configured node properties or checkpoints.
/// Strict mode skips recovery. Permissive mode uses bounded grammar recovery,
/// which can differ from Lezer and does not use the byte document's repairs.
pub fn parse_raw_utf16(
    dialect: SassDialect,
    top: SassTop,
    source: &[u16],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    unit_parser(dialect, top)
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

/// Parse selected parts without joining them. Ranges are relative to the
/// first part and retain gaps. Strict errors report absolute source offsets.
/// See [`parse_raw_utf16`] for recovery limits.
pub fn parse_raw_utf16_ranges(
    dialect: SassDialect,
    top: SassTop,
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    unit_parser(dialect, top)
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

pub(in crate::language) fn unit_parser(dialect: SassDialect, top: SassTop) -> &'static Parser {
    match (dialect, top) {
        (SassDialect::Scss, SassTop::Sheet) => &SCSS,
        (SassDialect::Indented, SassTop::Sheet) => &INDENTED,
        (SassDialect::Scss, SassTop::Styles) => &SCSS_STYLES,
        (SassDialect::Indented, SassTop::Styles) => &INDENTED_STYLES_UNITS,
    }
}

pub(in crate::language) fn physical_parser(dialect: SassDialect, top: SassTop) -> &'static Parser {
    static SHEET: LazyLock<Parser> =
        LazyLock::new(|| parser(false, tables::TOP_RULE).with_predecessor_unit_fragments());
    static STYLES: LazyLock<Parser> =
        LazyLock::new(|| parser(false, tables::STYLES_RULE).with_predecessor_unit_fragments());
    static INDENTED_SHEET: LazyLock<Parser> = LazyLock::new(|| {
        parser(true, tables::TOP_RULE)
            .with_indent_unit_fragments()
            .with_deterministic_context_tracker(tokens::fragment_tracker())
    });
    static INDENTED_STYLES: LazyLock<Parser> = LazyLock::new(|| {
        parser(true, tables::STYLES_RULE)
            .with_indent_unit_fragments()
            .with_deterministic_context_tracker(tokens::fragment_tracker())
    });
    match (dialect, top) {
        (SassDialect::Scss, SassTop::Sheet) => &SHEET,
        (SassDialect::Scss, SassTop::Styles) => &STYLES,
        (SassDialect::Indented, SassTop::Sheet) => &INDENTED_SHEET,
        (SassDialect::Indented, SassTop::Styles) => &INDENTED_STYLES,
    }
}

fn indented_parser(top_rule: [u16; 2]) -> Parser {
    // The unit hook depends only on the immutable indentation chain and the
    // pre/post shift positions. Opt in to read tracking for live viewport jobs.
    // Direct raw parses still run without checkpoints.
    parser(true, top_rule).with_deterministic_context_tracker(tokens::tracker())
}

fn parser(indented: bool, top_rule: [u16; 2]) -> Parser {
    // The tokenizers select the indented dialect. Both dialects share the LR tables.
    Parser::deserialize_with_hooks(
        GrammarSpec {
            tables: SerializedTables {
                version: tables::VERSION,
                states: tables::STATES,
                state_data: tables::STATE_DATA,
                goto: tables::GOTO,
                token_data: tables::TOKEN_DATA,
            },
            node_names: tables::NODE_NAMES,
            max_term: tables::MAX_TERM,
            repeat_node_count: tables::REPEAT_NODE_COUNT,
            tokenizers: &tokens::tokenizers(indented),
            top_rule,
            token_prec: tables::TOKEN_PREC,
        },
        &[
            Specializer::context_free(tables::IDENTIFIER, tables::IDENTIFIERS),
            Specializer::context_free(tables::CALLEE, tables::CALLEES),
            Specializer::context_free(tables::AT_KEYWORD, tables::AT_KEYWORDS),
            Specializer::context_free(tables::QUERY_IDENTIFIER, tables::QUERY_IDENTIFIERS),
        ],
    )
    .expect("valid tables for the pinned Sass grammar")
}

pub(super) fn parse(
    source: &str,
    dialect: SassDialect,
    lone_cr_breaks: bool,
    prefix: Option<(&History, usize)>,
) -> (Vec<Node>, Option<History>) {
    let input = Input::new(source, lone_cr_breaks);
    let byte = |at| input.byte(at);
    let parser = unit_parser(dialect, SassTop::Sheet);
    let parse = |text: &str| {
        parser.parse(text).or_else(|error| match error {
            ParseError::Ambiguous { .. } => parser.parse_glr(text),
            _ => Err(error),
        })
    };
    let logical = input.text.as_ref();
    let boundary = match dialect {
        SassDialect::Scss => Boundary::Rule,
        SassDialect::Indented => Boundary::Indented,
    };
    let (tree, cutoff) = match incremental::parse(&input, parser, boundary, prefix, |tree| {
        materialize(Some(tree), logical.len(), source.len(), byte)
    }) {
        Ok(result) => return result,
        Err(ParseError::UnexpectedToken { offset, .. }) => {
            recover_prefix(logical, offset, dialect, parse)
        }
        Err(_) => (None, 0),
    };
    (materialize(tree.as_ref(), cutoff, source.len(), byte), None)
}

// Bounded local repair. Only append to a prefix, so no real source is removed
// from a valid syntax span and synthetic text cannot leak into the tree.
fn recover_prefix(
    input: &str,
    offset: usize,
    dialect: SassDialect,
    parse: impl Fn(&str) -> Result<SyntaxTree, ParseError>,
) -> (Option<SyntaxTree>, usize) {
    let mut sites = Vec::new();
    if offset == input.len() {
        sites.push(input.len());
    }
    sites.extend(
        input[..offset]
            .match_indices(['\n', ';', '}'])
            .rev()
            .take(3)
            .map(|(at, _)| at + 1),
    );
    sites.dedup();
    for cutoff in sites {
        let prefix = &input[..cutoff];
        if cutoff < input.len()
            && let Ok(tree) = parse(prefix)
        {
            return (Some(tree), cutoff);
        }
        let ends = missing_closers(prefix);
        let fillings: &[&str] = match dialect {
            SassDialect::Scss => &["", ";", "0", ":0", "{}"],
            SassDialect::Indented => &["", "0", ":0", "\n  x: 0"],
        };
        for fill in fillings {
            let mut fixed = String::with_capacity(cutoff + fill.len() + ends.len() + 1);
            fixed.push_str(prefix);
            fixed.push_str(fill);
            fixed.push_str(&ends);
            if fixed.len() > cutoff
                && let Ok(tree) = parse(&fixed)
            {
                return (Some(tree), cutoff);
            }
            if dialect == SassDialect::Scss {
                fixed.push(';');
                if let Ok(tree) = parse(&fixed) {
                    return (Some(tree), cutoff);
                }
            }
        }
    }
    (None, 0)
}

fn missing_closers(source: &str) -> String {
    let mut ends = Vec::new();
    let mut quote = None;
    let mut bytes = source.bytes().peekable();
    while let Some(ch) = bytes.next() {
        if let Some(open) = quote {
            if ch == open || ch == b'\n' {
                quote = None;
            } else if ch == b'\\' {
                bytes.next();
            }
            continue;
        }
        match ch {
            b'\'' | b'"' => quote = Some(ch),
            b'/' if bytes.next_if_eq(&b'/').is_some() => {
                while bytes.next_if(|&ch| ch != b'\n').is_some() {}
            }
            b'/' if bytes.next_if_eq(&b'*').is_some() => {
                while let Some(ch) = bytes.next() {
                    if ch == b'*' && bytes.next_if_eq(&b'/').is_some() {
                        break;
                    }
                }
            }
            b'(' => ends.push(b')'),
            b'[' => ends.push(b']'),
            b'{' => ends.push(b'}'),
            b')' | b']' | b'}' if ends.last() == Some(&ch) => {
                ends.pop();
            }
            _ => {}
        }
    }
    // A quote, if open at EOF, closes before surrounding delimiters.
    quote
        .into_iter()
        .chain(ends.into_iter().rev())
        .map(char::from)
        .collect()
}

fn materialize(
    tree: Option<&SyntaxTree>,
    cutoff: usize,
    len: usize,
    byte: impl Fn(usize) -> usize,
) -> Vec<Node> {
    let mut nodes = Vec::<Node>::new();
    if let Some(tree) = tree {
        let repaired = cutoff < tree.root().range().end;
        let mut pending = vec![(Some(tree.root()), None::<usize>)];
        while let Some((syntax, parent)) = pending.pop() {
            let Some(syntax) = syntax else {
                let at = byte(cutoff);
                push(&mut nodes, 0, at..at, parent);
                continue;
            };
            let range = syntax.range();
            if repaired && range.start >= cutoff && range.end > cutoff && parent.is_some() {
                continue;
            }
            let clipped = range.end > cutoff;
            let id = push(
                &mut nodes,
                syntax.term(),
                byte(range.start.min(cutoff))..byte(range.end.min(cutoff)),
                parent,
            );
            let missing_closer = syntax.children().next_back().is_some_and(|last| {
                let r = last.range();
                r.start >= cutoff
                    && r.end > cutoff
                    && matches!(name(last.term()), "}" | "]" | ")" | "InterpolationEnd")
            });
            if clipped
                && (missing_closer
                    || !syntax.children().any(|child| {
                        let r = child.range();
                        r.start < cutoff && r.end > cutoff
                    }))
            {
                pending.push((None, Some(id)));
            }
            pending.extend(syntax.children().rev().map(|child| (Some(child), Some(id))));
        }
    } else {
        push(&mut nodes, tables::TOP_RULE[1], 0..len, None);
    }
    nodes[0].range = 0..len;
    let end = byte(cutoff);
    if end < len {
        push(&mut nodes, 0, end..len, Some(0));
    }
    nodes
}

fn push(nodes: &mut Vec<Node>, term: u16, range: Range<usize>, parent: Option<usize>) -> usize {
    let id = nodes.len();
    if let Some(parent) = parent {
        nodes[parent].children.push(id);
    }
    nodes.push(Node {
        term,
        range,
        parent,
        children: Vec::new(),
    });
    id
}
