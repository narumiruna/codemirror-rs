use crate::external::Source;
use std::ops::Range;

/// Tree coordinates retain the excluded gaps. A byte digest cannot prove
/// that two token streams select the same UTF-16 units at these positions.
pub(crate) struct UnitView<'a> {
    pub(super) units: &'a [u16],
    holes: Vec<Range<usize>>,
    pub(crate) node_types: Option<&'a std::sync::Arc<super::PhysicalRows>>,
}

impl<'a> UnitView<'a> {
    pub(crate) fn new(source: &'a Source<'_>) -> Option<Self> {
        match source {
            Source::Units(units) => Some(Self {
                units,
                node_types: None,
                holes: Vec::new(),
            }),
            Source::Ranged(input) => Some(Self {
                units: input.raw_units(),
                node_types: None,
                holes: input.holes().collect(),
            }),
            _ => None,
        }
    }

    pub(super) fn capture(&self, end: usize) -> (Box<[u16]>, Vec<Range<usize>>) {
        let mut input: Box<[u16]> = self.units[..end].into();
        let holes: Vec<_> = self
            .holes
            .iter()
            .take_while(|r| r.start < end)
            .map(|r| r.start..r.end.min(end))
            .collect();
        for r in &holes {
            input[r.clone()].fill(0);
        }
        (input, holes)
    }

    pub(super) fn matches_lookbehind(
        &self,
        source: &super::Provenance,
        old: usize,
        new: usize,
        dependency: crate::grammar::FragmentLookbehind,
    ) -> bool {
        use crate::grammar::FragmentLookbehind::*;
        if dependency == None {
            return true;
        }
        // Backwards tokenizer displacements count selected units, not offsets.
        fn previous<'a>(
            units: &'a [u16],
            holes: &'a [Range<usize>],
            mut at: usize,
        ) -> impl Iterator<Item = u16> + 'a {
            let mut i = holes.partition_point(|h| h.start < at);
            std::iter::from_fn(move || {
                if i > 0 && at <= holes[i - 1].end {
                    i -= 1;
                    at = holes[i].start;
                }
                at = at.checked_sub(1)?;
                Some(units[at])
            })
        }
        let mut a = previous(&source.input, &source.holes, old);
        let mut b = previous(self.units, &self.holes, new);
        loop {
            let x = a.next();
            if x != b.next() {
                return false;
            }
            if dependency == Unit || x.is_none() || x == Some(10) {
                return true;
            }
        }
    }

    pub(super) fn matches(
        &self,
        source: &super::Provenance,
        old: Range<usize>,
        new: Range<usize>,
    ) -> bool {
        if old.len() != new.len() || old.end > source.input.len() || new.end > self.units.len() {
            return false;
        }
        let a = &source.input[old.clone()];
        let b = &self.units[new.clone()];
        fn holes(rows: &[Range<usize>], r: Range<usize>) -> impl Iterator<Item = Range<usize>> {
            rows[rows.partition_point(|h| h.end <= r.start)..]
                .iter()
                .take_while(move |h| h.start < r.end)
                .map(move |h| h.start.saturating_sub(r.start)..h.end.min(r.end) - r.start)
        }
        let mut next = holes(&self.holes, new);
        let mut at = 0;
        for h in holes(&source.holes, old) {
            if next.next().as_ref() != Some(&h) || a[at..h.start] != b[at..h.start] {
                return false;
            }
            at = h.end;
        }
        next.next().is_none() && a[at..] == b[at..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammar::FragmentLookbehind::{Line, Unit};

    #[test]
    fn closed_cut_proves_selected_predecessors() {
        // The boundary at 5 follows a hole. Peeking one unit reads offset 2,
        // not 4. A comment scanner may continue backward to the previous LF.
        let old = super::super::Provenance {
            names: Default::default(),
            holes: std::iter::once(3..5).collect(),
            doc_len: 7,
            leaves: Vec::new(),
            input: Box::new([10, 32, 32, 0, 0, 47, 42]),
            complete: true,
        };
        let input = |units| UnitView {
            units,
            holes: std::iter::once(3..5).collect(),
            node_types: None,
        };
        let same = input(&[10, 32, 32, 83, 84, 47, 42]);
        assert!(same.matches_lookbehind(&old, 5, 5, Line));
        assert!(same.matches_lookbehind(&old, 0, 0, Unit));
        assert!(!same.matches_lookbehind(&old, 5, 0, Unit));
        let changed = input(&[10, 32, 9, 0, 0, 47, 42]);
        assert!(!changed.matches_lookbehind(&old, 5, 5, Unit));
        let earlier = input(&[10, 9, 32, 0, 0, 47, 42]);
        assert!(earlier.matches_lookbehind(&old, 5, 5, Unit));
        assert!(!earlier.matches_lookbehind(&old, 5, 5, Line));

        let ranged = crate::external::RangedUnits::new(
            (&[10, 32, 32, 0, 0, 47, 42][..]).into(),
            &[0..0, 5..6, 7..7],
        )
        .unwrap();
        let source = Source::Ranged(ranged);
        let leading = UnitView::new(&source).unwrap();
        assert_eq!(leading.holes, [0..5, 6..7]);
        assert!(leading.matches_lookbehind(&old, 0, 5, Line));
        assert!(!leading.matches_lookbehind(&old, 5, 5, Unit));
    }
}
