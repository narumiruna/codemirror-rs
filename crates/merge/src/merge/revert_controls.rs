use std::{ops::Range, sync::Arc};

use codemirror_state::EditError;
use codemirror_view::view::utf16::TransactionStep;

use super::{Side, Utf16MergeSession};

/// Identity of one mounted UTF-16 revert control. It stays valid while the
/// same control is reused, even if the chunk at that index changes.
#[derive(Clone, Debug)]
pub struct Utf16RevertControlId(Arc<usize>);

/// One visible control in the latest successful UTF-16 refresh.
#[derive(Clone, Debug)]
pub struct Utf16MeasuredRevertControl {
    pub id: Utf16RevertControlId,
    pub chunk: usize,
    pub destination: Side,
    /// Chunk starts in UTF-16 units, in A, B order.
    pub positions: [usize; 2],
    /// Block top relative to document A, after alignment.
    pub top: f64,
    pub points_left: bool,
    /// Slot in the previous refresh, or `None` for a new control.
    pub previous: Option<usize>,
}

#[derive(Debug)]
pub(super) struct Utf16RevertControls {
    first: Side,
    destination: Option<Side>,
    visible: Vec<Utf16RevertControlId>,
}

impl Default for Utf16RevertControls {
    fn default() -> Self {
        Self {
            first: Side::A,
            destination: None,
            visible: Vec::new(),
        }
    }
}

impl Utf16MergeSession {
    /// Set the first column. A change removes the currently mounted controls.
    pub fn set_revert_control_orientation(&mut self, first: Side) {
        if first != self.revert_controls.first {
            self.revert_controls.first = first;
            self.revert_controls.visible.clear();
        }
    }

    /// Set the copy destination, or disable controls with `None`. This removes
    /// the currently mounted controls even if the destination is unchanged.
    pub fn set_revert_control_destination(&mut self, destination: Option<Side>) {
        self.revert_controls.destination = destination;
        self.revert_controls.visible.clear();
    }

    /// Refresh the controls whose chunk starts are inside both viewports.
    /// Viewport endpoints are inclusive UTF-16 offsets in A, B order and may
    /// split surrogate pairs. Measure each visible start in A after installing
    /// the spacers from [`Self::plan_alignment`], regardless of display order.
    /// Reuse controls by current chunk index. Remove previous controls whose
    /// slots are absent from the result. Return `None` without changing
    /// mounted controls if a viewport is invalid or a top is missing or non-finite.
    pub fn update_revert_controls(
        &mut self,
        viewports: [Range<usize>; 2],
        mut line_top: impl FnMut(usize) -> Option<f64>,
    ) -> Option<Vec<Utf16MeasuredRevertControl>> {
        for (side, viewport) in [Side::A, Side::B].into_iter().zip(&viewports) {
            if viewport.start > viewport.end || viewport.end > self.state(side).text().len() {
                return None;
            }
        }
        let controls = &self.revert_controls;
        let mut plan = Vec::new();
        if let Some(destination) = controls.destination {
            let mut reuse = control_reuse(controls.visible.iter().map(|id| *id.0));
            let starts = self
                .chunks()
                .iter()
                .enumerate()
                .map(|(i, chunk)| (i, [Side::A, Side::B].map(|side| chunk.range(side).start)));
            for (chunk, positions) in visible_controls(viewports, starts, |&(_, starts)| starts) {
                let top = line_top(positions[0]).filter(|top| top.is_finite())?;
                let previous = reuse(chunk);
                let id = previous.map_or_else(
                    || Utf16RevertControlId(Arc::new(chunk)),
                    |i| controls.visible[i].clone(),
                );
                plan.push(Utf16MeasuredRevertControl {
                    id,
                    chunk,
                    destination,
                    positions,
                    top,
                    points_left: controls.first == destination,
                    previous,
                });
            }
        }
        self.revert_controls.visible = plan.iter().map(|control| control.id.clone()).collect();
        Some(plan)
    }

    /// Activate a mounted control using the chunk currently at its index,
    /// even if an edit arrived since the last refresh. For a snapshot-bound
    /// action, use [`Self::revert_action`] instead. Return `None` for a removed
    /// or foreign control or if the chunk no longer exists. A handled click
    /// returns the accepted step, which can have no changes after filtering.
    pub fn click_revert_control(
        &mut self,
        id: &Utf16RevertControlId,
    ) -> Result<Option<TransactionStep>, EditError> {
        let controls = &self.revert_controls;
        let chunk = *id.0;
        if let Some(destination) = controls.destination
            && chunk < self.chunks().len()
            && controls
                .visible
                .binary_search_by_key(&chunk, |current| *current.0)
                .is_ok_and(|i| Arc::ptr_eq(&controls.visible[i].0, &id.0))
        {
            let action = self.revert_action(chunk, destination)?;
            return self.revert(&action).map(Some);
        }
        Ok(None)
    }
}

pub(super) fn visible_controls<T>(
    [a, b]: [Range<usize>; 2],
    controls: impl Iterator<Item = T>,
    positions: impl Fn(&T) -> [usize; 2],
) -> impl Iterator<Item = T> {
    controls
        .map_while(move |control| {
            let [start_a, start_b] = positions(&control);
            if start_a > a.end || start_b > b.end {
                return None;
            }
            Some((start_a >= a.start && start_b >= b.start).then_some(control))
        })
        .flatten()
}

pub(super) fn control_reuse(
    previous: impl Iterator<Item = usize>,
) -> impl FnMut(usize) -> Option<usize> {
    let mut old = previous.enumerate().peekable();
    move |chunk| {
        while old.next_if(|&(_, index)| index < chunk).is_some() {}
        old.next_if(|&(_, index)| index == chunk).map(|(i, _)| i)
    }
}
