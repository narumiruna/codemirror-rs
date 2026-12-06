use std::{ops::Range, sync::LazyLock};

use crate::Text;

use super::{
    super::{
        lezer::{
            GrammarSpec, ParseError, Parser, ReuseStats, SerializedTables, Specializer, SyntaxTree,
            TreeFragment,
        },
        line_projection::NormalizedInput,
        wast::WastLinePolicy,
    },
    Node, fallback, tables, tokens,
};

static PARSER: LazyLock<Parser> = LazyLock::new(|| stock_parser(false));
static STRICT_UTF16_PARSER: LazyLock<Parser> = LazyLock::new(|| stock_parser(true));
// Use score pruning and cached reduction gotos within the existing work budget.
// Nested delimiter repairs can otherwise exhaust it before publishing a tree.
static RECOVERING_UTF16_PARSER: LazyLock<Parser> =
    LazyLock::new(|| stock_parser(true).with_pruned_recovery());

fn unit_parser(strict: bool) -> &'static Parser {
    if strict {
        &STRICT_UTF16_PARSER
    } else {
        &RECOVERING_UTF16_PARSER
    }
}

fn stock_parser(exact_units: bool) -> Parser {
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
            tokenizers: &tokens::tokenizers(exact_units),
            top_rule: tables::TOP_RULE,
            token_prec: tables::TOKEN_PREC,
        },
        &[Specializer::context_free(
            tables::IDENTIFIER,
            tables::SPECIALIZATIONS,
        )],
    )
    .expect("valid tables for the pinned Python grammar")
    .with_deterministic_context_tracker(tokens::tracker(exact_units))
}

/// Parse the stock Python `Script` rule from the original UTF-16 code units.
/// Ranges and error offsets count units, including unpaired surrogates. Line
/// breaks are not normalized. This tree has no configured node properties or
/// checkpoints. Strict mode skips recovery. Permissive mode uses bounded
/// grammar recovery, which can differ from Lezer. It does not use the byte
/// document's local repairs. The input limit is 2^20 units, in addition to
/// the native work and context limits.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    if source.len() > MAX_PARSE_UNITS {
        return Err(ParseError::LimitExceeded { offset: 0 });
    }
    unit_parser(strict)
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

// Use the borrowed range input with the exact-unit context tracker. Apply
// the unit cap to the full span, including gaps, to bound the work budget.
pub(super) fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    if let (Some(first), Some(last)) = (ranges.first(), ranges.last())
        && last.end.saturating_sub(first.start) > MAX_PARSE_UNITS
    {
        return Err(ParseError::LimitExceeded {
            offset: first.start,
        });
    }
    unit_parser(strict)
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

#[cfg(test)]
mod tests;

static NAMES: LazyLock<Vec<&str>> = LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());
const MAX_PARSE_BYTES: usize = 1 << 20;
const MAX_PARSE_UNITS: usize = 1 << 20;
const MAX_REPAIR_BYTES: usize = 64 * 1024;
const PAREN_R: u16 = 23;
pub(super) const BRACKET_R: u16 = 54;

pub(super) fn name(term: u16) -> &'static str {
    NAMES[usize::from(term)]
}

#[derive(Debug)]
pub(super) struct Cache {
    tree: SyntaxTree,
    pub(super) reuse: ReuseStats,
}

pub(super) struct Parsed {
    pub(super) nodes: Vec<Node>,
    pub(super) recovered: bool,
    pub(super) fallback_start: Option<usize>,
    pub(super) strict: Option<Cache>,
}

pub(super) fn parse(
    source: &Text,
    prefix: Option<(&Cache, Option<usize>)>,
    line_policy: WastLinePolicy,
) -> Parsed {
    if source.len() > MAX_PARSE_BYTES {
        return result(None, 0, source.len(), |at| at, true);
    }
    // For explicit LF in raw text, even the CR in a physical CRLF is
    // content. In indexed text, the stored break markers take precedence.
    // Leave content CR and LF to the grammar; only LF ends a short string.
    let input = if line_policy == WastLinePolicy::ExplicitLf && !source.has_explicit_lines() {
        NormalizedInput {
            text: source.as_str().into(),
            offsets: Default::default(),
        }
    } else {
        NormalizedInput::for_text(source, line_policy.lone_cr_breaks())
    };
    let text = &input.text;
    let byte = |at| input.original_byte(at);
    let fragment = prefix.map(|(cache, first_edit)| {
        let end = first_edit.map_or(text.len(), |mut at| {
            // The edit can form or split a raw CRLF at the prefix boundary.
            if at > 0 && source.as_str().as_bytes()[at - 1] == b'\r' {
                at -= 1;
            }
            input.normalized_byte(at)
        });
        TreeFragment {
            tree: &cache.tree,
            old_range: 0..end,
            new_range: 0..end,
        }
    });
    let failure = match PARSER.parse_incremental(text, fragment) {
        Ok(tree) => {
            let mut parsed = result(Some(&tree), text.len(), source.len(), byte, false);
            let mut reuse = tree.reuse_stats();
            reuse.resumed_at = byte(reuse.resumed_at);
            parsed.strict = Some(Cache { tree, reuse });
            return parsed;
        }
        Err(error) => match try_glr(text, error) {
            Ok(tree) => return result(Some(&tree), text.len(), source.len(), byte, false),
            Err(error) => error,
        },
    };
    if let ParseError::UnexpectedToken {
        offset,
        state,
        term,
    } = failure
        && text.len() <= MAX_REPAIR_BYTES
    {
        let suffix = fallback::suffix(text);
        if !suffix.is_empty() {
            let mut repaired = text.to_string();
            repaired.push_str(&suffix);
            if let Ok(tree) = parse_tree(&repaired) {
                return result(Some(&tree), text.len(), source.len(), byte, true);
            }
        }
        let recover_closer = term.filter(|&term| {
            term == BRACKET_R
                || term == PAREN_R
                    && text[offset..]
                        .split_once('\n')
                        .is_some_and(|(_, later)| !later.trim().is_empty())
        });
        let before = &text[..offset.min(text.len())];
        let line = before.rfind('\n').map_or(0, |at| at + 1);
        // Use cheap boundary checks before retrying. The recovered tree must
        // also show that the boundary belongs to the intended construct.
        let value_boundary = match text.as_bytes().get(offset) {
            Some(b',') => Some(","),
            Some(b')') => Some(")"),
            _ => None,
        };
        let statement_boundary = matches!(text.as_bytes().get(offset), None | Some(b'\n' | b';'));
        let assignment_boundary = statement_boundary && before[line..].contains('=');
        let member_boundary = statement_boundary && before[line..].contains('.');
        let header_newline = term == Some(tables::NEWLINE)
            && PARSER.tables().has_action(state, tables::COLON).is_some();
        let missing_indent = offset < text.len()
            && PARSER.tables().has_action(state, tables::INDENT).is_some()
            && before[line..]
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t'));
        if (recover_closer.is_some()
            || value_boundary.is_some()
            || assignment_boundary
            || member_boundary
            || header_newline
            || missing_indent)
            && let Ok(tree) = PARSER.parse_recovering(text)
            && (recover_closer.is_some_and(|closer| is_single_closer_repair(&tree, offset, closer))
                || value_boundary
                    .is_some_and(|token| is_missing_delimited_value(&tree, text, offset, token))
                || assignment_boundary
                    && is_single_trailing_insertion(&tree, offset, "AssignStatement", "AssignOp")
                || member_boundary
                    && is_single_trailing_insertion(&tree, offset, "MemberExpression", ".")
                || header_newline && is_missing_suite_colon(&tree, offset)
                // Keep the empty suite and the dedented sibling, not a tree
                // that reparents the line or recovers from multiple errors.
                || missing_indent && is_single_trailing_insertion(&tree, offset, "Body", ":"))
        {
            return result(Some(&tree), text.len(), source.len(), byte, true);
        }
        if line != 0
            && line < text.len()
            && let Ok(tree) = parse_tree(&text[..line])
        {
            return result(Some(&tree), line, source.len(), byte, true);
        }
    }
    result(None, 0, source.len(), byte, true)
}

// Publish only the supported closer repairs, with no errors elsewhere.
fn is_single_closer_repair(tree: &SyntaxTree, offset: usize, closer: u16) -> bool {
    let mut stack = vec![tree.root()];
    let mut found = false;
    while let Some(parent) = stack.pop() {
        let mut previous = None;
        let mut children = parent.children().peekable();
        while let Some(node) = children.next() {
            if !node.is_error() {
                stack.push(node);
                if node.name() != "Comment" {
                    previous = Some(node.term());
                }
                continue;
            }
            let range = offset..offset + 1;
            let valid = match closer {
                PAREN_R => {
                    parent.term() == tables::TUPLE_EXPRESSION
                        && parent.range() == range
                        && parent
                            .children()
                            .map(|child| (child.term(), child.range()))
                            .eq([(0, offset..offset), (PAREN_R, range)])
                }
                BRACKET_R if parent.term() == tables::ARG_LIST => {
                    node.range() == range
                        && node
                            .children()
                            .map(|child| (child.term(), child.range()))
                            .eq([(BRACKET_R, range)])
                }
                // An empty subscript has one missing index and a real `]`.
                BRACKET_R if parent.name() == "MemberExpression" => {
                    previous == Some(tables::BRACKET_L)
                        && node.range() == (offset..offset)
                        && node.children().next().is_none()
                        && children
                            .peek()
                            .is_some_and(|next| next.term() == BRACKET_R && next.range() == range)
                }
                _ => false,
            };
            if found || !valid {
                return false;
            }
            found = true;
        }
    }
    found
}

// Keep the suffix syntax only when recovery inserted one missing child after
// the expected token. Do not accept deleted tokens or errors elsewhere.
fn is_single_trailing_insertion(
    tree: &SyntaxTree,
    offset: usize,
    parent_name: &str,
    previous_name: &str,
) -> bool {
    let mut stack = vec![tree.root()];
    let mut found = false;
    while let Some(parent) = stack.pop() {
        let mut previous = "";
        for node in parent.children() {
            if node.is_error() {
                if found
                    || parent.name() != parent_name
                    || parent.range().end != offset
                    || previous != previous_name
                    || node.range() != (offset..offset)
                    || node.children().next().is_some()
                {
                    return false;
                }
                found = true;
            } else {
                stack.push(node);
            }
            if node.name() != "Comment" {
                previous = node.name();
            }
        }
    }
    found
}

// Keep the real delimiter when recovery inserts one missing call operand,
// keyword argument value, or function parameter default.
fn is_missing_delimited_value(
    tree: &SyntaxTree,
    text: &str,
    offset: usize,
    boundary: &str,
) -> bool {
    let root = tree.root();
    let mut stack = vec![(root, root.term(), false)];
    let mut found = false;
    while let Some((parent, outer_term, in_argument)) = stack.pop() {
        // Follow binary expressions that reach this argument boundary,
        // including nested right operands with a higher precedence.
        let binary =
            in_argument && parent.name() == "BinaryExpression" && parent.range().end == offset;
        let call = parent.term() == tables::ARG_LIST;
        // Lambdas also have a ParamList, but not a parenthesized one.
        let parameters =
            parent.term() == tables::PARAM_LIST && outer_term == tables::FUNCTION_DEFINITION;
        let at_boundary = (call || parameters)
            && parent
                .children()
                .any(|child| child.name() == boundary && child.range() == (offset..offset + 1));
        let mut after_operator = false;
        for node in parent.children() {
            if node.is_error() {
                if found
                    || !after_operator
                    || node.range() != (offset..offset)
                    || node.children().next().is_some()
                {
                    return false;
                }
                found = true;
            } else {
                stack.push((node, parent.term(), (call && at_boundary) || binary));
            }
            match node.name() {
                "Comment" => {}
                "ArithOp" => after_operator = binary,
                // Named expressions use AssignOp too, but their token is `:=`.
                "AssignOp" => {
                    after_operator = at_boundary && text.get(node.range()) == Some("=");
                }
                _ => after_operator = false,
            }
        }
    }
    found
}

// Keep a supported suite only when its opening colon is the sole insertion
// and a real statement follows it.
fn is_missing_suite_colon(tree: &SyntaxTree, offset: usize) -> bool {
    let mut stack = vec![(tree.root(), false)];
    let mut found = false;
    while let Some((parent, supported_body)) = stack.pop() {
        let conditional = parent.term() == tables::IF_STATEMENT;
        let supported_parent = matches!(
            parent.term(),
            tables::FUNCTION_DEFINITION
                | tables::CLASS_DEFINITION
                | tables::FOR_STATEMENT
                | tables::TRY_STATEMENT
        );
        let mut after_else = false;
        for (index, node) in parent.children().enumerate() {
            if node.is_error() {
                if found
                    || !supported_body
                    || index != 0
                    || parent.range().start != offset
                    || node.range() != (offset..offset)
                    || node.children().next().is_some()
                    || !parent
                        .children()
                        .any(|child| tables::STATEMENTS.contains(&child.term()))
                {
                    return false;
                }
                found = true;
            } else {
                stack.push((
                    node,
                    node.term() == tables::BODY && (supported_parent || after_else),
                ));
            }
            // The pinned grammar recovers a missing conditional `else` colon
            // as an insertion, but not a missing `if` or `elif` colon.
            if conditional && node.name() != "Comment" {
                after_else = node.term() == tables::ELSE;
            }
        }
    }
    found
}

fn parse_tree(source: &str) -> Result<SyntaxTree, ParseError> {
    PARSER.parse(source).or_else(|error| try_glr(source, error))
}

fn try_glr(source: &str, error: ParseError) -> Result<SyntaxTree, ParseError> {
    match error {
        ParseError::Ambiguous { .. } => PARSER.parse_glr(source),
        other => Err(other),
    }
}

fn result(
    tree: Option<&SyntaxTree>,
    cutoff: usize,
    end: usize,
    byte: impl Fn(usize) -> usize,
    recovered: bool,
) -> Parsed {
    let mut nodes = Vec::<Node>::new();
    if let Some(tree) = tree {
        let mut stack = vec![(Some(tree.root()), None::<usize>)];
        while let Some((syntax, parent)) = stack.pop() {
            let Some(syntax) = syntax else {
                let at = byte(cutoff);
                error_node(
                    &mut nodes,
                    parent.expect("missing closer has a parent"),
                    at..at,
                );
                continue;
            };
            let id = nodes.len();
            let range = syntax.range();
            if let Some(parent) = parent {
                nodes[parent].children.push(id);
            }
            let beyond = parent.is_some() && range.end > cutoff;
            let missing = beyond && range.start >= cutoff;
            let range = byte(range.start.min(cutoff))..byte(range.end.min(cutoff));
            nodes.push(Node {
                term: if missing { 0 } else { syntax.term() },
                range,
                parent,
                children: Vec::new(),
            });
            if !missing {
                if beyond && syntax.children().all(|child| child.range().end <= cutoff) {
                    // Anonymous synthetic closers do not appear as tree nodes.
                    stack.push((None, Some(id)));
                }
                stack.extend(syntax.children().rev().map(|child| (Some(child), Some(id))));
            }
        }
    } else {
        nodes.push(Node {
            term: tables::TOP_RULE[1],
            range: 0..end,
            parent: None,
            children: Vec::new(),
        });
    }
    let remainder = byte(cutoff);
    nodes[0].range = 0..end;
    let fallback_start = (remainder < end).then_some(remainder);
    if fallback_start.is_some() {
        error_node(&mut nodes, 0, remainder..end);
    }
    Parsed {
        nodes,
        recovered,
        fallback_start,
        strict: None,
    }
}

fn error_node(nodes: &mut Vec<Node>, parent: usize, range: Range<usize>) {
    let id = nodes.len();
    nodes[parent].children.push(id);
    nodes.push(Node {
        term: 0,
        range,
        parent: Some(parent),
        children: Vec::new(),
    });
}
