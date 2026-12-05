//! Per-view hover calls. The host supplies time, hit tests, and replies.

use std::{sync::Arc, time::Instant};

use codemirror_state::utf16::{EditorState, StateEffect};

use crate::view::tooltips::{
    HoverSourceId, HoverTarget,
    hover_timing::{HoverTimers, outside},
    next_id,
};

use super::{HoverTooltip, HoverUntil, SOURCES, Source, Tooltip};

/// Hit tests for keeping an open hover. Positions are exact UTF-16 units.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HoverPointer {
    /// The exact text hit, used for a point hover.
    pub position: Option<usize>,
    /// The nearest position, only when inside the editor's content bounds.
    pub range_position: Option<usize>,
    /// `None` if the shared hover box is not mounted. Otherwise, include its
    /// arrow and the stock four pixel margin in the hit test.
    pub over_tooltip: Option<bool>,
}

/// Send this owned request to its source. Return the same value with the
/// reply. The position is in UTF-16 units, including surrogate interiors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HoverRequest {
    pub source: HoverSourceId,
    pub target: HoverTarget,
    token: u64,
}

struct Call {
    request: HoverRequest,
    until: Option<HoverUntil>,
}

struct Run {
    source: Source,
    timers: HoverTimers,
    last_move: Option<Instant>,
    issued: Option<Call>,
    deferred: Option<Call>,
    watch_leave: bool,
}

impl Run {
    fn new(source: Source) -> Self {
        Self {
            source,
            timers: HoverTimers::default(),
            last_move: None,
            issued: None,
            deferred: None,
            watch_leave: false,
        }
    }

    fn issue(&mut self, target: HoverTarget, until: Option<HoverUntil>) -> HoverRequest {
        let request = HoverRequest {
            source: self.source.id,
            target,
            token: next_id(),
        };
        self.issued = Some(Call { request, until });
        request
    }
}

/// Keep one session per view. Report each accepted update with [`Self::view_updated`],
/// including updates that dispatch hover effects and updates without document
/// edits. Drop the session when the view is reset or destroyed.
///
/// Call sources in the returned order. Complete synchronous calls and mark
/// asynchronous calls with [`Self::defer`] before calling the next source.
/// For pointer events, supply a dispatch callback that returns the new state
/// for each accepted close (or `None` if not accepted). The session reports
/// those updates for you. The host supplies the clock, hits, calls, and drawing.
#[derive(Default)]
pub struct HoverSession {
    // Existing mouse listeners retain their registration order on reconfigure.
    runs: Vec<Run>,
    timer_order: u64,
}

impl HoverSession {
    fn sync(&mut self, state: &EditorState) -> Arc<Vec<Source>> {
        let sources = state.facet(&SOURCES).expect("valid hover sources");
        self.runs
            .retain(|run| sources.iter().any(|source| source.id == run.source.id));
        for source in sources.iter() {
            if !self.runs.iter().any(|run| run.source.id == source.id) {
                self.runs.push(Run::new(source.clone()));
            }
        }
        sources
    }

    fn run(&mut self, id: HoverSourceId) -> Option<&mut Run> {
        self.runs.iter_mut().find(|run| run.source.id == id)
    }

    /// Invalidate deferred replies on an accepted update. Retry in 20 ms at
    /// the last pointer location, not at the old request's mapped position.
    pub fn view_updated(&mut self, state: &EditorState, now: Instant) {
        for source in self.sync(state).iter() {
            self.timer_order += 1;
            let order = self.timer_order;
            let run = self.run(source.id).unwrap();
            if run.deferred.take().is_some() {
                run.timers.restart(now, order);
            }
        }
    }

    fn pointer_event(
        &mut self,
        state: &EditorState,
        now: Instant,
        mut dispatch: impl FnMut(StateEffect) -> Option<EditorState>,
        cancel_on_close: bool,
        mut should_close: impl FnMut(&mut Run, &EditorState, u64) -> bool,
    ) {
        self.sync(state);
        let listeners: Vec<_> = self.runs.iter().map(|run| run.source.id).collect();
        let mut state = state.clone();
        for id in listeners {
            self.timer_order += 1;
            let order = self.timer_order;
            if let Some(run) = self.run(id)
                && should_close(run, &state, order)
            {
                // Dispatch before later listeners run. The update may invalidate
                // their deferred replies, as well as this listener's reply.
                if let Some(updated) = dispatch(run.source.close()) {
                    self.view_updated(&updated, now);
                    state = updated;
                }
                if cancel_on_close && let Some(run) = self.run(id) {
                    run.deferred = None;
                }
            }
        }
    }

    /// Report movement even when the text hit has not changed.
    pub fn pointer_move(
        &mut self,
        state: &EditorState,
        now: Instant,
        pointer: HoverPointer,
        dispatch: impl FnMut(StateEffect) -> Option<EditorState>,
    ) {
        self.pointer_event(state, now, dispatch, true, |run, state, order| {
            run.last_move = Some(now);
            run.timers.arm_dwell(now, run.source.dwell, order);
            let active = run.source.active(state).expect("installed hover source");
            let first = active.tooltips().first();
            let pending = run.deferred.as_ref();
            if pending.is_none()
                && (first.is_none() || active.is_locked() || pointer.over_tooltip != Some(false))
            {
                return false;
            }
            let (pos, end) = first.map_or_else(
                || {
                    let pos = pending.unwrap().request.target.pos;
                    (pos, pos)
                },
                |tip| (tip.pos, tip.end.unwrap_or(tip.pos)),
            );
            outside(pos, end, pointer.position, pointer.range_position)
        });
    }

    /// Stop dwell checks, not deferred calls or their retries. Report whether
    /// the pointer entered the shared hover box.
    pub fn pointer_leave(
        &mut self,
        state: &EditorState,
        now: Instant,
        into_tooltip: bool,
        dispatch: impl FnMut(StateEffect) -> Option<EditorState>,
    ) {
        self.pointer_event(state, now, dispatch, false, |run, state, _| {
            run.timers.check_at = None;
            let active = run.source.active(state).expect("installed hover source");
            if active.tooltips().is_empty() || active.is_locked() {
                return false;
            }
            if into_tooltip {
                run.watch_leave = true;
            }
            !into_tooltip
        });
    }

    /// Report a leave from the shared box. A leave back into the editor does
    /// not close it. Locked tooltips are not dismissed by these events.
    pub fn tooltip_leave(
        &mut self,
        state: &EditorState,
        now: Instant,
        into_editor: bool,
        dispatch: impl FnMut(StateEffect) -> Option<EditorState>,
    ) {
        self.pointer_event(state, now, dispatch, false, |run, state, _| {
            if !std::mem::take(&mut run.watch_leave) || into_editor {
                return false;
            }
            let active = run.source.active(state).expect("installed hover source");
            !active.tooltips().is_empty() && !active.is_locked()
        });
    }

    fn next_timer(&self) -> Option<((Instant, u64), usize, bool)> {
        self.runs
            .iter()
            .enumerate()
            .flat_map(|(i, run)| {
                [
                    run.timers.check_at.map(|alarm| (alarm, i, false)),
                    run.timers.restart_at.map(|alarm| (alarm, i, true)),
                ]
            })
            .flatten()
            .min()
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.next_timer().map(|((at, _), _, _)| at)
    }

    /// Read one ready request. Resolve `hit` at the coordinates of the last
    /// movement in the current view. Use `None` for a miss. Process the request
    /// before polling again, even at the same time: its accepted result can
    /// invalidate another source's deferred call before the next timer fires.
    pub fn poll(
        &mut self,
        state: &EditorState,
        now: Instant,
        hit: Option<HoverTarget>,
    ) -> Option<HoverRequest> {
        self.sync(state);
        let hit = hit.filter(|hit| hit.pos <= state.text().len());
        while let Some((_, i, restart)) = self.next_timer().filter(|((at, _), _, _)| *at <= now) {
            self.timer_order += 1;
            let run = &mut self.runs[i];
            let ready = if restart {
                true
            } else {
                let active = run.source.active(state).expect("installed hover source");
                run.timers.check_dwell(
                    now,
                    run.last_move.expect("dwell requires movement"),
                    run.source.dwell,
                    !active.tooltips().is_empty(),
                    self.timer_order,
                )
            };
            if ready {
                run.timers.restart_at = None;
                if let Some(hit) = hit.filter(|_| run.last_move.is_some()) {
                    return Some(run.issue(hit, None));
                }
            }
        }
        None
    }

    /// Issue locked calls in extension precedence order. If the requested
    /// source is not installed, call all installed sources, as when omitted.
    pub fn activate_hover(
        &mut self,
        state: &EditorState,
        target: HoverTarget,
        source: Option<&HoverTooltip>,
        until: Option<HoverUntil>,
    ) -> Vec<HoverRequest> {
        let sources = self.sync(state);
        if target.pos > state.text().len() {
            return Vec::new();
        }
        let selected = source
            .map(HoverTooltip::id)
            .filter(|id| self.run(*id).is_some());
        let until = until.unwrap_or_else(|| Arc::new(|_| false));
        sources
            .iter()
            .filter(|source| selected.is_none_or(|id| source.id == id))
            .map(|source| {
                self.run(source.id)
                    .unwrap()
                    .issue(target, Some(until.clone()))
            })
            .collect()
    }

    /// Mark a call as deferred. It supersedes any earlier deferred reply for
    /// this source. Returns false for a consumed or foreign request.
    pub fn defer(&mut self, request: HoverRequest) -> bool {
        let Some(run) = self.run(request.source) else {
            return false;
        };
        if !run
            .issued
            .as_ref()
            .is_some_and(|call| call.request == request)
        {
            return false;
        }
        run.deferred = run.issued.take();
        true
    }

    /// Check a deferred call before decoding a reply. The owner must report
    /// accepted updates with [`Self::view_updated`] to invalidate old calls.
    pub fn is_deferred(&self, state: &EditorState, request: HoverRequest) -> bool {
        self.runs.iter().any(|run| {
            run.deferred
                .as_ref()
                .is_some_and(|call| call.request == request)
        }) && state
            .facet(&SOURCES)
            .expect("valid hover sources")
            .iter()
            .any(|source| source.id == request.source)
    }

    /// Consume a current reply. An empty reply does not replace active sections.
    /// Dispatch the returned effect before the next source call. Failed deferred
    /// calls are logged by the host; leave them pending until the next update to
    /// match the stock rejection path.
    pub fn complete(
        &mut self,
        state: &EditorState,
        request: HoverRequest,
        tooltips: Vec<Tooltip>,
    ) -> Option<StateEffect> {
        self.sync(state);
        let run = self.run(request.source)?;
        let call = if run
            .issued
            .as_ref()
            .is_some_and(|call| call.request == request)
        {
            run.issued.take()?
        } else if run
            .deferred
            .as_ref()
            .is_some_and(|call| call.request == request)
        {
            run.deferred.take()?
        } else {
            return None;
        };
        run.source.show(tooltips, call.until)
    }
}
