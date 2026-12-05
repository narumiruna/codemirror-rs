use std::{ops::Range, sync::LazyLock};

use crate::language::css::input::Input;

use super::{
    super::lezer::{GrammarSpec, ParseError, Parser, SerializedTables, Specializer, SyntaxTree},
    Node, SassDialect, tables, tokens,
};

static SCSS: LazyLock<Parser> = LazyLock::new(|| parser(false, tables::TOP_RULE));
static INDENTED_BYTES: LazyLock<Parser> = LazyLock::new(|| {
    parser(true, tables::TOP_RULE).with_deterministic_context_tracker(tokens::byte_tracker())
});
static INDENTED_UNITS: LazyLock<Parser> = LazyLock::new(|| indented_units_parser(tables::TOP_RULE));
static SCSS_STYLES: LazyLock<Parser> = LazyLock::new(|| parser(false, tables::STYLES_RULE));
static INDENTED_STYLES_UNITS: LazyLock<Parser> =
    LazyLock::new(|| indented_units_parser(tables::STYLES_RULE));
static NAMES: LazyLock<Vec<&str>> = LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());

const MAX_PARSE_BYTES: usize = 1 << 20;
const MAX_REPAIR_BYTES: usize = 64 * 1024;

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
        (SassDialect::Indented, SassTop::Sheet) => &INDENTED_UNITS,
        (SassDialect::Scss, SassTop::Styles) => &SCSS_STYLES,
        (SassDialect::Indented, SassTop::Styles) => &INDENTED_STYLES_UNITS,
    }
}

fn indented_units_parser(top_rule: [u16; 2]) -> Parser {
    // The unit hook depends only on the immutable indentation chain and the
    // pre/post shift positions. Opt in to read tracking for live viewport jobs.
    // Direct raw parses still run without checkpoints.
    parser(true, top_rule).with_deterministic_context_tracker(tokens::unit_tracker())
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
    prefix: Option<(&SyntaxTree, usize)>,
) -> (Vec<Node>, Option<SyntaxTree>) {
    if source.len() > MAX_PARSE_BYTES {
        return (materialize(None, 0, source.len(), |at| at), None);
    }
    let input = Input::new(source, lone_cr_breaks);
    let fragment = prefix.map(|(tree, end)| input.fragment(tree, end));
    let byte = |at| input.byte(at);
    let parser = match dialect {
        SassDialect::Scss => &*SCSS,
        SassDialect::Indented => &*INDENTED_BYTES,
    };
    let parse = |text: &str| {
        parser.parse(text).or_else(|error| match error {
            ParseError::Ambiguous { .. } => parser.parse_glr(text),
            _ => Err(error),
        })
    };
    let logical = input.text.as_ref();
    let result = match parser.parse_incremental(logical, fragment) {
        Ok(tree) => {
            return (
                materialize(Some(&tree), logical.len(), source.len(), byte),
                Some(tree),
            );
        }
        Err(ParseError::Ambiguous { .. }) => parser.parse_glr(logical),
        Err(error) => Err(error),
    };
    let (tree, cutoff) = match result {
        Ok(tree) => (Some(tree), logical.len()),
        Err(ParseError::UnexpectedToken { offset, .. }) if logical.len() <= MAX_REPAIR_BYTES => {
            if let Some(nodes) = recover_local(parser, logical, source.len(), offset, dialect, byte)
            {
                return (nodes, None);
            }
            recover_prefix(logical, offset, dialect, parse)
        }
        Err(_) => (None, 0),
    };
    (materialize(tree.as_ref(), cutoff, source.len(), byte), None)
}

// Accept one insertion at the failure point. Other repairs use the prefix fallback.
fn recover_local(
    parser: &Parser,
    input: &str,
    len: usize,
    offset: usize,
    dialect: SassDialect,
    byte: impl Fn(usize) -> usize,
) -> Option<Vec<Node>> {
    let delimiter = *input.as_bytes().get(offset)?;
    let boundary = matches!(
        (dialect, delimiter),
        (SassDialect::Scss, b';' | b'}') | (SassDialect::Indented, b'\n')
    );
    if !boundary && !matches!(delimiter, b')' | b',') {
        return None;
    }
    let tree = parser.parse_recovering(input).ok()?;
    let nodes = materialize(Some(&tree), input.len(), len, &byte);
    let span = byte(offset)..byte(offset + 1);
    let mut errors = nodes.iter().enumerate().filter(|(_, node)| node.term == 0);
    let (id, error) = errors.next()?;
    let parent = error.parent?;
    if error.range != (span.start..span.start)
        || errors.next().is_some()
        || nodes[parent].children.last() != Some(&id)
    {
        return None;
    }
    match name(nodes[parent].term) {
        "BinaryExpression" => recover_operand(&nodes, id, parent, delimiter, span)?,
        "Declaration" if dialect == SassDialect::Scss && boundary => {
            recover_empty_declaration(&nodes, id, parent, delimiter, span)?;
        }
        _ if boundary => recover_closer(&nodes, id, &nodes[parent], delimiter, span)?,
        _ => return None,
    }
    Some(nodes)
}

// A missing right operand must not consume the delimiter or the next item.
fn recover_operand(
    nodes: &[Node],
    error: usize,
    binary_id: usize,
    delimiter: u8,
    span: Range<usize>,
) -> Option<()> {
    let binary = &nodes[binary_id];
    if binary.range.end != span.start
        || binary
            .children
            .iter()
            .rev()
            .skip(1)
            .map(|&child| name(nodes[child].term))
            .find(|term| !matches!(*term, "Comment" | "LineComment"))
            != Some("BinOp")
    {
        return None;
    }
    let container_id = binary.parent?;
    let container = &nodes[container_id];
    match (name(container.term), delimiter) {
        ("ArgList", b')' | b',') | ("ParenthesizedValue", b')') => {
            (keeps_delimiter(nodes, error, container_id, delimiter, &span)
                && std::iter::successors(container.parent, |&id| nodes[id].parent)
                    .any(|id| name(nodes[id].term) == "Declaration"))
            .then_some(())
        }
        ("Declaration", _) => declaration_boundary(nodes, error, container, delimiter, span),
        _ => None,
    }
}

fn recover_empty_declaration(
    nodes: &[Node],
    error: usize,
    declaration: usize,
    delimiter: u8,
    span: Range<usize>,
) -> Option<()> {
    let declaration = &nodes[declaration];
    // Before the inserted marker, only the declaration name, colon, and
    // comments can remain. Do not accept a repair of a partial value.
    let (_, children) = declaration.children.split_last()?;
    let mut content = children
        .iter()
        .map(|&id| name(nodes[id].term))
        .filter(|term| !matches!(*term, "Comment" | "LineComment"));
    if !matches!(
        content.next(),
        Some("PropertyName" | "VariableName" | "SassVariableName" | "Interpolation")
    ) || content.next() != Some(":")
        || content.next().is_some()
    {
        return None;
    }
    declaration_boundary(nodes, error, declaration, delimiter, span)
}

fn declaration_boundary(
    nodes: &[Node],
    error: usize,
    declaration: &Node,
    delimiter: u8,
    span: Range<usize>,
) -> Option<()> {
    let list = declaration.parent?;
    let list_name = name(nodes[list].term);
    (declaration.range.end == span.start
        && match delimiter {
            b'}' => list_name == "Block" && keeps_delimiter(nodes, error, list, delimiter, &span),
            b';' => {
                matches!(list_name, "Block" | "StyleSheet")
                    && keeps_delimiter(nodes, error, list, delimiter, &span)
            }
            // Newlines in indented Sass do not have visible syntax nodes.
            b'\n' => matches!(list_name, "Block" | "StyleSheet"),
            _ => false,
        })
    .then_some(())
}

fn keeps_delimiter(
    nodes: &[Node],
    error: usize,
    parent: usize,
    delimiter: u8,
    span: &Range<usize>,
) -> bool {
    nodes.get(error + 1).is_some_and(|next| {
        next.parent == Some(parent)
            && name(next.term).as_bytes() == [delimiter]
            && next.range == *span
    })
}

// Accept one missing `)` at a declaration separator or a SCSS block closer.
fn recover_closer(
    nodes: &[Node],
    error: usize,
    group: &Node,
    delimiter: u8,
    span: Range<usize>,
) -> Option<()> {
    if delimiter == b'}' {
        // The brace must remain as the actual block closer, not interpolation.
        let close = nodes.get(error + 1)?;
        if name(close.term) != "}"
            || close.range != span
            || name(nodes[close.parent?].term) != "Block"
        {
            return None;
        }
    }
    let parent = &nodes[group.parent?];
    let in_declaration = match name(group.term) {
        "ArgList" if name(parent.term) == "CallExpression" => {
            std::iter::successors(parent.parent, |&id| nodes[id].parent)
                .any(|id| name(nodes[id].term) == "Declaration")
        }
        "ParenthesizedValue" => name(parent.term) == "Declaration",
        "Map" => name(parent.term) == "Declaration" && map_can_close(nodes, group),
        _ => false,
    };
    in_declaration.then_some(())
}

fn map_can_close(nodes: &[Node], map: &Node) -> bool {
    // Skip the recovered closer and trivia. A pending key or colon still
    // needs more than `)`. A string value has a colon just before it.
    let mut items = map
        .children
        .iter()
        .rev()
        .skip(1)
        .map(|&id| name(nodes[id].term))
        .filter(|item| !matches!(*item, "Comment" | "LineComment"));
    match items.next() {
        Some(":" | ")") | None => false,
        Some("StringLiteral") => items.next() == Some(":"),
        Some(_) => true,
    }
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
