use std::{ops::Range, sync::LazyLock};

use super::{AngularRegionKind, Node, tables};
use crate::language::lezer::{
    ExternalOptions, ExternalTokenizer, ParseError, Parser, SyntaxTree, TokenInput, Tokenizer,
    parse_byte_input,
};

pub(super) fn parser(kind: AngularRegionKind) -> &'static Parser {
    static CONTENT: LazyLock<Parser> = LazyLock::new(|| build_parser(tables::CONTENT));
    static ATTRIBUTE: LazyLock<Parser> = LazyLock::new(|| build_parser(tables::ATTRIBUTE));
    match kind {
        AngularRegionKind::Content => &CONTENT,
        AngularRegionKind::Attribute => &ATTRIBUTE,
    }
}

fn build_parser(top_rule: [u16; 2]) -> Parser {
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

/// Parse the raw Angular `Content` or `Attribute` root without HTML or
/// JavaScript mounts. Input is not normalized. Node ranges and strict error
/// offsets count UTF-16 units. Native parser limits apply in both modes.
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
    let input = &source[range.clone()];
    let parser = parser(kind);
    let result = parser.parse(input).or_else(|error| match error {
        ParseError::Ambiguous { .. } => parser.parse_glr(input),
        other => Err(other),
    });
    match result {
        Ok(tree) => return (collect(&tree, range.start), false),
        Err(ParseError::UnexpectedToken { .. }) if input.len() <= 65_536 => {
            // Recover on the real attribute or text node, not on input with
            // a synthetic quote. Missing nodes and empty mounts keep their
            // distinct positions when projected back to document bytes.
            if let Ok(tree) = parse_byte_input(input, |u| parse_raw_utf16(kind, u, false)) {
                return (collect(&tree, range.start), true);
            }
        }
        Err(_) => (),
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

fn collect(tree: &SyntaxTree, origin: usize) -> Vec<Node> {
    static NAMES: LazyLock<Vec<&'static str>> =
        LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());
    let mut nodes: Vec<Node> = Vec::new();
    let mut pending = vec![(tree.root(), None::<usize>)];
    while let Some((node, parent)) = pending.pop() {
        let id = nodes.len();
        let local = node.range();
        if let Some(parent) = parent {
            nodes[parent].children.push(id);
        }
        nodes.push(Node {
            name: NAMES[usize::from(node.term())],
            range: origin + local.start..origin + local.end,
            children: Vec::new(),
            parent,
        });
        pending.extend(node.children().rev().map(|child| (child, Some(id))));
    }
    nodes
}
