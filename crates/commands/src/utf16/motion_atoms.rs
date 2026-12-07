use std::sync::Arc;

use codemirror_state::{
    Assoc, EditError,
    utf16::{EditorSelection, EditorState, RangeSet, SelectionRange},
};
use codemirror_view::view::utf16::{ATOMIC_RANGES, AtomicRange};

pub(super) struct MotionAtoms {
    length: usize,
    sets: Arc<Vec<RangeSet<AtomicRange>>>,
}

impl MotionAtoms {
    pub(super) fn new(state: &EditorState) -> Result<Self, EditError> {
        let sets = state.facet(&ATOMIC_RANGES)?;
        Self::from_sets(state.text().len(), sets)
    }

    pub(super) fn from_sets(
        length: usize,
        sets: Arc<Vec<RangeSet<AtomicRange>>>,
    ) -> Result<Self, EditError> {
        if sets.iter().any(|set| set.end() > length) {
            return Err(EditError::InvalidRange);
        }
        Ok(Self { length, sets })
    }

    pub(super) fn checked(
        &self,
        target: Option<SelectionRange>,
    ) -> Result<SelectionRange, EditError> {
        target
            .filter(|range| range.is_empty() && self.valid(*range))
            .ok_or(EditError::InvalidSelection)
    }

    pub(super) fn skip(
        &self,
        start: SelectionRange,
        target: Option<SelectionRange>,
    ) -> Result<SelectionRange, EditError> {
        Ok(self.skip_target(start, self.checked(target)?))
    }

    pub(super) fn skip_walk(
        &self,
        start: SelectionRange,
        target: Option<SelectionRange>,
    ) -> Result<SelectionRange, EditError> {
        // View's cluster walk returns the input range when it takes no step.
        if target == Some(start) && self.valid(start) {
            Ok(self.skip_target(start, start))
        } else {
            self.skip(start, target)
        }
    }

    fn valid(&self, range: SelectionRange) -> bool {
        range.from().max(range.to()) <= self.length
            && range.goal_column().is_none_or(f64::is_finite)
    }

    fn skip_target(&self, start: SelectionRange, target: SelectionRange) -> SelectionRange {
        // Even when the walk returned a nonempty input range, View tests
        // the lower endpoint. Return the original range if it does not jump.
        let mut head = target.from();
        let backward = start.head() > head;
        loop {
            let previous = head;
            for set in self.sets.iter() {
                // View starts each set at the current position and repeats
                // the outer pass when a jump enters a previously visited set.
                set.between(head.saturating_sub(1), head.saturating_add(1), |range| {
                    if range.from < head && head < range.to {
                        head = if backward { range.from } else { range.to };
                    }
                    true
                });
            }
            if head == previous {
                break;
            }
        }
        if head == target.from() {
            target
        } else {
            let assoc = if backward {
                Assoc::After
            } else {
                Assoc::Before
            };
            EditorSelection::cursor(head, Some(assoc), None, None)
        }
    }
}
