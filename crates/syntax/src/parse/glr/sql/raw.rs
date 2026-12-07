//! Explicit SQL selections. A cache belongs to its donor, not to the parser
//! that requests the selection. The recipient supplies the LR goto and rows.
use super::*;
use crate::tree::sql::RootCheck;

pub struct SqlRawFragments<'a> {
    pub parser: &'a Parser,
    pub cache: &'a SqlRangeFragments,
    pub gaps: &'a [Gap],
    pub compatible_types: &'a [bool],
}

pub struct SqlRawDonor<'a> {
    pub parser: &'a Parser,
    pub cache: &'a SqlRangeFragments,
    pub gaps: &'a [Gap],
    pub edges: Option<(bool, bool)>,
}

pub struct SqlRawTree {
    pub tree: SyntaxTree,
    pub shared_records: Vec<Range<usize>>,
}

impl<'p, 's> SqlRangeSession<'p, 's> {
    #[doc(hidden)]
    pub fn with_donors(
        parser: &'p Parser,
        source: &'s [u16],
        ranges: &[Range<usize>],
        strict: bool,
        donors: &[SqlRawDonor<'_>],
        rows: &[usize],
    ) -> Result<Self, ParseError> {
        Self::raw(parser, source, ranges, strict, donors, &|term, id| {
            id.is_some() && id == rows.get(usize::from(term)).copied()
        })
    }

    fn raw(
        parser: &'p Parser,
        source: &'s [u16],
        ranges: &[Range<usize>],
        strict: bool,
        donors: &[SqlRawDonor<'_>],
        compatible: RootCheck<'_>,
    ) -> Result<Self, ParseError> {
        let mut session = Self::new(parser, source, ranges, strict, &Default::default(), &[])?;
        session.copies = Some(Vec::new());
        let eligible = |p: &Parser| {
            p.context_tracker.as_ref().is_none_or(|t| {
                t.deterministic && (t.token_cache_ignores_context || t.cold_hash.is_some())
            }) && p.specializers.is_empty()
                && p.tokenizers
                    .iter()
                    .all(|t| !matches!(t, crate::Tokenizer::External(h) if !h.deterministic))
        };
        if !eligible(parser) {
            return Ok(session);
        }
        let mut intervals: Vec<_> = donors
            .iter()
            .flat_map(|d| d.gaps.iter().map(|(_, b)| b))
            .collect();
        intervals.sort_by_key(|r| r.start);
        if intervals.windows(2).any(|w| w[0].end > w[1].start) {
            return Ok(session);
        }
        let raw =
            &source[ranges.first().map_or(0, |r| r.start)..ranges.last().map_or(0, |r| r.end)];
        let mut grafts = Grafts::default();
        for (index, d) in donors.iter().enumerate() {
            if d.cache.fragments.is_empty() {
                continue;
            }
            let mut ends = (0, 0);
            if !d.gaps.iter().all(|(a, b)| {
                let valid = !a.is_empty()
                    && a.len() == b.len()
                    && a.start >= ends.0
                    && b.start >= ends.1
                    && a.end <= d.cache.doc_len
                    && b.end <= source.len();
                ends = (a.end, b.end);
                valid
            }) {
                return Ok(session);
            }
            if !eligible(d.parser) || !same_grammar(parser, d.parser) {
                continue;
            }
            let gaps = range_gaps(d.cache, ranges, d.gaps, source.len());
            if !gaps
                .iter()
                .all(|(g, _, _)| d.cache.fragments.matches_units(raw, g))
            {
                return Ok(session);
            }
            let selected = d.cache.fragments.select_mapped(
                d.parser,
                parser.buffer_length(),
                Some(compatible),
                &Source::Units(Cow::Borrowed(raw)),
                gaps.iter().map(|(g, l, r)| {
                    if let (Some((left, right)), [gap]) = (d.edges, d.gaps) {
                        // Range membership changes split a supplied interval.
                        // Keep the new cuts open, regardless of its outer flags.
                        let old_origin = d.cache.ranges[0].start;
                        let doc_start = old_origin + g.0.start;
                        let doc_end = old_origin + g.0.end;
                        (
                            g,
                            left || doc_start > gap.0.start.max(old_origin),
                            right || doc_end < gap.0.end.min(d.cache.ranges.last().unwrap().end),
                            true,
                        )
                    } else {
                        (g, *l, *r, false)
                    }
                }),
            );
            grafts.add_donor(selected, index);
        }
        session.grafts = grafts;
        Ok(session)
    }

    /// Winning record runs (donor index, old record IDs, new record start).
    #[doc(hidden)]
    pub fn take_record_copies(&mut self) -> Vec<SqlRecordCopy> {
        self.copies.as_mut().map(std::mem::take).unwrap_or_default()
    }
}

impl Parser {
    #[doc(hidden)]
    pub fn parse_sql_raw_fragments(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
        old: SqlRawFragments<'_>,
    ) -> Result<SqlRawTree, ParseError> {
        let donor = SqlRawDonor {
            parser: old.parser,
            cache: old.cache,
            gaps: old.gaps,
            edges: None,
        };
        let mut session = SqlRangeSession::raw(self, source, ranges, strict, &[donor], &|t, _| {
            // The legacy mask describes one donor node set, not the nested
            // row provenance of a mixed raw publication. Use with_donors for that.
            !old.cache.explicit && old.compatible_types.get(usize::from(t)) == Some(&true)
        })?;
        let (tree, _, _, _) = session
            .advance(usize::MAX, usize::MAX)?
            .expect("unlimited SQL parse");
        Ok(SqlRawTree {
            tree,
            shared_records: session
                .take_record_copies()
                .into_iter()
                .map(|(_, r, start)| start..start + r.len())
                .collect(),
        })
    }
}

fn same_grammar(a: &Parser, b: &Parser) -> bool {
    std::ptr::eq(a, b)
        || (a.names == b.names
            && a.top_rule == b.top_rule
            && a.eof == b.eof
            && a.max_term == b.max_term
            && a.precedence == b.precedence
            && a.dynamic_precedence == b.dynamic_precedence
            && a.tables.states() == b.tables.states()
            && a.tables.state_data() == b.tables.state_data()
            && a.tables.goto_data() == b.tables.goto_data()
            && a.tables.token_data() == b.tables.token_data())
}
