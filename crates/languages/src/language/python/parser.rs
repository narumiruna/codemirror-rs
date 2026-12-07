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
static STRICT_UTF16_PARSER: LazyLock<Parser> =
    LazyLock::new(|| stock_parser(true).with_packed_unit_output());
// Use score pruning and cached reduction gotos within the existing work budget.
// Nested delimiter repairs can otherwise exhaust it before publishing a tree.
static RECOVERING_UTF16_PARSER: LazyLock<Parser> = LazyLock::new(|| {
    stock_parser(true)
        .with_pruned_recovery()
        .with_packed_unit_output()
});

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
    .with_deterministic_context_tracker(tokens::tracker())
}

/// Parse the stock Python `Script` rule from the original UTF-16 code units.
/// Ranges and error offsets count units, including unpaired surrogates. Line
/// breaks are not normalized. This tree has no configured node properties or
/// checkpoints. Strict mode skips recovery. Permissive mode uses bounded
/// grammar recovery, which can differ from Lezer. It does not use the byte
/// document's local repairs. The shared parser enforces its work and stack limits.
pub fn parse_raw_utf16(source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
    unit_parser(strict)
        .raw()
        .parse_lr_utf16(source, strict)
        .map(SyntaxTree::from_raw)
}

// Preserve the external tokenizer context and original coordinates across gaps.
pub(super) fn parse_raw_utf16_ranges(
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    unit_parser(strict)
        .raw()
        .parse_lr_utf16_ranges(source, ranges, strict)
        .map(SyntaxTree::from_raw)
}

#[cfg(test)]
mod tests;

static NAMES: LazyLock<Vec<&str>> = LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());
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
    let failure = match PARSER.parse_incremental_with_glr(text, fragment.as_slice()) {
        Ok((tree, diagnostic)) => {
            let mut parsed = result(
                Some(&tree),
                text.len(),
                source.len(),
                byte,
                diagnostic.is_some(),
            );
            let mut reuse = tree.reuse_stats();
            reuse.resumed_at = byte(reuse.resumed_at);
            parsed.strict = tree
                .has_incremental_state()
                .then_some(Cache { tree, reuse });
            return parsed;
        }
        Err(error) => error,
    };
    if let ParseError::UnexpectedToken { offset, .. } = failure {
        let suffix = fallback::suffix(text);
        if !suffix.is_empty() {
            let mut repaired = text.to_string();
            repaired.push_str(&suffix);
            if let Ok(tree) = parse_tree(&repaired) {
                return result(Some(&tree), text.len(), source.len(), byte, true);
            }
        }
        let before = &text[..offset.min(text.len())];
        let line = before.rfind('\n').map_or(0, |at| at + 1);
        if line != 0
            && line < text.len()
            && let Ok(tree) = parse_tree(&text[..line])
        {
            return result(Some(&tree), line, source.len(), byte, true);
        }
    }
    result(None, 0, source.len(), byte, true)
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
