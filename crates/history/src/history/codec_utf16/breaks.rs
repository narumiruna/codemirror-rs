use std::ops::Range;

use crate::{Assoc, MapMode, RangeTouch};

use super::{ChangeDesc, EditError, EditorSelection, Geometry, sections};

/// Cut only where both documents have a logical position. A gap can lend
/// one byte at either end to a replacement, never the rest of the gap.
pub(super) fn project<E>(
    desc: &ChangeDesc,
    before: &Geometry,
    after: &Geometry,
    mut emit: impl FnMut(Range<usize>, Range<usize>, bool, bool) -> Result<(), E>,
) -> Result<(), E> {
    let safe = |old, new| before.is_boundary(old, true) && after.is_boundary(new, true);
    let (mut from, mut insert_from) = (0, 0);
    let (mut replacement, mut widened) = (false, false);
    let mut cut = |old, new, changed| -> Result<(), E> {
        replacement |= changed;
        if safe(old, new) {
            if replacement || old > from {
                emit(from..old, insert_from..new, replacement, widened)?;
            }
            (from, insert_from, replacement, widened) = (old, new, false, false);
        } else {
            widened = true;
        }
        Ok(())
    };
    for (old, new, changed) in sections(desc) {
        if !changed && !old.is_empty() {
            if !safe(old.start, new.start) {
                cut(old.start + 1, new.start + 1, false)?;
            }
            if !safe(old.end, new.end) {
                cut(old.end - 1, new.end - 1, false)?;
            }
        }
        cut(old.end, new.end, changed)?;
    }
    Ok(())
}

/// Widening a deferred map can change which older edits or positions it
/// maps away. Require those entries to leave the widened interval alone.
/// Track a single conservative envelope, in the current older event's space.
#[derive(Default)]
pub(super) struct Protected(Option<Range<usize>>);

impl Protected {
    pub fn include(&mut self, range: Range<usize>) {
        self.0 = Some(match self.0.take() {
            None => range,
            Some(prev) => prev.start.min(range.start)..prev.end.max(range.end),
        });
    }

    pub fn active(&self) -> bool {
        self.0.is_some()
    }

    pub fn map(&mut self, desc: &ChangeDesc) -> Result<(), EditError> {
        if let Some(range) = &mut self.0 {
            if desc.touches_range(range.clone()) != RangeTouch::None {
                return Err(EditError::InvalidRange);
            }
            let pos = desc
                .map_pos(range.start, Assoc::Before, MapMode::Simple)
                .ok_or(EditError::InvalidRange)?;
            *range = pos..pos + range.len();
        }
        Ok(())
    }

    pub fn check(&self, selection: &EditorSelection) -> Result<(), EditError> {
        if let Some(range) = &self.0 {
            selection.check(|pos| pos < range.start || pos > range.end)?;
        }
        Ok(())
    }
}
