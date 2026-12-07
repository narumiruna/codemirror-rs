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

#[derive(Clone, Debug)]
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
        self.revert_controls.orient(first);
    }

    /// Set the copy destination, or disable controls with `None`. This removes
    /// the currently mounted controls even if the destination is unchanged.
    pub fn set_revert_control_destination(&mut self, destination: Option<Side>) {
        self.revert_controls.set_destination(destination);
    }

    /// Apply a renderRevertControl patch, even if the factory did not change.
    /// This invalidates all mounted IDs without changing direction or visibility.
    pub fn reset_revert_renderer(&mut self) {
        self.revert_controls.clear();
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
        line_top: impl FnMut(usize) -> Option<f64>,
    ) -> Option<Vec<Utf16MeasuredRevertControl>> {
        let starts = self
            .chunks
            .iter()
            .enumerate()
            .map(|(i, c)| (i, [Side::A, Side::B].map(|s| c.range(s).start)));
        self.revert_controls.update(
            self.states.each_ref().map(|s| s.text().len()),
            viewports,
            starts,
            line_top,
        )
    }
}

impl Utf16RevertControls {
    pub(super) fn orient(&mut self, first: Side) {
        if first != self.first {
            self.first = first;
            self.clear();
        }
    }
    pub(super) fn set_destination(&mut self, destination: Option<Side>) {
        self.destination = destination;
        self.clear();
    }
    pub(super) fn clear(&mut self) {
        self.visible.clear();
    }
    pub(super) fn update(
        &mut self,
        lengths: [usize; 2],
        viewports: [Range<usize>; 2],
        starts: impl Iterator<Item = (usize, [usize; 2])>,
        mut line_top: impl FnMut(usize) -> Option<f64>,
    ) -> Option<Vec<Utf16MeasuredRevertControl>> {
        if viewports
            .iter()
            .zip(lengths)
            .any(|(r, len)| r.start > r.end || r.end > len)
        {
            return None;
        }
        let controls = &*self;
        let mut plan = Vec::new();
        if let Some(destination) = controls.destination {
            let mut reuse = control_reuse(controls.visible.iter().map(|id| *id.0));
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
        self.visible = plan.iter().map(|control| control.id.clone()).collect();
        Some(plan)
    }

    pub(super) fn target(&self, id: &Utf16RevertControlId, count: usize) -> Option<(usize, Side)> {
        let chunk = *id.0;
        if let Some(destination) = self.destination
            && chunk < count
            && self
                .visible
                .binary_search_by_key(&chunk, |c| *c.0)
                .is_ok_and(|i| Arc::ptr_eq(&self.visible[i].0, &id.0))
        {
            Some((chunk, destination))
        } else {
            None
        }
    }
}

impl Utf16MergeSession {
    /// Activate a mounted control using the chunk currently at its index,
    /// even if an edit arrived since the last refresh. For a snapshot-bound
    /// action, use [`Self::revert_action`] instead. Return `None` for a removed
    /// or foreign control or if the chunk no longer exists. A handled click
    /// returns the accepted step, which can have no changes after filtering.
    pub fn click_revert_control(
        &mut self,
        id: &Utf16RevertControlId,
    ) -> Result<Option<TransactionStep>, EditError> {
        let Some((chunk, destination)) = self.revert_target(id) else {
            return Ok(None);
        };
        let action = self.revert_action(chunk, destination)?;
        self.revert(&action).map(Some)
    }

    pub(super) fn revert_target(&self, id: &Utf16RevertControlId) -> Option<(usize, Side)> {
        self.revert_controls.target(id, self.chunks.len())
    }
}

/// Host nodes for side-by-side revert buttons. Unlike unified deletion bodies,
/// nodes removed from a render viewport are not cached for later remount.
pub struct Utf16RevertNodes<T>(Vec<(Utf16RevertControlId, T)>);
impl<T> Default for Utf16RevertNodes<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}
impl<T> Utf16RevertNodes<T> {
    /// Reconcile one successful refresh. Reuse by mounted ID, not by chunk
    /// content. Call the host factory only for new IDs, in display order.
    pub fn update(
        &mut self,
        controls: &[Utf16MeasuredRevertControl],
        mut render: impl FnMut(&Utf16MeasuredRevertControl) -> T,
    ) -> impl Iterator<Item = &T> {
        let mut old = std::mem::take(&mut self.0).into_iter().peekable();
        self.0 = controls
            .iter()
            .map(|c| {
                while old.next_if(|(id, _)| *id.0 < c.chunk).is_some() {}
                old.next_if(|(id, _)| Arc::ptr_eq(&id.0, &c.id.0))
                    .unwrap_or_else(|| (c.id.clone(), render(c)))
            })
            .collect();
        self.0.iter().map(|(_, node)| node)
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
