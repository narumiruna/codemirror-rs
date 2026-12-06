use std::{ops::Range, sync::LazyLock};

use crate::language::{
    css::input::Input,
    lezer::{
        ExternalOptions, ExternalToken, ExternalTokenizer, GrammarSpec, ParseError, Parser,
        SerializedTables,
        Specialization::{Extend, Replace},
        Specializer, StackView, SyntaxNode, SyntaxTree, TokenInput, Tokenizer,
    },
};

use super::{
    LessNodeKind::{self, *},
    Node,
    recovery::{self, Repair},
    tables,
};

pub(in crate::language) static PARSER: LazyLock<Parser> = LazyLock::new(|| {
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
            max_term: 133,
            repeat_node_count: tables::REPEAT_NODE_COUNT,
            tokenizers: &[
                external(descendant),
                external(unit),
                external(arg_list),
                Tokenizer::Internal(0),
                Tokenizer::Internal(1),
                Tokenizer::Internal(2),
                Tokenizer::Internal(3),
                Tokenizer::Internal(4),
            ],
            top_rule: [0, tables::TOP],
            token_prec: 2180,
        },
        &[
            Specializer::context_free(
                116,
                &[
                    ("lang", Replace(20)),
                    ("nth-child", Replace(20)),
                    ("nth-last-child", Replace(20)),
                    ("nth-of-type", Replace(20)),
                    ("nth-last-of-type", Replace(20)),
                    ("dir", Replace(20)),
                    ("host-context", Replace(20)),
                    ("and", Replace(122)),
                    ("or", Replace(122)),
                    ("not", Replace(37)),
                    ("only", Replace(37)),
                    ("url", Replace(43)),
                    ("url-prefix", Replace(43)),
                    ("domain", Replace(43)),
                    ("regexp", Replace(43)),
                    ("when", Extend(58)),
                    ("selector", Replace(71)),
                    ("from", Replace(86)),
                    ("to", Replace(87)),
                ],
            ),
            Specializer::context_free(
                23,
                &[
                    ("@import", Replace(63)),
                    ("@plugin", Replace(63)),
                    ("@media", Replace(76)),
                    ("@charset", Replace(78)),
                    ("@namespace", Replace(80)),
                    ("@keyframes", Replace(83)),
                    ("@supports", Replace(89)),
                ],
            ),
        ],
    )
    .expect("verified Less grammar tables")
});

/// Parse a stylesheet from the original UTF-16 units, without line projection
/// or surrogate replacement. Ranges and error offsets count units. The bare
/// tree has no configured node properties or checkpoints. Strict parsing skips
/// recovery. Permissive parsing uses bounded grammar recovery, which can differ
/// from Lezer and does not use the byte document's local repairs.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    // The three Less scanners inspect units only and do not read the LR stack.
    // The grammar has no context tracker. Both fixed specializers (including
    // the `when` extension) already match the full, exact unit lexeme.
    PARSER
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

/// Parse selected parts without joining them. Ranges are relative to the
/// first part and retain gaps. Strict errors report absolute source offsets.
/// See [`parse_raw_utf16`] for recovery limits.
pub fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    PARSER
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

const MAX_GRAMMAR_RECOVERY_BYTES: usize = 64 * 1024;

type ScanResult = Result<Option<ExternalToken>, ParseError>;

fn external(scan: fn(&mut TokenInput<'_>, &StackView<'_>) -> ScanResult) -> Tokenizer {
    Tokenizer::External(ExternalTokenizer::new_deterministic(
        ExternalOptions::default(),
        scan,
    ))
}

// The external tokenizers use the upstream's UTF-16 code unit predicates.
fn alpha(unit: u16) -> bool {
    matches!(unit, 65..=90 | 97..=122 | 161..)
}

fn space(unit: u16) -> bool {
    matches!(unit, 9..=13 | 32 | 133 | 160 | 5760 | 8192..=8202 | 8232 | 8233 | 8239 | 8287 | 12288)
}

fn descendant(input: &mut TokenInput<'_>, _: &StackView<'_>) -> ScanResult {
    if !input.peek(-1)?.is_some_and(space) {
        return Ok(None);
    }
    Ok(input
        .peek(0)?
        .is_some_and(|unit| alpha(unit) || matches!(unit, 95 | 35 | 46 | 91 | 58 | 45))
        .then(|| input.token(110)))
}

fn unit(input: &mut TokenInput<'_>, _: &StackView<'_>) -> ScanResult {
    if input.peek(-1)?.is_some_and(space) {
        return Ok(None);
    }
    let next = input.peek(0)?;
    if next == Some(37) {
        input.advance(1)?;
    } else if next.is_some_and(alpha) {
        while input.advance(1)?.is_some_and(alpha) {}
    } else {
        return Ok(None);
    }
    Ok(Some(input.token(1)))
}

fn arg_list(input: &mut TokenInput<'_>, _: &StackView<'_>) -> ScanResult {
    if input.peek(0)? == Some(40)
        && input
            .peek(-1)?
            .is_some_and(|unit| alpha(unit) || matches!(unit, 48..=57 | 95 | 45))
    {
        return input.token_at_offset(2, 1).map(Some);
    }
    Ok(None)
}

pub(super) fn parse_tree(source: &str) -> Result<SyntaxTree, ParseError> {
    PARSER.parse(source).or_else(|error| match error {
        ParseError::Ambiguous { .. } => PARSER.parse_glr(source),
        error => Err(error),
    })
}

pub(super) fn parse(
    source: &str,
    lone_cr_breaks: bool,
    prefix: Option<(&SyntaxTree, usize)>,
) -> (Vec<Node>, Option<SyntaxTree>) {
    let input = Input::new(source, lone_cr_breaks);
    let fragment = prefix.map(|(tree, end)| input.fragment(tree, end));
    let byte = |at| input.byte(at);
    let result = match PARSER.parse_incremental(&input.text, fragment) {
        Ok(tree) => return (flatten(&tree, None, byte), Some(tree)),
        Err(ParseError::Ambiguous { .. }) => PARSER.parse_glr(&input.text),
        Err(error) => Err(error),
    };
    if let Err(error) = &result
        && let Some(nodes) = recover_attribute_closer(&input.text, error, byte)
            .or_else(|| recover_nested_tag_escape(&input.text, error, byte))
    {
        return (nodes, None);
    }
    let nodes = match result {
        Ok(tree) => flatten(&tree, None, byte),
        Err(error) => match recovery::repair(&input.text, error) {
            Some((tree, repair)) => flatten(&tree, Some(&repair), byte),
            None => vec![
                Node {
                    kind: StyleSheet,
                    range: 0..source.len(),
                    parent: None,
                    children: vec![1],
                    closing: None,
                },
                Node {
                    kind: Error,
                    range: 0..source.len(),
                    parent: Some(0),
                    children: Vec::new(),
                    closing: None,
                },
            ],
        },
    };
    (nodes, None)
}

// Keep only one missing `]` at the start of a real ruleset block. The table
// parser handles selectors, quotes, comments, and call literals as usual.
fn recover_attribute_closer(
    input: &str,
    error: &ParseError,
    byte: impl Fn(usize) -> usize,
) -> Option<Vec<Node>> {
    let ParseError::UnexpectedToken { offset, .. } = *error else {
        return None;
    };
    if input.len() > MAX_GRAMMAR_RECOVERY_BYTES
        || input.as_bytes().get(offset) != Some(&b'{')
        || !input[..offset].contains('[')
    {
        return None;
    }
    let at = byte(offset);
    let tree = PARSER.parse_recovering(input).ok()?;
    let nodes = flatten(&tree, None, byte);
    let mut errors = nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| node.kind == Error);
    let (id, error) = errors.next()?;
    if error.range != (at..at) || errors.next().is_some() {
        return None;
    }
    let selector = &nodes[error.parent?];
    let block = nodes.get(id + 1)?;
    let (&last, preceding) = selector.children.split_last()?;
    let previous = preceding
        .iter()
        .rev()
        .map(|&child| nodes[child].kind)
        .find(|kind| !matches!(kind, Comment | LineComment))?;
    // GLR can also end an attribute here when its name or match value is absent.
    (selector.kind == AttributeSelector
        && last == id
        && !matches!(previous, OpenBracket | MatchOp)
        && block.kind == Block
        && block.range.start == at
        && nodes[block.parent?].kind == RuleSet)
        .then_some(nodes)
}

// The Less grammar rejects a hex escape at the end of a tag name. Keep
// Lezer's single error inside that name when the nested rule is complete.
fn recover_nested_tag_escape(
    input: &str,
    error: &ParseError,
    byte: impl Fn(usize) -> usize,
) -> Option<Vec<Node>> {
    let ParseError::UnexpectedToken { offset, .. } = *error else {
        return None;
    };
    if input.len() > MAX_GRAMMAR_RECOVERY_BYTES {
        return None;
    }
    let hex = input.get(offset..)?.strip_prefix('\\')?;
    let digits = hex
        .bytes()
        .take(6)
        .take_while(u8::is_ascii_hexdigit)
        .count();
    if digits == 0 {
        return None;
    }
    let escape = byte(offset)..byte(offset + 1 + digits);
    let tree = PARSER.parse_recovering(input).ok()?;
    let nodes = flatten(&tree, None, byte);
    let mut errors = nodes.iter().filter(|node| node.kind == Error);
    let error = errors.next()?;
    if error.range != escape || errors.next().is_some() {
        return None;
    }
    let tag = &nodes[error.parent?];
    let selector = &nodes[tag.parent?];
    let rule = &nodes[selector.parent?];
    let block = &nodes[*rule.children.last()?];
    (tag.kind == TagName
        && tag.range.start < escape.start
        && tag.range.end == escape.end
        && selector.kind == TagSelector
        && rule.kind == RuleSet
        && nodes[rule.parent?].kind == Block
        && block.kind == Block
        && block
            .children
            .last()
            .is_some_and(|&id| nodes[id].kind == CloseBrace))
    .then_some(nodes)
}

enum Entry<'a> {
    Syntax(SyntaxNode<'a>),
    Error(Range<usize>),
}

fn flatten(
    tree: &SyntaxTree,
    repair: Option<&Repair<'_>>,
    byte: impl Fn(usize) -> usize,
) -> Vec<Node> {
    let mut pending = vec![(Entry::Syntax(tree.root()), None::<usize>)];
    let mut nodes: Vec<Node> = Vec::new();
    while let Some((entry, parent)) = pending.pop() {
        let id = nodes.len();
        let (range, kind, closing) = match entry {
            Entry::Error(range) => (range, Error, None),
            Entry::Syntax(syntax) => {
                let raw = syntax.range();
                let had_width = !raw.is_empty();
                let range = match repair {
                    Some(repair) => repair.map_range(raw),
                    None => raw,
                };
                if parent.is_some() && range.is_empty() && had_width {
                    (range, Error, None)
                } else {
                    push_children(&mut pending, syntax, id, &range, repair);
                    let closing = match syntax.term() {
                        26 => Some(CloseParen),
                        60 => Some(CloseBrace),
                        _ => None,
                    };
                    (range, LessNodeKind::from_name(syntax.name()), closing)
                }
            }
        };
        let range = byte(range.start)..byte(range.end);
        if let Some(parent) = parent {
            if kind == Error
                && range.is_empty()
                && nodes[parent]
                    .children
                    .last()
                    .is_some_and(|&child| nodes[child].kind == Error && nodes[child].range == range)
            {
                continue;
            }
            nodes[parent].children.push(id);
        }
        nodes.push(Node {
            kind,
            range,
            parent,
            children: Vec::new(),
            closing,
        });
    }
    nodes
}

fn push_children<'a>(
    pending: &mut Vec<(Entry<'a>, Option<usize>)>,
    syntax: SyntaxNode<'a>,
    parent: usize,
    range: &Range<usize>,
    repair: Option<&Repair<'_>>,
) {
    let errors = repair.map_or(&[][..], |repair| repair.errors_in(range));
    if errors.is_empty() || syntax.children().len() == 0 && syntax.name() != "StyleSheet" {
        pending.extend(
            syntax
                .children()
                .rev()
                .map(|node| (Entry::Syntax(node), Some(parent))),
        );
        return;
    }
    let repair = repair.expect("removed ranges belong to a repair");
    let mut errors = errors.iter().rev().peekable();
    for child in syntax.children().rev() {
        let range = repair.map_range(child.range());
        while errors.peek().is_some_and(|error| {
            error.start >= range.end && !(range.is_empty() && error.start == range.start)
        }) {
            pending.push((Entry::Error(errors.next().unwrap().clone()), Some(parent)));
        }
        // A token may absorb masked text (for example as literal content).
        // Keep its real token range rather than adding an overlapping error.
        while errors
            .peek()
            .is_some_and(|error| error.end > range.start && !range.is_empty())
        {
            errors.next();
        }
        pending.push((Entry::Syntax(child), Some(parent)));
    }
    pending.extend(errors.map(|error| (Entry::Error(error.clone()), Some(parent))));
}

#[cfg(test)]
#[test]
fn nested_tag_escape_recovery_rejects_other_errors_and_contexts() {
    for source in [
        r"x\31 { color: red; }",
        r".card { .x\31 { color: red; } }",
        r".card { x\31 { color: red;",
        r".card { x\31 { color: red; } y\32 { color: blue; } }",
    ] {
        let error = parse_tree(source).unwrap_err();
        assert!(matches!(error, ParseError::UnexpectedToken { offset, .. }
            if offset == source.find('\\').unwrap()));
        assert!(
            recover_nested_tag_escape(source, &error, std::convert::identity).is_none(),
            "{source}"
        );
    }
}
