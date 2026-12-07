use super::super::Cache;
use crate::SyntaxTree;
use std::{collections::HashSet, ops::Range, sync::Arc};

/// Physical fragments in Lezer cursor order. A source owns only its own
/// publication, never the list from which the parser built it.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct PhysicalFragments {
    rows: Vec<Fragment>,
    len: usize,
}

#[derive(Clone)]
pub(super) struct Fragment {
    pub(super) cache: Arc<Cache>,
    pub(super) range: Range<usize>,
    pub(super) offset: isize, // document position + offset = source position
    pub(super) open_start: bool,
    pub(super) open_end: bool,
}

impl PhysicalFragments {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// TreeFragment.addTree keeps overlapping older fragments whose end is
    /// beyond the new tree. Do not trim their start: that changes cutAt.
    pub fn add_tree(&self, tree: &SyntaxTree) -> Self {
        let end = tree.root().range().end;
        let len = tree.wast.as_ref().map_or(self.len, |c| c.source.doc_len);
        let mut next = Vec::new();
        if let Some(cache) = &tree.wast
            && end != 0
        {
            next.push(Fragment {
                cache: cache.clone(),
                range: 0..end,
                offset: 0,
                open_start: false,
                open_end: !cache.source.complete,
            });
        }
        if len == self.len {
            next.extend(
                self.rows
                    .iter()
                    .filter(|f| f.range.end > end)
                    .cloned()
                    .map(|mut f| {
                        // If packing declined the new prefix, do not select an
                        // older object in its place. Only the tail is still proven.
                        if tree.wast.is_none() && f.range.start < end {
                            f.range.start = end;
                            f.open_start = true;
                        }
                        f
                    }),
            );
        }
        Self::bounded(next, len)
    }

    /// Map unchanged gaps for one edit. Like applyChanges, keep one forward
    /// fragment cursor across all gaps, even when two generations overlap.
    pub fn apply_changes(
        &self,
        gaps: impl Iterator<Item = (Range<usize>, Range<usize>)>,
        old_len: usize,
        new_len: usize,
    ) -> Self {
        let mut next = Vec::new();
        if self.len != old_len || new_len > isize::MAX as usize || self.is_empty() {
            return Self::default();
        }
        let mut fragments = self.rows.iter().peekable();
        let mut ends = (0, 0);
        for (old, new) in gaps {
            if old.start < ends.0
                || new.start < ends.1
                || old.is_empty()
                || new.is_empty()
                || old.len() != new.len()
                || old.end > old_len
                || new.end > new_len
            {
                return Self::default();
            }
            ends = (old.end, new.end);
            let left = old.start != 0 || new.start != 0;
            let right = old.end != old_len || new.end != new_len;
            if right && old.len() < 128 {
                continue;
            }
            let shift = new.start as isize - old.start as isize;
            while let Some(&f) = fragments.peek().filter(|f| f.range.start < old.end) {
                let lo = f.range.start.max(old.start);
                let hi = f.range.end.min(old.end);
                if lo < hi {
                    // The pin preserves the open bits for a fragment wholly
                    // inside an unchanged, untranslated gap.
                    let cut = old.start >= f.range.start
                        || (right && old.end <= f.range.end)
                        || shift != 0;
                    next.push(Fragment {
                        range: lo.wrapping_add_signed(shift)..hi.wrapping_add_signed(shift),
                        offset: f.offset - shift,
                        open_start: f.open_start || (cut && left),
                        open_end: f.open_end || (cut && right),
                        cache: f.cache.clone(),
                    });
                }
                if f.range.end > old.end {
                    break;
                }
                fragments.next();
            }
        }
        Self::bounded(next, new_len)
    }

    // Decreasing partial cutoffs can keep arbitrarily many overlapping
    // editions in JS. Bound optional retained evidence by document size,
    // not a fixed generation count. Dropped sources cause cold parsing.
    fn bounded(mut rows: Vec<Fragment>, len: usize) -> Self {
        let mut remaining = len.saturating_mul(32);
        let mut seen = HashSet::new();
        rows.retain(|f| {
            let key = Arc::as_ptr(&f.cache);
            let cost = if seen.contains(&key) {
                1
            } else {
                1 + f.cache.entries.len() + f.cache.nodes.len() + f.cache.source.input.len()
            };
            if cost > remaining {
                return false;
            }
            remaining -= cost;
            seen.insert(key);
            true
        });
        Self { rows, len }
    }

    pub(super) fn for_input(&self, len: usize) -> Option<impl Iterator<Item = &Fragment>> {
        (self.len == len).then(|| self.rows.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::cold::wast::Provenance;

    #[test]
    fn decreasing_cutoffs_bound_and_release_old_sources() {
        let len = 1024;
        let mut weak = Vec::new();
        let mut set = PhysicalFragments::default();
        for end in (len / 2..len).rev() {
            let cache = Arc::new(Cache {
                entries: Vec::new(),
                min_repeat: 1,
                node_types: Default::default(),
                mixed_types: Default::default(),
                packed_type_fault: None,
                nodes: Default::default(),
                first: Vec::new(),
                errors: Vec::new(),
                source: Provenance {
                    names: Arc::from([]),
                    doc_len: len,
                    leaves: Vec::new(),
                    holes: Vec::new(),
                    input: vec![0; end].into(),
                    complete: false,
                },
            });
            weak.push(Arc::downgrade(&cache));
            let mut rows = vec![Fragment {
                cache,
                range: 0..end,
                offset: 0,
                open_start: false,
                open_end: true,
            }];
            rows.extend(set.rows);
            set = PhysicalFragments::bounded(rows, len);
        }
        assert!(set.rows.len() > 3 && set.rows.len() < weak.len());
        assert_eq!(
            weak.iter().filter(|w| w.strong_count() != 0).count(),
            set.rows.len()
        );
        let cleared = set.apply_changes(std::iter::empty(), len, len);
        drop(set);
        assert!(cleared.is_empty());
        assert!(weak.iter().all(|w| w.upgrade().is_none()));
    }
}
