//! Shared runtime for the pinned `@lezer/javascript` 1.5.7 grammar.

use std::{borrow::Cow, ops::Range, sync::LazyLock};

use crate::{
    GrammarSpec, ParseError, Parser, SerializedTables, Specialization, Specializer, SyntaxTree,
    session::RecoveringSession,
};

mod specialize;
mod tables;
mod tokens;

#[doc(hidden)]
pub use specialize::identifier;
#[doc(hidden)]
pub use tables::{NODE_NAMES, REPEAT_NODE_COUNT, STATEMENTS, TS_TERMS};

static NAMES: LazyLock<Vec<&'static str>> =
    LazyLock::new(|| tables::NODE_NAMES.split(' ').collect());

/// Get the visible node name for a term in this grammar.
pub fn node_name(term: u16) -> Option<&'static str> {
    NAMES.get(usize::from(term)).copied()
}

/// Build the parser with independent TypeScript and JSX switches.
/// Set `expression` to parse a single expression instead of a script.
pub fn parser(typescript: bool, jsx: bool, expression: bool) -> Parser {
    build(typescript, jsx, expression, false)
}

/// Parse the complete input in UTF-16 code units, without decoding or line
/// normalization. Set `expression` for `SingleExpression`; otherwise use
/// `Script`. The TypeScript and JSX switches are independent.
///
/// Node ranges and error offsets count units, including lone surrogates.
/// Strict mode does not recover. Permissive mode uses bounded LR recovery,
/// which can differ from Lezer. Neither mode uses incremental state or
/// byte-document repairs. The input limit is 2^20 units, in addition to the
/// native work and stack limits.
pub fn parse_raw_utf16(
    typescript: bool,
    jsx: bool,
    expression: bool,
    source: &[u16],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    if source.len() > MAX_RAW_UNITS {
        return Err(ParseError::LimitExceeded { offset: 0 });
    }
    raw_parser(typescript, jsx, expression).parse_lr_utf16(source, strict)
}

/// Parse a stock JSX script and retain its ordinary cold resolution layout.
#[doc(hidden)]
pub fn parse_jsx_utf16_with_layout(
    typescript: bool,
    source: &[u16],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    if source.len() > MAX_RAW_UNITS {
        return Err(ParseError::LimitExceeded { offset: 0 });
    }
    raw_parser(typescript, true, false).parse_lr_utf16_retaining_cold_layout(source, strict)
}

/// As [`parse_raw_utf16`], but read only the selected parts of the original
/// input buffer. Parts must be ordered, in bounds, and nonoverlapping. A
/// selection of multiple parts cannot include empty ranges. Node positions
/// count from the start of the first range and retain gaps. Errors use
/// absolute source offsets. The limit applies to the original buffer.
pub fn parse_raw_utf16_ranges(
    typescript: bool,
    jsx: bool,
    expression: bool,
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    if source.len() > MAX_RAW_UNITS {
        let offset = ranges.first().map_or(0, |range| range.start);
        return Err(ParseError::LimitExceeded { offset });
    }
    raw_parser(typescript, jsx, expression).parse_lr_utf16_ranges(source, ranges, strict)
}

/// Parse JSX ranges for a typed handle that can serve rebased comment lookup.
#[doc(hidden)]
pub fn parse_jsx_utf16_ranges_with_layout(
    typescript: bool,
    expression: bool,
    source: &[u16],
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<SyntaxTree, ParseError> {
    if source.len() > MAX_RAW_UNITS {
        return Err(ParseError::LimitExceeded {
            offset: ranges.first().map_or(0, |r| r.start),
        });
    }
    raw_parser(typescript, true, expression)
        .parse_lr_utf16_ranges_retaining_cold_layout(source, ranges, strict)
}

/// Start one native `Script` frontier over an owned, whole UTF-16 document.
/// Use the same tokenizers, context tracker, and limits as the direct parser.
/// This does not take mounted ranges or retain completed-prefix checkpoints.
#[doc(hidden)]
pub fn script_unit_session(
    typescript: bool,
    jsx: bool,
    source: Vec<u16>,
    strict: bool,
) -> Result<RecoveringSession, ParseError> {
    if source.len() > MAX_RAW_UNITS {
        return Err(ParseError::LimitExceeded { offset: 0 });
    }
    Ok(RecoveringSession::new_lr_units(
        raw_parser(typescript, jsx, false),
        source,
        strict,
    ))
}

/// Start a `Script` frontier for disjoint mounted input. Cutoffs, parse
/// errors after startup, and output ranges count from the first range.
/// Apply the same source limit and range checks as the direct ranged parse.
#[doc(hidden)]
pub fn script_unit_range_session(
    typescript: bool,
    jsx: bool,
    source: Vec<u16>,
    ranges: &[Range<usize>],
    strict: bool,
) -> Result<RecoveringSession, ParseError> {
    let parser = checked_unit_parser(typescript, jsx, false, source.len())
        .map_err(|e| e.map_offset(|_| ranges.first().map_or(0, |r| r.start)))?;
    RecoveringSession::new_lr_unit_ranges(parser, source, ranges, strict)
}

/// Select the exact-unit grammar for a mixed job. Check the whole source
/// limit before the worker copies a mounted span into the LR session.
#[doc(hidden)]
pub fn checked_unit_parser(
    typescript: bool,
    jsx: bool,
    expression: bool,
    source_len: usize,
) -> Result<&'static Parser, ParseError> {
    if source_len > MAX_RAW_UNITS {
        Err(ParseError::LimitExceeded { offset: 0 })
    } else {
        Ok(raw_parser(typescript, jsx, expression))
    }
}

const MAX_RAW_UNITS: usize = 1 << 20;

fn raw_parser(typescript: bool, jsx: bool, expression: bool) -> &'static Parser {
    static PARSERS: [LazyLock<Parser>; 8] = [
        LazyLock::new(|| build(false, false, false, true)),
        LazyLock::new(|| build(false, true, false, true)),
        LazyLock::new(|| build(true, false, false, true)),
        LazyLock::new(|| build(true, true, false, true)),
        LazyLock::new(|| build(false, false, true, true)),
        LazyLock::new(|| build(false, true, true, true)),
        LazyLock::new(|| build(true, false, true, true)),
        LazyLock::new(|| build(true, true, true, true)),
    ];
    let index = usize::from(expression) * 4 + usize::from(typescript) * 2 + usize::from(jsx);
    &PARSERS[index]
}

fn build(typescript: bool, jsx: bool, expression: bool, exact_units: bool) -> Parser {
    let top_rule = if expression {
        tables::SINGLE_EXPRESSION
    } else {
        tables::TOP_RULE
    };
    let token_data = if typescript {
        Cow::Borrowed(tables::TS_TOKEN_DATA)
    } else {
        let mut patched = tables::TS_TOKEN_DATA.to_owned();
        patched.replace_range(tables::JS_DFA_PATCH_RANGE, tables::JS_DFA_PATCH);
        Cow::Owned(patched)
    };
    let specializer = |term, table: &[(&str, u16)]| {
        let entries: Vec<_> = table
            .iter()
            .filter_map(|&(text, entry)| {
                let term = entry >> 1;
                (typescript || !tables::TS_TERMS.contains(&term)).then_some((
                    text,
                    if entry & 1 == 0 {
                        Specialization::Replace(term)
                    } else {
                        Specialization::Extend(term)
                    },
                ))
            })
            .collect();
        Specializer::context_free(term, &entries)
    };
    let parser = Parser::deserialize_with_hooks(
        GrammarSpec {
            tables: SerializedTables {
                version: 14,
                states: tables::STATES,
                state_data: tables::STATE_DATA,
                goto: tables::GOTO,
                token_data: &token_data,
            },
            node_names: tables::NODE_NAMES,
            max_term: tables::MAX_TERM,
            repeat_node_count: tables::REPEAT_NODE_COUNT,
            tokenizers: &tokens::tokenizers(jsx, exact_units),
            top_rule,
            token_prec: tables::TOKEN_PREC,
        },
        &[
            specializer(328, specialize::IDENTIFIER),
            specializer(344, specialize::WORD),
            specializer(95, specialize::LESS_THAN),
        ],
    )
    .and_then(|parser| parser.with_dynamic_precedence(tables::DYNAMIC_PRECEDENCE))
    .expect("valid tables for the pinned JavaScript grammar");
    let tracker = tokens::track_newline();
    if exact_units {
        // Use the pin's non-strict context and prune recovery branches on
        // the raw path only. Keep the legacy byte path's token cache policy.
        parser
            .with_deterministic_context_tracker(tracker.with_non_strict_token_cache())
            .with_pruned_recovery()
            .with_packed_unit_output()
    } else {
        parser.with_deterministic_context_tracker(tracker)
    }
}
