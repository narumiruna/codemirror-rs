//! Complete and stepped parses for the bundled SQL LR grammar.
use std::{borrow::Cow, ops::Range};

mod ranges;
mod raw;
pub use ranges::SqlRangeSession;
pub use raw::{SqlRawDonor, SqlRawFragments, SqlRawTree};
pub type SqlRecordCopy = (usize, Range<usize>, usize);

use super::{Branch, Glr, GlrMode, ParseError, Parser, Source, SyntaxTree, Work};
pub use crate::tree::sql::{Gap, SqlFragments};
use crate::{TreeFragment, tree::sql::Grafts};

pub struct SqlOutput {
    pub tree: SyntaxTree,
    pub fragments: SqlFragments,
    pub reused: usize,
}

fn publish(
    tree: SyntaxTree,
    source: Option<Source<'_>>,
    grafts: &Grafts,
    buffer_length: usize,
) -> SqlOutput {
    finish_publication(tree, source, grafts, buffer_length, |_, _, _| {})
}

fn finish_publication(
    mut tree: SyntaxTree,
    source: Option<Source<'_>>,
    grafts: &Grafts,
    buffer_length: usize,
    shared: impl FnMut(usize, Range<usize>, usize),
) -> SqlOutput {
    let mut publication = grafts.publish(&mut tree, shared);
    let fragments = source.map_or_else(SqlFragments::default, |input| {
        SqlFragments::capture(&mut tree, input, grafts, &mut publication, buffer_length)
    });
    let reused = publication.reused;
    if reused != 0 {
        // Its layout used private proxies, not the expanded arena IDs.
        tree.discard_cold_layout();
    }
    SqlOutput {
        tree,
        fragments,
        reused,
    }
}

pub(super) fn use_node(
    parser: &Parser,
    grafts: &mut Grafts,
    recovery: &mut super::Recovery<'_, '_>,
    branch: &mut Branch,
    work: &Work,
    recover: bool,
    tape: &mut Option<super::cold_tape::Tape<'_>>,
) -> Result<bool, ParseError> {
    let tree = &mut *recovery.tree;
    let stack = &mut branch.stack;
    if !grafts.eligible() {
        return Ok(false);
    }
    let tracker_hash = parser
        .context_tracker
        .as_ref()
        .filter(|t| !t.token_cache_ignores_context)
        .and_then(|t| t.cold_hash.as_ref());
    let hash = tracker_hash.zip(stack.context.as_ref()).map(|(f, c)| f(c));
    let mut goto = |term| parser.strict_goto(stack.state(), term, stack.pos, work);
    let mut start = stack.reduce_pos;
    let mut selected = None;
    if start < stack.pos && tree.sql_repeat_after_skip(&stack.roots, start) {
        selected = grafts.take(start, recover, hash, true, stack.pos, &mut goto)?;
    }
    if selected.is_none() {
        start = stack.pos;
        selected = grafts.take(start, recover, hash, false, start, goto)?;
    }
    let Some((exit, term, end)) = selected else {
        return Ok(false);
    };
    let physical = if tape.is_some() || recover {
        grafts.receipt(start, term, end - start)
    } else {
        None
    };
    if let Some(current) = tape.as_mut() {
        let keep = if !current.has_history()
            && let Some(receipt) = &physical
        {
            current
                .record(work, |t, w| t.sql_group(start, receipt.records(), w))?
                .is_some()
        } else {
            false
        };
        if !keep {
            *tape = None;
        }
    }
    stack.push(exit, start);
    tree.sql_fragment(&mut stack.roots, term, start..end, physical);
    stack.pos = end;
    stack.reduce_pos = end;
    if let Some(tracker) = &parser.context_tracker {
        stack.update_context(
            parser,
            tracker.reuse.as_deref(),
            term,
            start,
            work,
            recovery.tokens,
        )?;
        if let Some(tape) = tape.as_mut()
            && let Some(f) = tracker_hash
        {
            let after = f(stack.context.as_ref().expect("tracked SQL stack"));
            if Some(after) != hash {
                tape.record(work, |t, w| t.change_hash(end, end, after, false, w))?;
            }
        }
    }
    branch.records += 1;
    branch.idle = parser.progress_budget(stack.frames.len());
    Ok(true)
}

impl Parser {
    pub(in crate::parse) fn sql_glr_layout(
        &self,
        source: &str,
        mode: GlrMode,
    ) -> Result<SyntaxTree, ParseError> {
        let mut parse = Glr::with_source(self, Source::Bytes(Cow::Borrowed(source)), mode);
        parse.enable_sql_bytes();
        parse.drive_with_layout(true)
    }

    /// Parse selected UTF-16 ranges. `gaps` are unchanged intervals in the
    /// old and new documents. Validate their membership before using records.
    #[doc(hidden)]
    pub fn parse_sql_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
        cache: &SqlRangeFragments,
        gaps: &[Gap],
    ) -> Result<(SyntaxTree, usize, SqlRangeFragments), ParseError> {
        let (tree, _, reused, fragments) =
            SqlRangeSession::new(self, source, ranges, strict, cache, gaps)?
                .advance(usize::MAX, usize::MAX)?
                .expect("unlimited ranges parse");
        Ok((tree, reused, fragments))
    }

    /// Parse one byte SQL document. Only this grammar has the terminal and
    /// reduction contracts used by the fragment selector.
    #[doc(hidden)]
    pub fn parse_sql_bytes(
        &self,
        source: &str,
        previous: Option<(&SyntaxTree, &SqlFragments)>,
        gaps: &[Gap],
    ) -> Result<(SqlOutput, Option<ParseError>), ParseError> {
        let input = Source::Bytes(Cow::Borrowed(source));
        let empty = SqlFragments::default();
        let cache = previous.map_or(&empty, |(_, cache)| cache);
        let mut grafts = cache.select(self, &input, gaps);
        // Keep the byte API's deterministic checkpoint contract when only
        // a prefix can help. Use physical SQL grafts for interior/suffix work.
        let checkpoint_prefix = previous.is_some_and(|(t, _)| t.checkpoint_history().is_some())
            && grafts.prefix_only(gaps);
        let cap = self.buffer_length();
        let run = |mode, grafts: &mut Grafts| {
            let mut parse = Glr::with_source(self, input.borrow(), mode);
            parse.enable_sql_bytes();
            loop {
                if let Some(roots) = parse.round_with_sql(Some(grafts))? {
                    return parse.finish_with_layout(roots, true).map(|(tree, _)| tree);
                }
            }
        };
        let (tree, error) = if grafts.eligible() && !checkpoint_prefix {
            match run(GlrMode::Strict, &mut grafts) {
                Ok(tree) => (tree, None),
                Err(error) => {
                    grafts = cache.select(self, &input, gaps);
                    (
                        run(GlrMode::Recovering, &mut grafts).map_err(|_| error)?,
                        Some(error),
                    )
                }
            }
        } else {
            let mut history = Vec::new();
            if let Some((tree, _)) = previous {
                history.extend(gaps.iter().map(|(old, new)| TreeFragment {
                    tree,
                    old_range: old.clone(),
                    new_range: new.clone(),
                }));
            }
            match self.incremental_glr_layout(source, &history, true) {
                Ok((tree, error)) if checkpoint_prefix || tree.reuse_stats().resumed_at != 0 => {
                    // The strict checkpoint owns an LR-stack prefix, not a
                    // Lezer TreeBuffer. Never publish its flat arena in place
                    // of a physical tree. Keep this proof for the next edit.
                    let mode = if error.is_none() {
                        GlrMode::Strict
                    } else {
                        GlrMode::Recovering
                    };
                    match run(mode, &mut grafts) {
                        Ok(physical) => (physical.with_prefix_seed(tree.take_sql_prefix()), error),
                        Err(_) => (tree, error),
                    }
                }
                Ok(parsed) => parsed,
                Err(error @ ParseError::UnexpectedToken { .. }) => return Err(error),
                Err(error) => (
                    self.parse_recovering(source).map_err(|_| error)?,
                    Some(error),
                ),
            }
        };
        Ok((publish(tree, Some(input), &grafts, cap), error))
    }
}

/// Fragment evidence includes the prior selection in document coordinates.
#[derive(Debug, Default)]
pub struct SqlRangeFragments {
    fragments: SqlFragments,
    ranges: Vec<Range<usize>>,
    doc_len: usize,
    explicit: bool,
}

impl SqlRangeFragments {
    /// Bind fresh SQL reductions to their configured node types. Inherited
    /// physical reductions keep the types from their original publication.
    #[doc(hidden)]
    pub fn bind_node_types(&mut self, rows: &[usize]) {
        self.fragments.bind_types(rows);
    }
}

fn range_gaps(
    cache: &SqlRangeFragments,
    new: &[Range<usize>],
    gaps: &[Gap],
    doc_len: usize,
) -> Vec<(Gap, bool, bool)> {
    let old = &cache.ranges;
    let (Some(a), Some(b), Some(z), Some(y)) = (old.first(), new.first(), old.last(), new.last())
    else {
        return vec![];
    };
    let mut out = Vec::new();
    let (mut old_end, mut new_end) = (0, 0);
    for (left, right) in gaps {
        if left.len() != right.len() || left.start < old_end || right.start < new_end {
            continue;
        }
        (old_end, new_end) = (left.end, right.end);
        // applyChanges can open a moved fragment even when its whole
        // mounted selection still fits in a single document gap.
        let left_change = left.start > 0 || right.start > 0;
        let right_change = left.end < cache.doc_len || right.end < doc_len;
        let cut =
            left.start >= a.start || right_change && left.end <= z.end || left.start != right.start;
        let mut pos = a
            .start
            .saturating_sub(left.start)
            .max(b.start.saturating_sub(right.start));
        let stop = left
            .len()
            .min(z.end.saturating_sub(left.start))
            .min(y.end.saturating_sub(right.start));
        let mut start = None;
        while pos < stop {
            let segment = |ranges: &[Range<usize>], at| {
                let r = &ranges[ranges.partition_point(|r| r.end <= at)];
                if r.start > at {
                    (false, r.start - at)
                } else {
                    (true, r.end - at)
                }
            };
            let (was, x) = segment(old, left.start + pos);
            let (now, y) = segment(new, right.start + pos);
            let end = stop.min(pos + x.min(y));
            if was == now {
                start.get_or_insert(pos);
            }
            if (was != now || end == stop)
                && let Some(lo) = start.take()
            {
                let hi = if was == now { end } else { pos };
                out.push((
                    (
                        left.start + lo - a.start..left.start + hi - a.start,
                        right.start + lo - b.start..right.start + hi - b.start,
                    ),
                    cut && left_change,
                    cut && right_change,
                ));
            }
            pos = end;
        }
    }
    out
}

/// A SQL frontier borrows only the immutable dialect parser. It owns its
/// input and immutable fragment blocks, not the previous editor snapshot.
pub struct SqlUnitSession<'a> {
    live: Option<Glr<'a, 'static>>,
    grafts: Grafts,
}

impl<'a> SqlUnitSession<'a> {
    pub fn new(
        parser: &'a Parser,
        source: Vec<u16>,
        strict: bool,
        cache: &SqlFragments,
        gaps: &[Gap],
    ) -> Self {
        let input = Source::Units(Cow::Owned(source));
        let grafts = cache.select(parser, &input, gaps);
        let mut parse = Glr::with_source(parser, input, parser.lr_unit_mode(strict));
        parse.enable_retained_layout();
        Self {
            live: Some(parse),
            grafts,
        }
    }

    pub fn position(&self) -> Option<usize> {
        self.live.as_ref().map(|p| p.cursor.byte)
    }

    pub fn advance(
        &mut self,
        cutoff: usize,
        rounds: usize,
    ) -> Result<Option<(SqlOutput, bool)>, ParseError> {
        let Some(parse) = self.live.as_mut() else {
            return Ok(None);
        };
        for used in 0..=rounds {
            if parse.cursor.byte > cutoff {
                let (tree, _) = parse.stage_sql()?;
                return Ok(Some((
                    publish(tree, None, &self.grafts, parse.parser.buffer_length()),
                    false,
                )));
            }
            if used == rounds {
                break;
            }
            match parse.round_with_sql(Some(&mut self.grafts)) {
                Ok(None) => (),
                Ok(Some(roots)) => {
                    let parse = self.live.take().unwrap();
                    let Source::Units(source) = parse.tokens.input_source() else {
                        unreachable!()
                    };
                    let cap = parse.parser.buffer_length();
                    let input =
                        (source.len() > cap).then(|| Source::Units(Cow::Owned(source.to_vec())));
                    let (tree, _) = parse.finish_with_layout(roots, true)?;
                    return Ok(Some((publish(tree, input, &self.grafts, cap), true)));
                }
                Err(error) => {
                    self.live = None;
                    return Err(error);
                }
            }
        }
        Ok(None)
    }
}
