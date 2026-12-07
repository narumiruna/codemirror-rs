use crate::{ParseError, Parser, SyntaxTree, parse::Work};
use std::{collections::VecDeque, ops::Range, sync::Arc};

mod mixed;
use super::{Sources, UnitView};
pub use mixed::PhysicalFragments;

/// Find a donor start whose preceding selected units are unchanged.
fn safe_start(
    input: &UnitView<'_>,
    source: &super::Provenance,
    range: Range<usize>,
    new: usize,
    dependency: crate::grammar::FragmentLookbehind,
) -> Option<usize> {
    if range.is_empty() {
        return None;
    }
    if input.matches_lookbehind(source, range.start, new, dependency) {
        return Some(range.start);
    }
    if dependency != crate::grammar::FragmentLookbehind::Line {
        return None;
    }
    // Only the leading line depends on input outside the verified gap.
    // Donor capture stores zero units at excluded positions.
    let from = range.start + source.input[range.clone()].iter().position(|&u| u == 10)? + 1;
    (from < range.end).then_some(from)
}

struct Gap {
    from: usize,
    to: usize,
    end: usize,
    shift: isize,
    index: usize,
    slot: usize,
}

pub(crate) struct Hit {
    pub(crate) id: usize,
    pub(crate) shift: isize,
    pub(crate) state: u16,
    pub(crate) term: u16,
    pub(crate) span: Range<usize>,
}

pub(crate) struct Cursor {
    pub(crate) cache: Arc<Sources>,
    pub(crate) allow_recovered: bool,
    pub(crate) node_types: Option<Arc<super::PhysicalRows>>,
    gaps: VecDeque<Gap>,
    // Keep the verified extent even after take() consumes a donor.
    pub(crate) verified_end: usize,
    next_start: usize,
    last_repeat: Option<(usize, usize, isize)>,
}
impl Cursor {
    pub(crate) fn mapped<'a>(
        parser: &Parser,
        input: &UnitView<'_>,
        gaps: impl Iterator<Item = (&'a SyntaxTree, Range<usize>, Range<usize>)>,
    ) -> Option<Self> {
        Self::mapped_with_edges(parser, input, gaps, [false; 2])
    }

    pub(crate) fn mapped_with_edges<'a>(
        parser: &Parser,
        input: &UnitView<'_>,
        gaps: impl Iterator<Item = (&'a SyntaxTree, Range<usize>, Range<usize>)>,
        open_edges: [bool; 2],
    ) -> Option<Self> {
        let mut new_end = 0;
        let fragments = gaps.filter_map(|(tree, old, new)| {
            let cache = tree.wast.as_ref()?;
            let source = &cache.source;
            if old.is_empty()
                || new.is_empty()
                || old.len() != new.len()
                || new.start < new_end
                || new.end > input.units.len()
                || old.end > source.doc_len
            {
                return None;
            }
            new_end = new.end;
            let right = old.end < source.doc_len || new.end < input.units.len();
            if right && old.len() < 128 {
                return None;
            }
            let end = old.end.min(source.input.len());
            if end <= old.start {
                return None;
            }
            Some(mixed::Fragment {
                range: new.start..new.start + (end - old.start),
                offset: old.start as isize - new.start as isize,
                open_start: open_edges[0] || old.start > 0 || new.start > 0,
                open_end: open_edges[1] || right || !source.complete,
                cache: cache.clone(),
            })
        });
        Self::select(parser, input, fragments)
    }

    /// The host already cut its outer fragments and compared overlay ranges.
    /// Do not apply the minimum gap length a second time inside the mount.
    pub(crate) fn mounted<'a>(
        parser: &Parser,
        input: &UnitView<'_>,
        gaps: impl Iterator<Item = (crate::TreeFragment<'a>, [bool; 2])>,
    ) -> Option<Self> {
        Self::select(
            parser,
            input,
            gaps.filter_map(|(gap, open)| {
                let cache = gap.tree.wast.as_ref()?;
                if gap.old_range.is_empty()
                    || gap.new_range.is_empty()
                    || gap.old_range.len() != gap.new_range.len()
                    || gap.old_range.end > cache.source.input.len()
                {
                    return None;
                }
                Some(mixed::Fragment {
                    offset: gap.old_range.start as isize - gap.new_range.start as isize,
                    range: gap.new_range,
                    open_start: open[0],
                    open_end: open[1] || !cache.source.complete,
                    cache: cache.clone(),
                })
            }),
        )
    }

    pub(crate) fn composed(
        parser: &Parser,
        input: &UnitView<'_>,
        set: &PhysicalFragments,
    ) -> Option<Self> {
        Self::select(parser, input, set.for_input(input.units.len())?.cloned())
    }

    fn select(
        parser: &Parser,
        input: &UnitView<'_>,
        fragments: impl Iterator<Item = mixed::Fragment>,
    ) -> Option<Self> {
        if input.units.len() <= parser.buffer_length().saturating_mul(4) {
            return None;
        }
        let mut gaps = VecDeque::new();
        let mut verified_end = 0;
        // WAST can retain its live prefix if no candidate can be shifted.
        let mut can_reuse = !parser.is_wast_physical();
        let mut sources = Sources::default();
        let mut ids = std::collections::HashMap::new();
        for f in fragments {
            let c = &f.cache;
            let source = &c.source;
            if !Arc::ptr_eq(&source.names, &parser.names) || f.range.end > input.units.len() {
                continue;
            }
            let start = f.range.start.checked_add_signed(f.offset)?;
            let end = f.range.end.checked_add_signed(f.offset)?;
            if !input.matches(source, start..end, f.range.clone()) {
                continue;
            }
            let from = if f.open_start {
                let Some(leaf) = source
                    .leaves
                    .get(source.leaves.partition_point(|l| l.start <= start))
                else {
                    continue;
                };
                (start + 25).max(leaf.start + 1)
            } else {
                start
            };
            let to = if f.open_end {
                let Some(i) = source
                    .leaves
                    .partition_point(|l| l.end < end)
                    .checked_sub(1)
                else {
                    continue;
                };
                end.saturating_sub(25).min(source.leaves[i].end - 1)
            } else {
                end
            };
            let Some(from) = safe_start(
                input,
                source,
                from..to,
                f.range.start + (from - start),
                parser.fragment_lookbehind,
            ) else {
                continue;
            };
            let index = c.entries.partition_point(|e| e.start < from).max(1);
            // A short stage may contain just a buffer and a final crossing
            // token. Neither can be shifted. Do not discard a live prefix
            // for a cursor with no possible hit. Keep all gaps when *any*
            // can contribute, since cursor order matters for overlapping trees.
            can_reuse = can_reuse
                || c.entries.get(index..).is_some_and(|entries| {
                    entries.iter().take_while(|e| e.start < to).any(|e| {
                        e.term().is_some()
                            && e.end() > e.start
                            && e.end() <= to
                            && e.lookahead_fits(end)
                    })
                });
            let slot = *ids
                .entry(Arc::as_ptr(c))
                .or_insert_with(|| sources.push(c.clone()));
            let shift = -f.offset;
            verified_end = verified_end.max(f.range.end);
            gaps.push_back(Gap {
                from: from.wrapping_add_signed(shift),
                to: to.wrapping_add_signed(shift),
                end,
                slot,
                index,
                shift,
            });
        }
        (can_reuse && !gaps.is_empty()).then(|| Self {
            cache: Arc::new(sources),
            verified_end,
            gaps,
            allow_recovered: false,
            node_types: None,
            next_start: 0,
            last_repeat: None,
        })
    }
    pub(crate) fn take(
        &mut self,
        pos: usize,
        after_skip: Option<usize>,
        work: &Work,
        mut goto: impl FnMut(u16, i64) -> Result<Option<u16>, ParseError>,
    ) -> Result<Option<Hit>, ParseError> {
        if let Some((at, id, shift)) = self.last_repeat
            && after_skip == Some(at)
            && let Some(result) = self.accept(id, shift, pos, true, work, &mut goto)?
        {
            return Ok(Some(result));
        }
        // FragmentCursor waits for the next physical child even if the
        // preceding safe edge is earlier. Overlapping fragments make this
        // order observable after another edit.
        if pos < self.next_start {
            return Ok(None);
        }
        while self.gaps.front().is_some_and(|g| pos >= g.to) {
            self.gaps.pop_front();
            self.last_repeat = None;
            self.next_start = 0;
        }
        let Some(g) = self.gaps.front_mut() else {
            return Ok(None);
        };
        if pos < g.from {
            return Ok(None);
        }
        let (base, cache) = &self.cache.sources[g.slot];
        while g.index < cache.entries.len() {
            let e = &cache.entries[g.index];
            work.spend(pos, 1)?;
            let i = g.index;
            let start = e.start.wrapping_add_signed(g.shift);
            let end = e.end().wrapping_add_signed(g.shift);
            if start > pos {
                self.next_start = start;
                return Ok(None);
            }
            let Some(term) = e.term() else {
                g.index = e.stop;
                self.next_start = end;
                continue;
            };
            let store = usize::from(term) >= cache.min_repeat
                && self.last_repeat.is_none_or(|(last, ..)| last < start);

            if (start == pos || store) && start >= g.from && end <= g.to && e.lookahead_fits(g.end)
            {
                if store {
                    self.last_repeat = Some((start, base + i, g.shift));
                }
                if start == pos {
                    let shift = g.shift;
                    return self.accept(base + i, shift, pos, false, work, &mut goto);
                }
            }
            g.index = if end < pos { e.stop } else { i + 1 };
        }
        Ok(None)
    }
    fn accept(
        &self,
        id: usize,
        shift: isize,
        pos: usize,
        repeat_only: bool,
        work: &Work,
        goto: &mut impl FnMut(u16, i64) -> Result<Option<u16>, ParseError>,
    ) -> Result<Option<Hit>, ParseError> {
        let (cache, mut i) = self.cache.resolve(id);
        let base = id - i;
        loop {
            work.spend(pos, 1)?;
            let e = &cache.entries[i];
            let start = e.start.wrapping_add_signed(shift);
            let end = e.end().wrapping_add_signed(shift);
            let Some(term) = e.term() else {
                return Ok(None);
            };
            if end > pos
                && (!repeat_only || usize::from(term) >= cache.min_repeat)
                && e.lookahead_fits(self.gaps[0].end)
                && self.node_types.as_ref().is_none_or(|rows| {
                    let term = usize::from(term);
                    rows.keys.get(term).is_some_and(|key| {
                        cache.node_types.get(i).and_then(|r| r.keys.get(term)) == Some(key)
                    })
                })
                && (self.allow_recovered
                    || cache
                        .errors
                        .get(cache.errors.partition_point(|id| *id < e.records.start))
                        .is_none_or(|id| *id >= e.records.end))
                && let Some(next) = goto(term, e.hash)?
            {
                return Ok(Some(Hit {
                    id: base + i,
                    shift,
                    state: next,
                    term,
                    span: start..end,
                }));
            }
            i += 1;
            if i >= e.stop || cache.entries[i].start != e.start {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        external::{RangedUnits, Source},
        grammar::FragmentLookbehind::Line,
    };

    #[test]
    fn only_a_selected_lf_restores_the_line_dependency() {
        let units = [65, 32, 10, 32, 10, 32, 65];
        let ranges = [0..2, 3..7];
        let source = Source::Ranged(RangedUnits::new(units.as_slice().into(), &ranges).unwrap());
        let old = UnitView::new(&source).unwrap();
        let (input, holes) = old.capture(7);
        let donor = super::super::Provenance {
            names: Default::default(),
            doc_len: 7,
            input,
            holes,
            complete: true,
            leaves: Vec::new(),
        };
        let mut edited = units;
        edited[0] = 66;
        let source = Source::Ranged(RangedUnits::new(edited.as_slice().into(), &ranges).unwrap());
        let next = UnitView::new(&source).unwrap();
        assert_eq!(safe_start(&next, &donor, 1..4, 1, Line), None);
        assert_eq!(safe_start(&next, &donor, 1..7, 1, Line), Some(5));
    }
}
