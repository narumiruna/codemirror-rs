use super::wrapped;
use crate::language::lezer::partial::{ParseInput, Partial};
use std::{
    ops::Range,
    sync::{Arc, Weak},
};

use codemirror_syntax::sql::{SqlFragments, SqlRangeFragments, SqlUnitSession};

use super::{SqlLanguage, SyntaxTree};
use crate::{language::lezer::ParseError, utf16::ChangeDesc};

/// An exact-unit SQL parser with a resumable position-round budget.
pub struct SqlUnitParseJob<'a> {
    session: Option<SqlUnitSession<'a>>,
    wrapped: Option<Partial<'a>>,
    wrapped_done: bool,
    language: &'a SqlLanguage,
    cutoff: usize,
    len: usize,
}

/// An immutable SQL parse publication. Only complete output supplies fragments.
#[derive(Debug)]
pub struct SqlUnitParseOutput {
    language: SqlLanguage,
    tree: Arc<SyntaxTree>,
    pub complete: bool,
    pub reused_subtrees: usize,
    fragments: SqlFragments,
}

impl SqlUnitParseOutput {
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

/// Complete ranged parse. Node offsets count from the first selected range.
#[derive(Debug)]
pub struct SqlRangeParseOutput {
    pub tree: Arc<SyntaxTree>,
    pub reused_subtrees: usize,
    language: SqlLanguage,
    source: Arc<[u16]>,
    published: Weak<SyntaxTree>,
    automatic: bool,
    origin: usize,
    fragments: SqlRangeFragments,
}

/// Checked fragment intervals from one published SQL tree.
pub struct SqlDonorSelection<'a> {
    donor: Donor<'a>,
    gaps: &'a [codemirror_syntax::sql::Gap],
    edges: Option<(bool, bool)>,
}
enum Donor<'a> {
    Sql(&'a SqlRangeParseOutput),
    Foreign {
        tree: &'a Arc<SyntaxTree>,
        units: &'a [u16],
        origin: usize,
    },
}
impl<'a> SqlDonorSelection<'a> {
    pub(super) fn sql(&self) -> Option<&'a SqlRangeParseOutput> {
        match self.donor {
            Donor::Sql(d) => Some(d),
            Donor::Foreign { .. } => None,
        }
    }
    /// Offer an unrelated native tree to configured wrappers. Without SQL
    /// parser receipts none of its records can be shifted by the SQL parser.
    pub fn foreign_interval(
        tree: &'a Arc<SyntaxTree>,
        units: &'a [u16],
        origin: usize,
        mapping: &'a codemirror_syntax::sql::Gap,
        open_start: bool,
        open_end: bool,
    ) -> Self {
        Self {
            donor: Donor::Foreign {
                tree,
                units,
                origin,
            },
            gaps: std::slice::from_ref(mapping),
            edges: Some((open_start, open_end)),
        }
    }
    /// Map unchanged gaps using the open edges of an edit.
    pub fn gaps(donor: &'a SqlRangeParseOutput, gaps: &'a [codemirror_syntax::sql::Gap]) -> Self {
        Self {
            donor: Donor::Sql(donor),
            gaps,
            edges: None,
        }
    }
    /// Select a fragment with explicit Lezer openStart and openEnd flags.
    /// Closed edges do not bypass source, range membership or lookahead checks.
    pub fn interval(
        donor: &'a SqlRangeParseOutput,
        mapping: &'a codemirror_syntax::sql::Gap,
        open_start: bool,
        open_end: bool,
    ) -> Self {
        Self {
            donor: Donor::Sql(donor),
            gaps: std::slice::from_ref(mapping),
            edges: Some((open_start, open_end)),
        }
    }
    pub(super) fn wrapper_fragments(
        &self,
        len: usize,
    ) -> Arc<[crate::language::lezer::partial::ParseFragment]> {
        let info = match self.donor {
            Donor::Sql(d) => (&d.tree, d.origin, d.source.len()),
            Donor::Foreign {
                tree,
                units,
                origin,
            } => (tree, origin, units.len()),
        };
        wrapped::fragment_edges(Some(info), self.gaps, len, self.edges)
    }
}

impl SqlRangeParseOutput {
    pub(super) fn new(
        language: &SqlLanguage,
        source: Arc<[u16]>,
        ranges: &[Range<usize>],
        tree: SyntaxTree,
        reused_subtrees: usize,
        mut fragments: SqlRangeFragments,
        automatic: bool,
    ) -> Self {
        fragments.bind_node_types(&language.row_keys());
        let tree = Arc::new(tree);
        Self {
            published: Arc::downgrade(&tree),
            tree,
            reused_subtrees,
            fragments,
            language: language.clone(),
            source,
            automatic,
            origin: ranges.first().map_or(0, |r| r.start),
        }
    }

    fn is_original_tree(&self) -> bool {
        self.published.ptr_eq(&Arc::downgrade(&self.tree))
    }
}

impl SqlLanguage {
    /// Parse a mounted selection after an edit to its containing document.
    /// The change description uses absolute positions; ranges may also change.
    /// Like an editor reconfiguration, a different language instance starts
    /// fresh. This is not raw injection of fragments from another parser.
    pub fn reparse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
        previous: Option<(&SqlRangeParseOutput, &ChangeDesc)>,
    ) -> Result<SqlRangeParseOutput, ParseError> {
        let empty = SqlRangeFragments::default();
        let mut gaps = Vec::new();
        let services = self.unit_services();
        let cache = if let Some((old, changes)) = previous
            && std::ptr::eq(services, old.language.unit_services())
            && old.automatic
            && old.is_original_tree()
            && old.source.len() == changes.length()
            && source.len() == changes.new_length()
        {
            gaps.extend(changes.gaps());
            &old.fragments
        } else {
            &empty
        };
        let (tree, reused_subtrees, fragments) = if !services.wrappers.is_empty() {
            self.wrapped_ranges(
                source,
                ranges,
                strict,
                previous.map(|(old, _)| wrapped::Previous {
                    cache,
                    gaps: &gaps,
                    tree: old.tree.clone(),
                    origin: old.origin,
                    doc_len: old.source.len(),
                }),
            )?
        } else {
            let (tree, reused_subtrees, fragments) = self.lf_parser().raw().parse_sql_ranges(
                source,
                ranges,
                self.strict_mode(strict),
                cache,
                &gaps,
            )?;
            (
                SyntaxTree::from_raw(tree).with_node_types(services.id, services.rows.clone()),
                reused_subtrees,
                fragments,
            )
        };
        Ok(SqlRangeParseOutput::new(
            self,
            source.into(),
            ranges,
            tree,
            reused_subtrees,
            fragments,
            true,
        ))
    }

    /// Parse with explicit unchanged intervals from one SQL publication.
    /// The selected records keep their node types and token decisions.
    pub fn parse_utf16_with_fragments(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
        old: &SqlRangeParseOutput,
        gaps: &[(Range<usize>, Range<usize>)],
    ) -> Result<SyntaxTree, ParseError> {
        self.parse_utf16_with_donors(
            source,
            ranges,
            strict,
            &[SqlDonorSelection::gaps(old, gaps)],
        )
        .map(|out| Arc::try_unwrap(out.tree).expect("new publication"))
    }

    /// Parse explicit selections from one or more complete SQL publications.
    /// Intervals use absolute UTF-16 offsets. Each donor's intervals must be
    /// ordered, and new intervals across donors must not overlap. A stale or
    /// invalid map selects nothing. The result can supply another explicit
    /// call, but never supplies automatic editor checkpoints.
    pub fn parse_utf16_with_donors(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
        donors: &[SqlDonorSelection<'_>],
    ) -> Result<SqlRangeParseOutput, ParseError> {
        self.parse_with_shared_donors(source.into(), ranges, strict, donors, None)
    }

    pub(in crate::language) fn parse_with_shared_donors(
        &self,
        source: Arc<[u16]>,
        ranges: &[Range<usize>],
        strict: bool,
        donors: &[SqlDonorSelection<'_>],
        stop: Option<usize>,
    ) -> Result<SqlRangeParseOutput, ParseError> {
        let mut parse = self.start_donor_parse(&source, ranges, strict, donors, stop)?;
        let (tree, _, (count, fragments)) =
            crate::language::lezer::partial::finish(&mut *parse, source.len())?.take();
        drop(parse);
        Ok(SqlRangeParseOutput::new(
            self, source, ranges, tree, count, fragments, false,
        ))
    }

    pub(super) fn start_donor_parse<'a>(
        &'a self,
        source: &'a [u16],
        ranges: &[Range<usize>],
        strict: bool,
        donors: &[SqlDonorSelection<'_>],
        stop: Option<usize>,
    ) -> Result<Partial<'a>, ParseError> {
        let mut targets = Vec::new();
        let valid = donors.iter().all(|s| {
            let (valid_tree, units) = match s.donor {
                Donor::Sql(d) => (d.is_original_tree(), d.source.as_ref()),
                Donor::Foreign {
                    tree,
                    units,
                    origin,
                } => (
                    origin
                        .checked_add(tree.root().range().end)
                        .is_some_and(|end| end <= units.len()),
                    units,
                ),
            };
            let gaps = s.gaps;
            let mut ends = (0, 0);
            valid_tree
                && gaps.iter().all(|(a, b)| {
                    let valid = !a.is_empty()
                        && a.start >= ends.0
                        && b.start >= ends.1
                        && units
                            .get(a.clone())
                            .is_some_and(|s| Some(s) == source.get(b.clone()));
                    ends = (a.end, b.end);
                    targets.push(b);
                    valid
                })
        });
        targets.sort_by_key(|r| r.start);
        let donors = if valid && targets.windows(2).all(|p| p[0].end <= p[1].start) {
            donors
        } else {
            &[]
        };
        let raw = donors
            .iter()
            .filter_map(|s| {
                let d = s.sql()?;
                Some(codemirror_syntax::sql::SqlRawDonor {
                    parser: d.language.lf_parser().raw(),
                    cache: &d.fragments,
                    gaps: s.gaps,
                    edges: s.edges,
                })
            })
            .collect::<Vec<_>>();
        let session = codemirror_syntax::sql::SqlRangeSession::with_donors(
            self.lf_parser().raw(),
            source,
            ranges,
            self.strict_mode(strict),
            &raw,
            &self.row_keys(),
        )?;
        let mut parse = self.start_raw_ranges(source, ranges, session, donors);
        if let Some(pos) = stop.filter(|&pos| parse.stopped_at().is_none_or(|old| pos < old)) {
            parse.stop_at(pos);
        }
        Ok(parse)
    }

    fn row_keys(&self) -> Vec<usize> {
        self.node_types().map(|t| t.id().key()).collect()
    }

    /// Start a job, optionally over the unchanged gaps of a previous publication.
    /// Different dialects or configured rows cannot exchange fragment evidence.
    pub fn utf16_parse_job(
        &self,
        source: Vec<u16>,
        strict: bool,
        previous: Option<(&SqlUnitParseOutput, &ChangeDesc)>,
    ) -> SqlUnitParseJob<'_> {
        let mut gaps = Vec::new();
        let empty = SqlFragments::default();
        let cache = if let Some((old, changes)) = previous
            && old.complete
            && std::ptr::eq(self.unit_services(), old.language.unit_services())
            && changes.new_length() == source.len()
            && changes.length() == old.tree.root().range().end
        {
            gaps.extend(changes.gaps());
            &old.fragments
        } else {
            &empty
        };
        let len = source.len();
        let services = self.unit_services();
        let ctx = (!services.wrappers.is_empty()).then(|| ParseInput {
            units: source.clone().into(),
            ranges: std::iter::once(0..len).collect(),
            fragments: wrapped::fragments(
                previous.map(|(old, c)| (&old.tree, 0, c.length())),
                &gaps,
                len,
            ),
        });
        let session = SqlUnitSession::new(
            self.lf_parser().raw(),
            source,
            self.strict_mode(strict),
            cache,
            &gaps,
        );
        let (session, wrapped) = if let Some(ctx) = ctx {
            (None, Some(wrapped::unit(self, session, ctx)))
        } else {
            (Some(session), None)
        };
        SqlUnitParseJob {
            session,
            wrapped,
            wrapped_done: false,
            language: self,
            cutoff: 0,
            len,
        }
    }
}

impl SqlUnitParseJob<'_> {
    /// Run at most `rounds` position rounds, staging a reached cutoff without
    /// closing the live parse. Clamped cutoffs must not decrease.
    pub fn advance(
        &mut self,
        upto: usize,
        rounds: usize,
    ) -> Result<Option<SqlUnitParseOutput>, ParseError> {
        let cutoff = upto.min(self.len);
        assert!(cutoff >= self.cutoff, "cannot lower SQL parse cutoff");
        self.cutoff = cutoff;
        let services = self.language.unit_services();
        if self.wrapped_done {
            return Ok(None);
        }
        if let Some(parse) = self.wrapped.as_mut() {
            let limit = self.len.saturating_mul(8).saturating_add(4096);
            for _ in 0..rounds.min(limit) {
                if let Some(out) = parse.advance(cutoff, 1)? {
                    let (tree, complete, (reused_subtrees, fragments)) = out.take();
                    self.wrapped_done = complete;
                    return Ok(Some(SqlUnitParseOutput {
                        tree: Arc::new(tree),
                        complete,
                        reused_subtrees,
                        fragments,
                        language: self.language.clone(),
                    }));
                }
            }
            if rounds > limit {
                return Err(ParseError::LimitExceeded {
                    offset: parse.parsed_pos(),
                });
            }
            return Ok(None);
        }
        Ok(self
            .session
            .as_mut()
            .unwrap()
            .advance(cutoff, rounds)?
            .map(|(out, complete)| SqlUnitParseOutput {
                tree: Arc::new(
                    SyntaxTree::from_raw(out.tree)
                        .with_node_types(services.id, services.rows.clone()),
                ),
                fragments: out.fragments,
                reused_subtrees: out.reused,
                complete,
                language: self.language.clone(),
            }))
    }
}
