use std::{ops::Range, sync::LazyLock};

use super::{AngularRegionKind, Node, tables};
use crate::language::lezer::{
    ExternalOptions, ExternalTokenizer, ParseError, Parser, SyntaxNode, SyntaxTree, TokenInput,
    Tokenizer,
};

fn parser(kind: AngularRegionKind) -> &'static Parser {
    static CONTENT: LazyLock<Parser> = LazyLock::new(|| build_parser(tables::CONTENT));
    static ATTRIBUTE: LazyLock<Parser> = LazyLock::new(|| build_parser(tables::ATTRIBUTE));
    match kind {
        AngularRegionKind::Content => &CONTENT,
        AngularRegionKind::Attribute => &ATTRIBUTE,
    }
}

fn build_parser(top_rule: [u16; 2]) -> Parser {
    // The scanners read only metered source units and ignore stack state.
    let text = Tokenizer::External(ExternalTokenizer::new_deterministic(
        ExternalOptions::default(),
        |input, _| {
            let start = input.position();
            let mut next = input.peek(0)?;
            while let Some(ch) = next {
                if ch == u16::from(b'{') && input.peek(1)? == Some(u16::from(b'{')) {
                    break;
                }
                next = input.advance(1)?;
                if ch == u16::from(b'\n') {
                    break;
                }
            }
            Ok((input.position() > start).then(|| input.token(1)))
        },
    ));
    tables::parser(
        top_rule,
        &[
            text,
            attribute(b'\'', 33, false),
            attribute(b'"', 34, false),
            attribute(b'\'', 35, true),
            attribute(b'"', 36, true),
            0.into(),
            1.into(),
        ],
    )
}

fn attribute(quote: u8, term: u16, script: bool) -> Tokenizer {
    Tokenizer::External(ExternalTokenizer::new_deterministic(
        ExternalOptions::default(),
        move |input, _| {
            let start = input.position();
            let mut next = input.peek(0)?;
            while let Some(ch) = next {
                if ch == u16::from(quote) || !script && stops_attribute(input, ch)? {
                    break;
                }
                next = input.advance(1)?;
            }
            Ok((input.position() > start).then(|| input.token(term)))
        },
    ))
}

fn stops_attribute(input: &TokenInput<'_>, ch: u16) -> Result<bool, ParseError> {
    Ok(ch == u16::from(b'&') || ch == u16::from(b'{') && input.peek(1)? == Some(u16::from(b'{')))
}

fn strict(parser: &Parser, input: &str) -> Result<SyntaxTree, ParseError> {
    parser.parse(input).or_else(|error| match error {
        ParseError::Ambiguous { .. } => parser.parse_glr(input),
        other => Err(other),
    })
}

/// Parse the raw Angular `Content` or `Attribute` root, without HTML or
/// JavaScript mounts, editor services, or incremental state.
/// Input is not normalized. Node ranges and strict error offsets count UTF-16
/// code units, including unpaired surrogates and both units of CRLF.
/// Non-strict mode uses native bounded LR recovery, not the HTML template's
/// local repairs. Native parser limits apply in both modes.
pub fn parse_raw_utf16(
    kind: AngularRegionKind,
    source: &[u16],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    parser(kind)
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

pub(super) fn parse_units_retaining_layout(
    kind: AngularRegionKind,
    source: &[u16],
) -> Result<SyntaxTree, ParseError> {
    parser(kind)
        .raw()
        .parse_lr_utf16_retaining_cold_layout(source, false)
        .map(SyntaxTree::from_raw)
}

pub(super) fn parse(
    source: &str,
    range: Range<usize>,
    kind: AngularRegionKind,
) -> (Vec<Node>, bool) {
    let parser = parser(kind);
    let input = &source[range.clone()];
    let error = match strict(parser, input) {
        Ok(tree) => return (collect(&tree, range), false),
        Err(error) => error,
    };
    if input.len() <= 65_536
        && let ParseError::UnexpectedToken { offset, .. } = error
    {
        let empty_body = (input.ends_with("\"\"") || input.ends_with("''"))
            && input.starts_with(['[', '(', '*', '#']);
        let name_token_missing = match input.as_bytes().get(offset) {
            Some(b'=') => {
                input.starts_with(['[', '(', '*']) || (empty_body && input.starts_with('#'))
            }
            Some(b']') => input.starts_with("[("),
            _ => false,
        };
        let missing_value = offset == input.len()
            && input.starts_with(['[', '(', '*', '#'])
            && input
                .trim_end_matches([' ', '\t', '\r', '\n'])
                .ends_with('=');
        if kind == AngularRegionKind::Attribute
            && (name_token_missing || empty_body || missing_value)
            && let Ok(tree) = parser.parse_recovering(input)
            && verified_attribute_recovery(&tree, input, name_token_missing.then_some(offset))
        {
            return (collect(&tree, range), true);
        }
        let suffixes: &[_] = match kind {
            AngularRegionKind::Content => &["}}"],
            AngularRegionKind::Attribute => &["\"", "'", "}}\"", "}}'"],
        };
        for suffix in suffixes {
            let closed = format!("{input}{suffix}");
            if let Ok(tree) = strict(parser, &closed) {
                return (collect(&tree, range), true);
            }
        }
    }
    let name = match kind {
        AngularRegionKind::Content => "Content",
        AngularRegionKind::Attribute => "Attribute",
    };
    (
        vec![
            Node {
                name,
                range: range.clone(),
                children: vec![1],
                parent: None,
            },
            Node {
                name: "⚠",
                range,
                children: Vec::new(),
                parent: Some(0),
            },
        ],
        true,
    )
}

// Keep a missing name token, an empty quoted script, or a missing value.
// Do not publish a recovery branch that consumes or synthesizes other syntax.
fn verified_attribute_recovery(tree: &SyntaxTree, input: &str, name_error: Option<usize>) -> bool {
    let mut children = tree.root().children();
    let (Some(name), Some(equals), Some(value)) =
        (children.next(), children.next(), children.next())
    else {
        return false;
    };
    if equals.name() != "Is" || children.next().is_some() {
        return false;
    }
    let empty = has_empty_quoted_script(value, input);
    let missing =
        name_error.is_some_and(|offset| has_missing_name_token(name, value, input, offset, empty));
    let missing_value = value.is_error()
        && value.range() == (input.len()..input.len())
        && value.children().next().is_none()
        && matches!(
            name.name(),
            "BoundAttributeName" | "EventName" | "ReferenceName" | "DirectiveName"
        );
    let expected = usize::from(missing) + usize::from(empty) + usize::from(missing_value);
    if expected == 0 {
        return false;
    }
    let mut pending = vec![tree.root()];
    let mut count = 0;
    while let Some(node) = pending.pop() {
        if node.is_error() {
            count += 1;
            if count > expected {
                return false;
            }
        }
        pending.extend(node.children());
    }
    count == expected
}

fn has_empty_quoted_script(value: SyntaxNode<'_>, input: &str) -> bool {
    let range = value.range();
    if !matches!(
        value.name(),
        "ExpressionAttributeValue" | "StatementAttributeValue"
    ) || !matches!(input.get(range.clone()), Some("\"\"" | "''"))
    {
        return false;
    }
    let at = range.start + 1;
    let mut children = value.children();
    let Some(script) = children.next() else {
        return false;
    };
    children.next().is_none()
        && script.name() == "AttributeInterpolation"
        && script.range() == (at..at)
        && script.children().len() == 1
        && script
            .children()
            .next()
            .is_some_and(|node| node.is_error() && node.range() == (at..at))
}

fn has_missing_name_token(
    name: SyntaxNode<'_>,
    value: SyntaxNode<'_>,
    input: &str,
    offset: usize,
    empty: bool,
) -> bool {
    let previous = match (name.name(), value.name()) {
        ("ReferenceName", "ExpressionAttributeValue") if empty => "#",
        ("DirectiveName", "StatementAttributeValue") => "*",
        ("EventName", "StatementAttributeValue") => "Identifier",
        ("BoundAttributeName", "ExpressionAttributeValue") => {
            // If `[(...` reaches `=`, the inner close paren must already exist.
            if input.starts_with("[(") && input.as_bytes().get(offset) == Some(&b'=') {
                ")"
            } else {
                "Identifier"
            }
        }
        _ => return false,
    };
    name.children()
        .zip(name.children().skip(1))
        .any(|(prev, node)| {
            node.is_error()
                && node.range() == (offset..offset)
                && (prev.name() == previous
                    || (empty
                        && match name.name() {
                            "BoundAttributeName" => matches!(prev.name(), "[" | "("),
                            "EventName" => prev.name() == "(",
                            _ => false,
                        }))
                && input
                    .get(prev.range().end..offset)
                    .is_some_and(|gap| super::trim_space(gap).is_empty())
        })
}

fn collect(tree: &SyntaxTree, source: Range<usize>) -> Vec<Node> {
    static NAMES: LazyLock<Vec<&'static str>> =
        LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());
    let len = source.len();
    let mut nodes: Vec<Node> = Vec::new();
    let mut pending = vec![(tree.root(), None::<usize>)];
    while let Some((node, parent)) = pending.pop() {
        let id = nodes.len();
        let local = node.range();
        let synthetic = local.start >= len && local.end > len;
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        nodes.push(Node {
            name: if synthetic {
                "⚠"
            } else {
                NAMES[usize::from(node.term())]
            },
            range: source.start + local.start.min(len)..source.start + local.end.min(len),
            children: Vec::new(),
            parent,
        });
        if !synthetic {
            pending.extend(node.children().rev().map(|child| (child, Some(id))));
        }
    }
    nodes
}
