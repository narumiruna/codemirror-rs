use std::{ops::Range, sync::Arc};

use super::{SqlDonorSelection, SqlLanguage, SqlRangeParseOutput};
use crate::language::lezer::{ParseError, partial::Partial};

struct Input {
    rounds: std::cell::Cell<usize>,
    language: SqlLanguage,
    source: Arc<[u16]>,
    ranges: Vec<Range<usize>>,
}

// Wrappers and the live LR job borrow the exact configured parser and input.
// Drop them before releasing those handles, including on an abandoned wake.
self_cell::self_cell! {
    pub(in crate::language) struct SqlOwnedJob {
        owner: Input,
        #[not_covariant]
        dependent: Partial,
    }
}

impl SqlOwnedJob {
    pub(in crate::language) fn start(
        language: &SqlLanguage,
        source: Arc<[u16]>,
        ranges: Vec<Range<usize>>,
        strict: bool,
        donors: &[SqlDonorSelection<'_>],
        stop: Option<usize>,
    ) -> Result<Self, ParseError> {
        Self::try_new(
            Input {
                rounds: Default::default(),
                language: language.clone(),
                source,
                ranges,
            },
            |input| {
                input
                    .language
                    .start_donor_parse(&input.source, &input.ranges, strict, donors, stop)
            },
        )
    }

    pub(super) fn stop(&self) -> Option<usize> {
        self.with_dependent(|_, p| p.stopped_at())
    }
    pub(super) fn restrict(&mut self, target: usize, len: usize) {
        if target < len && self.stop().is_none_or(|old| old > target) {
            self.with_dependent_mut(|_, p| p.stop_at(target));
        }
    }
    pub(super) fn position(&self) -> usize {
        self.with_dependent(|_, parse| parse.parsed_pos())
    }

    pub(super) fn take_tree(&mut self) -> Result<(usize, SqlRangeParseOutput), ParseError> {
        let pos = self.position();
        self.with_dependent_mut(|_, parse| {
            if parse.stopped_at().is_none_or(|end| end > pos) {
                parse.stop_at(pos);
            }
        });
        Ok((pos, self.run(usize::MAX)?.1.expect("stopped SQL parse")))
    }

    pub(in crate::language) fn run(
        &mut self,
        rounds: usize,
    ) -> Result<(usize, Option<SqlRangeParseOutput>), ParseError> {
        self.with_dependent_mut(|input, parse| {
            let limit = input.source.len().saturating_mul(8).saturating_add(4096);
            let remaining = limit.saturating_sub(input.rounds.get());
            for used in 1..=rounds.min(remaining) {
                if let Some(out) = parse.advance(usize::MAX, 1)? {
                    let (tree, _, (count, fragments)) = out.take();
                    return Ok((
                        used,
                        Some(SqlRangeParseOutput::new(
                            &input.language,
                            input.source.clone(),
                            &input.ranges,
                            tree,
                            count,
                            fragments,
                            false,
                        )),
                    ));
                }
            }
            if rounds > remaining {
                return Err(ParseError::LimitExceeded {
                    offset: parse.parsed_pos(),
                });
            }
            input.rounds.set(input.rounds.get() + rounds);
            Ok((rounds, None))
        })
    }
}
