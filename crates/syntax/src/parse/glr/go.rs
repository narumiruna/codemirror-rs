//! Stock hooks from `@lezer/go` 1.0.1. They read only exact code units and
//! the branch's semicolon context, so the byte and unit paths share them.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    ContextTracker, ExternalOptions, ExternalToken, ExternalTokenizer, ParseError, Parser,
    SyntaxTree, TokenInput, Tokenizer,
};

use super::{Cow, Glr, GlrMode, Source};

pub(super) mod bodies;

const SPACE: u16 = 179;
const INSERTED_SEMI: u16 = 177;
const BLOCK_COMMENT_CONTENT: u16 = 181;
const BLOCK_COMMENT_NEWLINE: u16 = 182;
const BLOCK_COMMENT_END: u16 = 183;

const TRACKED: &[u16] = &[
    184, 12, 17, 20, // identifier, String, Number, Rune
    13, 25, 53, // ), }, ]
    95, // IncDecOp
    142, 144, 145, 148, // return, break, continue, fallthrough
];

// Only the built-in shift hook can install this context type.
#[derive(PartialEq, Eq)]
struct SemicolonContext(bool);

static TOKENIZERS: LazyLock<[Tokenizer; 4]> = LazyLock::new(|| {
    [
        Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions {
                contextual: true,
                ..ExternalOptions::default()
            },
            |input, stack| {
                semicolon(
                    input,
                    stack.context::<SemicolonContext>().is_some_and(|c| c.0),
                )
            },
        )),
        1.into(),
        2.into(),
        Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions::default(),
            |input, _| block_comment(input),
        )),
    ]
});

impl Parser {
    #[doc(hidden)]
    pub fn stock_go_tokenizers() -> &'static [Tokenizer; 4] {
        &TOKENIZERS
    }

    #[doc(hidden)]
    pub fn with_stock_go_context(self) -> Self {
        self.with_deterministic_context_tracker(
            ContextTracker::new(SemicolonContext(false))
                .with_shift(|&SemicolonContext(after_term), term, _, _| {
                    let next = if term == SPACE {
                        after_term
                    } else {
                        TRACKED.contains(&term)
                    };
                    Ok((next != after_term).then_some(SemicolonContext(next)))
                })
                // Lezer's pushStackDedup compares positions and LR states, not
                // semicolon contexts. Equal scores keep the earlier repair.
                // The stock tracker is strict but uses Lezer's default hash.
                .with_cold_hash(|_| 0)
                .with_recovery_state_dedup(),
        )
    }

    /// Parse raw UTF-16 with the stock Go hooks and GLR profile.
    /// Ordinary parses can use the pinned packed output. The stock
    /// context hash is zero; its EOF marker does not change named geometry.
    /// Panics if this parser does not use those hooks and immutable specializers.
    #[doc(hidden)]
    pub fn parse_go_units(&self, source: &[u16], strict: bool) -> Result<SyntaxTree, ParseError> {
        let mut parse = Glr::with_source(
            self,
            Source::Units(Cow::Borrowed(source)),
            self.go_unit_mode(strict),
        );
        parse.enable_cold_strict_units();
        parse.drive()
    }

    /// Apply the stock Go hooks and GLR profile to selected exact units.
    /// See [`Self::parse_lr_utf16_ranges`] for ranges and error coordinates.
    #[doc(hidden)]
    pub fn parse_go_unit_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_unit_ranges(source, ranges, self.go_unit_mode(strict), false, |parse| {
            parse.enable_cold_strict_units();
        })
    }

    pub(super) fn stock_go_context(&self) -> bool {
        self.go_glr_profile
            && self
                .context_tracker
                .as_ref()
                .is_some_and(|tracker| tracker.start.get::<SemicolonContext>().is_some())
    }

    pub(super) fn go_unit_mode(&self, strict: bool) -> GlrMode {
        assert!(
            self.stock_go_context()
                && self.specializers.iter().all(|s| s.is_context_free())
                && self.tokenizers.len() == TOKENIZERS.len()
                && self
                    .tokenizers
                    .iter()
                    .zip(TOKENIZERS.iter())
                    .all(|(actual, stock)| {
                        match (actual, stock) {
                            (Tokenizer::Internal(a), Tokenizer::Internal(b)) => a == b,
                            (Tokenizer::External(a), Tokenizer::External(b)) => {
                                Arc::ptr_eq(&a.scan, &b.scan)
                            }
                            _ => false,
                        }
                    }),
            "direct Go UTF-16 parsing requires the stock Go hooks and immutable specializers"
        );
        if strict {
            GlrMode::EditorStrict
        } else {
            GlrMode::Recovering
        }
    }
}

// Stock Go has no long-buffer pruning rule on the native frontier. Group
// possible LR equals by their state hash, then verify frames and context.
// Keep the higher score and record count, or the later branch on a tie,
// exactly as the pairwise prune does. Survivors stay in arrival order.
pub(super) fn prune_frontier(
    branches: &mut Vec<super::Branch>,
    pos: usize,
    work: &super::Work,
) -> Result<(), ParseError> {
    const CAP: usize = super::EDITOR_MAX_BRANCHES;
    const BUCKETS: usize = 64;
    const {
        assert!(CAP <= u64::BITS as usize);
    }
    debug_assert!(branches.len() <= CAP);
    if branches.len() < 2 {
        return Ok(());
    }
    let mut first = [CAP; BUCKETS];
    let mut next = [CAP; CAP];
    let mut winners = [0; CAP];
    let mut losers = 0u64;
    for (i, b) in branches.iter().enumerate() {
        work.spend(pos, 1)?;
        let frame = b.stack.frames.last().unwrap();
        let hash = frame.prefix_hash.wrapping_mul(16777619) ^ u32::from(frame.state);
        let slot = (hash as usize) % BUCKETS;
        let mut key = first[slot];
        loop {
            if key == CAP {
                next[i] = first[slot];
                first[slot] = i;
                winners[i] = i;
                break;
            }
            let winner = winners[key];
            let a = &branches[winner];
            if a.equivalent(b, pos, work, true, super::FrameComparison::TopFirst)? {
                let loser = if (a.score, a.records) > (b.score, b.records) {
                    i
                } else {
                    winners[key] = i;
                    winner
                };
                losers |= 1 << loser;
                break;
            }
            key = next[key];
        }
    }
    if losers != 0 {
        work.spend(pos, branches.len())?;
        let mut mask = 1u64;
        branches.retain(|_| {
            let keep = losers & mask == 0;
            mask <<= 1;
            keep
        });
    }
    Ok(())
}

fn semicolon(
    input: &TokenInput<'_>,
    after_term: bool,
) -> Result<Option<ExternalToken>, ParseError> {
    let mut offset = 0;
    loop {
        let next = input.peek(offset)?;
        if matches!(next, Some(41 | 125))
            || after_term
                && (matches!(next, None | Some(10 | 13))
                    || next == Some(47) && input.peek(offset + 1)? == Some(47))
        {
            return Ok(Some(input.token(INSERTED_SEMI)));
        }
        if !matches!(next, Some(32 | 9)) {
            return Ok(None);
        }
        offset += 1;
    }
}

// The local token group in the published parser has two matches, newline and
// `*/`, and an @else term that consumes everything up to either one or EOF.
fn block_comment(input: &mut TokenInput<'_>) -> Result<Option<ExternalToken>, ParseError> {
    let start = input.position();
    let mut end = start;
    let mut next = input.peek(0)?;
    loop {
        let delimiter = match next {
            None => break,
            Some(10) => Some((BLOCK_COMMENT_NEWLINE, 1)),
            Some(42) if input.peek(1)? == Some(47) => Some((BLOCK_COMMENT_END, 2)),
            _ => None,
        };
        if let Some((term, len)) = delimiter {
            if end == start {
                // Like the local DFA, accept at the cursor after advancing,
                // on the right side of a seam.
                input.advance(len)?;
                return Ok(Some(input.token(term)));
            }
            break;
        }
        // The local @else token ends at a positive relative offset from
        // the start. At a seam this is just after the last consumed unit,
        // not at the next selected unit where advance puts the cursor.
        end = input.position() + 1;
        next = input.advance(1)?;
    }
    Ok((end > start).then_some(ExternalToken {
        term: BLOCK_COMMENT_CONTENT,
        end,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        external::Input,
        parse::{Work, session::RecoveringSession},
    };

    fn parser_with_non_stock_scanner() -> Parser {
        let mut parser = crate::javascript::parser(false, false, false)
            .with_stock_go_context()
            .with_go_glr_profile();
        parser.specializers = Box::new([]);
        parser.tokenizers = Box::new(TOKENIZERS.clone());
        parser.tokenizers[0] = Tokenizer::External(ExternalTokenizer::new_deterministic(
            ExternalOptions::default(),
            |_, _| unreachable!("arbitrary hook must not run on units"),
        ));
        parser
    }

    #[test]
    fn hashed_frontier_preserves_ties_and_collisions_in_arrival_order() {
        let parser = parser_with_non_stock_scanner();
        let parse = Glr::with_source(
            &parser,
            Source::Units(Cow::Borrowed(&[])),
            GlrMode::EditorStrict,
        );
        let work = Work::for_test(100_000);
        let make = || {
            (0..36usize)
                .map(|i| {
                    let mut branch = parse.pending[0].fork(&work).unwrap();
                    // States 64 apart have the same bucket. Within a state, starts
                    // remain significant, even with the same state-prefix hash.
                    branch.stack.push(1 + (i % 3) as u16 * 64, i % 2);
                    branch.score = if i % 3 == 0 { 0 } else { (i % 5) as i64 };
                    branch.records = if i % 3 == 0 { 0 } else { i % 4 };
                    branch.lookahead = i;
                    branch
                })
                .collect::<Vec<_>>()
        };
        let mut expected = make();
        let mut actual = make();
        super::super::prune_branches(
            &mut expected,
            0,
            &work,
            super::super::FrameComparison::TopFirst,
        )
        .unwrap();
        prune_frontier(&mut actual, 0, &work).unwrap();
        assert_eq!(
            actual.iter().map(|b| b.lookahead).collect::<Vec<_>>(),
            expected.iter().map(|b| b.lookahead).collect::<Vec<_>>()
        );
    }

    #[test]
    #[should_panic(expected = "direct Go UTF-16 parsing requires the stock Go hooks")]
    fn deterministic_external_callbacks_do_not_opt_in_to_units() {
        let _ = parser_with_non_stock_scanner().parse_go_units(&[0xd800], true);
    }

    #[test]
    #[should_panic(expected = "direct Go UTF-16 parsing requires the stock Go hooks")]
    fn deterministic_external_callbacks_do_not_opt_in_to_unit_jobs() {
        static PARSER: LazyLock<Parser> = LazyLock::new(parser_with_non_stock_scanner);
        let _ = RecoveringSession::new_go_units(&PARSER, vec![0xd800], true);
    }

    #[test]
    fn go_comment_uses_local_token_end_rules_across_gaps() {
        use crate::external::RangedUnits;

        let source = [0xd800, 13, 10, 42, 42, 10, 47, 42, 0xdc00];
        let ranges = [0..1, 2..3, 4..5, 6..7, 8..9];
        let input = Input::new(Source::Ranged(
            RangedUnits::new(Cow::Borrowed(&source), &ranges).unwrap(),
        ));
        let work = Work::new(50);
        for (start, term, end) in [
            (0, BLOCK_COMMENT_CONTENT, 1),
            (1, BLOCK_COMMENT_NEWLINE, 4),
            (4, BLOCK_COMMENT_END, 8),
            (8, BLOCK_COMMENT_CONTENT, 9),
        ] {
            assert_eq!(
                block_comment(&mut input.cursor(start, &work, None)),
                Ok(Some(ExternalToken { term, end }))
            );
        }
    }

    #[test]
    fn go_comment_reads_spend_work_on_exact_units() {
        let input = Input::new(Source::Units(Cow::Borrowed(&[0xd800, 0xdfff])));
        let work = Work::new(2);
        let mut cursor = input.cursor(0, &work, None);
        assert_eq!(
            block_comment(&mut cursor),
            Err(ParseError::LimitExceeded { offset: 0 })
        );
    }
}
