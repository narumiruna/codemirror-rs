use super::{SqlLanguage, SyntaxTree};
use crate::language::lezer::{
    ParseError,
    partial::{self, ParseFragment, ParseInput, Partial, PartialParse, PartialTree},
};
use codemirror_syntax::sql::{Gap, SqlRangeFragments, SqlRangeSession, SqlUnitSession};
use std::{ops::Range, sync::Arc};

#[derive(Debug)]
pub(in crate::language::sql) struct ByteSeed {
    tree: Arc<SyntaxTree>,
    fragments: SqlRangeFragments,
    ends: Vec<usize>,
    language: SqlLanguage,
}

impl SqlLanguage {
    pub(in crate::language::sql) fn wrapped_bytes(
        &self,
        source: &str,
        prior: Option<&ByteSeed>,
        gaps: &[Gap],
    ) -> Result<(codemirror_syntax::sql::SqlOutput, ByteSeed), ParseError> {
        let units = source.encode_utf16().collect::<Vec<_>>();
        let mut ends = vec![0];
        for (p, c) in source.char_indices() {
            ends.extend(std::iter::repeat_n(p + c.len_utf8(), c.len_utf16()));
        }
        let idx = |map: &[usize], n: usize| map.partition_point(|p| *p <= n).saturating_sub(1);
        let seed =
            prior.filter(|old| std::ptr::eq(old.language.unit_services(), self.unit_services()));
        let gaps = seed
            .into_iter()
            .flat_map(|old| {
                gaps.iter().map(|(a, b)| {
                    (
                        idx(&old.ends, a.start)..idx(&old.ends, a.end),
                        idx(&ends, b.start)..idx(&ends, b.end),
                    )
                })
            })
            .collect::<Vec<_>>();
        let prev = seed.map(|old| Previous {
            cache: &old.fragments,
            gaps: &gaps,
            tree: old.tree.clone(),
            origin: 0,
            doc_len: old.ends.len() - 1,
        });
        // The byte end occurs twice for a supplementary scalar. Its first
        // occurrence is not a byte position for the corresponding unit offset.
        let boundary = |i: usize| {
            let end = *ends.get(i)?;
            (ends.get(i + 1) != Some(&end)).then_some(end)
        };
        let invalid = ParseError::InvalidInputRange {
            offset: 0,
            end: source.len(),
        };
        let (tree, reused, fragments) =
            self.wrapped_ranges(&units, std::slice::from_ref(&(0..units.len())), false, prev)
                .map_err(|e| {
                    if let ParseError::InvalidInputRange { offset, end } = e {
                        return boundary(offset).zip(boundary(end)).map_or(
                            invalid,
                            |(offset, end)| ParseError::InvalidInputRange { offset, end },
                        );
                    }
                    let mut start = None;
                    let mapped = e.map_offset(|i| {
                        start = boundary(i);
                        start.unwrap_or(0)
                    });
                    start.map_or(invalid, |_| mapped)
                })?;
        let bytes = tree
            .raw()
            .sql_wrapped_bytes(self.lf_parser().raw(), boundary)
            .ok_or(invalid)?;
        Ok((
            codemirror_syntax::sql::SqlOutput {
                tree: bytes,
                fragments: Default::default(),
                reused,
            },
            ByteSeed {
                tree: Arc::new(tree),
                fragments,
                ends,
                language: self.clone(),
            },
        ))
    }
}

pub(super) struct Previous<'a> {
    pub cache: &'a SqlRangeFragments,
    pub gaps: &'a [Gap],
    pub tree: Arc<SyntaxTree>,
    pub origin: usize,
    pub doc_len: usize,
}

enum Engine<'a> {
    Unit(SqlUnitSession<'a>),
    Ranges(SqlRangeSession<'a, 'a>),
}
struct Inner<'a> {
    language: &'a SqlLanguage,
    engine: Engine<'a>,
    donors: Vec<Arc<SyntaxTree>>,
    stop: Option<usize>,
    len: usize,
    done: bool,
    started: bool,
}
impl PartialParse for Inner<'_> {
    fn advance(&mut self, upto: usize, rounds: usize) -> Result<Option<PartialTree>, ParseError> {
        if self.done {
            return Ok(None);
        }
        self.started = true;
        let cutoff = self.stop.map_or(upto, |n| n.min(upto));
        let stopping = self.stop == Some(cutoff);
        // A hard stop closes on the advance *after* the crossing token.
        // Expose the intervening frontier to wrappers and timed workers.
        let cutoff = if rounds == 1 && stopping && self.parsed_pos() <= cutoff {
            usize::MAX
        } else {
            cutoff
        };
        let services = self.language.unit_services();
        let typed = |t| SyntaxTree::from_raw(t).with_node_types(services.id, services.rows.clone());
        let out = match &mut self.engine {
            Engine::Unit(s) => s.advance(cutoff, rounds)?.map(|(out, complete)| {
                PartialTree::record(
                    typed(out.tree),
                    complete || stopping,
                    (out.reused, out.fragments),
                )
            }),
            Engine::Ranges(s) => s
                .advance(cutoff, rounds)?
                .map(|(tree, complete, n, cache)| {
                    let mut tree = typed(tree);
                    for (i, old, start) in s.take_record_copies() {
                        tree.copy_fragment_rows(&self.donors[i], old, start);
                    }
                    PartialTree::record(tree, complete || stopping, (n, cache))
                }),
        };
        self.done = out.as_ref().is_some_and(|o| o.is_complete());
        Ok(out)
    }
    fn parsed_pos(&self) -> usize {
        if !self.started {
            return 0;
        }
        match &self.engine {
            Engine::Unit(s) => s.position().unwrap_or(self.len),
            Engine::Ranges(s) => s.position(),
        }
    }
    fn stopped_at(&self) -> Option<usize> {
        self.stop
    }
    fn stop_at(&mut self, pos: usize) {
        assert!(
            self.stop.is_none_or(|n| n >= pos),
            "cannot move stoppedAt forward"
        );
        self.stop = Some(pos);
    }
}
pub(super) fn fragments(
    prior: Option<(&Arc<SyntaxTree>, usize, usize)>,
    gaps: &[Gap],
    len: usize,
) -> Arc<[ParseFragment]> {
    fragment_edges(prior, gaps, len, None)
}

pub(super) fn fragment_edges(
    prior: Option<(&Arc<SyntaxTree>, usize, usize)>,
    gaps: &[Gap],
    len: usize,
    edges: Option<(bool, bool)>,
) -> Arc<[ParseFragment]> {
    prior
        .into_iter()
        .flat_map(|(tree, origin, old_len)| {
            gaps.iter().filter_map(move |(old, new)| {
                let (open_start, open_end) = edges.unwrap_or((
                    old.start > 0 || new.start > 0,
                    old.end < old_len || new.end < len,
                ));
                let a = old.start.max(origin);
                let b = old.end.min(origin + tree.root().range().end);
                if a >= b || (edges.is_none() && open_end && old.len() < 128) {
                    return None;
                }
                Some(ParseFragment {
                    tree: tree.clone(),
                    old: a..b,
                    new: new.start + (a - old.start)..new.start + (b - old.start),
                    offset: old.start as isize - new.start as isize - origin as isize,
                    open_start,
                    open_end,
                })
            })
        })
        .collect()
}
pub(super) fn unit<'a>(
    language: &'a SqlLanguage,
    session: SqlUnitSession<'a>,
    input: ParseInput,
) -> Partial<'a> {
    let inner = Inner {
        language,
        engine: Engine::Unit(session),
        donors: Vec::new(),
        stop: None,
        len: input.units.len(),
        done: false,
        started: false,
    };
    partial::compose(Box::new(inner), input, &language.unit_services().wrappers)
}
impl SqlLanguage {
    pub(super) fn wrapped_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
        previous: Option<Previous<'_>>,
    ) -> Result<(SyntaxTree, usize, SqlRangeFragments), ParseError> {
        let empty = SqlRangeFragments::default();
        let (cache, gaps) = previous
            .as_ref()
            .map_or((&empty, &[][..]), |p| (p.cache, p.gaps));
        let session = SqlRangeSession::new(
            self.lf_parser().raw(),
            source,
            ranges,
            self.strict_mode(strict),
            cache,
            gaps,
        )?;
        let input = ParseInput {
            units: source.into(),
            ranges: ranges.into(),
            fragments: fragments(
                previous.as_ref().map(|p| (&p.tree, p.origin, p.doc_len)),
                gaps,
                source.len(),
            ),
        };
        let mut parse = self.start_ranges(session, Vec::new(), Some(input), source.len());
        let (tree, _, (n, cache)) = partial::finish(&mut *parse, source.len())?.take();
        Ok((tree, n, cache))
    }

    pub(super) fn start_raw_ranges<'a>(
        &'a self,
        source: &'a [u16],
        ranges: &[Range<usize>],
        session: SqlRangeSession<'a, 'a>,
        selections: &[super::SqlDonorSelection<'_>],
    ) -> Partial<'a> {
        let input = self.has_wrappers().then(|| {
            let mut fragments = Vec::new();
            for s in selections {
                fragments.extend(s.wrapper_fragments(source.len()).iter().cloned());
            }
            fragments.sort_by_key(|f| f.new.start);
            ParseInput {
                units: source.into(),
                ranges: ranges.into(),
                fragments: fragments.into(),
            }
        });
        let donors = selections
            .iter()
            .filter_map(|s| s.sql().map(|d| d.tree.clone()))
            .collect();
        self.start_ranges(session, donors, input, source.len())
    }

    fn start_ranges<'a>(
        &'a self,
        session: SqlRangeSession<'a, 'a>,
        donors: Vec<Arc<SyntaxTree>>,
        input: Option<ParseInput>,
        len: usize,
    ) -> Partial<'a> {
        let inner: Partial<'_> = Box::new(Inner {
            language: self,
            engine: Engine::Ranges(session),
            donors,
            stop: None,
            len,
            done: false,
            started: false,
        });
        match input {
            Some(input) => partial::compose(inner, input, &self.unit_services().wrappers),
            None => inner,
        }
    }
}
