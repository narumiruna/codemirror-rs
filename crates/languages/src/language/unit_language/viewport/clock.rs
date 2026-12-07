use codemirror_view::view::utf16::{EditorView, ViewUpdate};
use std::sync::{Arc, Mutex};

use crate::{EditError, utf16::EditorState};

use super::scheduler::{IdleStep, IdleWork, ScheduledViewport, Scheduler};

const WINDOW_MS: u64 = 30_000;
const POOL_MS: i64 = 3_000;
const CHANGE_BONUS_MS: i64 = 50;
const SLICE_MS: u64 = 100;

/// Host signals for one idle wake, in milliseconds.
pub struct Clock<'a> {
    /// A nondecreasing clock on the same time base across wakes.
    pub now_ms: &'a mut dyn FnMut() -> u64,
    /// Idle time remaining at slice setup. Ignored when `input_pending` is supplied.
    pub time_remaining_ms: Option<&'a mut dyn FnMut() -> u64>,
    /// Input check after an incomplete round, not before the first round.
    pub input_pending: Option<&'a mut dyn FnMut() -> bool>,
}

pub(crate) struct ClockScheduler<V> {
    scheduler: Scheduler<V>,
    window: Mutex<Window>,
    hosted: Option<Arc<Mutex<Window>>>,
}

impl<V: ScheduledViewport> ClockScheduler<V> {
    pub(crate) fn new(view: &EditorView) -> Result<Self, EditError> {
        Self::for_view(view.state(), view.viewport().interval().end)
    }

    pub(crate) fn for_view(
        state: &crate::utf16::EditorState,
        end: usize,
    ) -> Result<Self, EditError> {
        Ok(Self {
            scheduler: Scheduler::for_view(state, end)?,
            window: Mutex::default(),
            hosted: None,
        })
    }

    pub(in crate::language) fn hosted(
        state: &EditorState,
        end: usize,
        previous: Option<(Arc<super::Revision>, bool)>,
        input: bool,
        window: Arc<Mutex<Window>>,
    ) -> Result<Self, EditError> {
        Ok(Self {
            scheduler: Scheduler::for_handoff(state, end, previous, input)?,
            window: Mutex::default(),
            hosted: Some(window),
        })
    }

    pub(crate) fn update(&mut self, update: &ViewUpdate) -> Result<(), EditError> {
        self.scheduler.update(update)?;
        self.credit(update);
        Ok(())
    }

    pub(crate) fn idle_work(&self) -> Option<IdleWork> {
        self.scheduler.idle_work()
    }

    pub(crate) fn run_idle(
        &mut self,
        view: &mut EditorView,
        work: &IdleWork,
        clock: Clock<'_>,
        ensure: impl FnOnce(
            Slice<'_, '_>,
            &mut V,
            &EditorState,
            usize,
        ) -> Result<(usize, bool), V::Error>,
    ) -> Result<Option<IdleStep>, V::Error> {
        let focused = view.focused();
        let window = self.hosted.as_deref().unwrap_or(&self.window);
        let run = self.scheduler.run_idle_guarded(
            view,
            work,
            || {
                let start = (clock.now_ms)();
                let mut budget = window.lock().unwrap();
                budget.admit(start, focused).then_some(Slice {
                    remaining: budget.remaining,
                    window,
                    start,
                    clock,
                })
            },
            ensure,
        )?;
        Ok(run.map(|(step, accepted)| {
            if let Some(update) = accepted {
                self.credit(&update);
            }
            step
        }))
    }

    fn credit(&mut self, update: &ViewUpdate) {
        // Installed workers receive credit through the retained view plugin, including while
        // their own plugin is dispatching. Manual schedulers own their window.
        if self.hosted.is_none() {
            let window = self.window.get_mut().unwrap();
            if self.scheduler.is_active() {
                window.credit(update);
            } else {
                *window = Window::default();
            }
        }
    }
}

pub(in crate::language) struct Window {
    end: Option<u64>,
    remaining: i64,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            end: None,
            remaining: -1,
        }
    }
}

impl Window {
    pub(in crate::language) fn credit(&mut self, update: &ViewUpdate) {
        if update.focused() && (update.doc_changed() || update.selection_set()) {
            self.remaining = self.remaining.saturating_add(CHANGE_BONUS_MS);
        }
    }

    fn admit(&mut self, now: u64, focused: bool) -> bool {
        if self.end.is_none_or(|end| focused && end < now) {
            self.end = Some(now.saturating_add(WINDOW_MS));
            self.remaining = POOL_MS;
        }
        self.remaining > 0
    }
}

pub(crate) struct Slice<'a, 'b> {
    window: &'a Mutex<Window>,
    remaining: i64,
    start: u64,
    clock: Clock<'b>,
}

impl Slice<'_, '_> {
    /// Run one live round at a time (or ask for ready output with a zero quota).
    /// Return the last step, total rounds used, and whether the pool ran out.
    /// What to stage on exhaustion belongs to the caller.
    pub(crate) fn run<S, E>(
        mut self,
        rounds: usize,
        mut advance: impl FnMut(usize) -> Result<S, E>,
        progress: impl Fn(&S) -> (usize, bool),
    ) -> Result<(S, usize, bool), E> {
        let now = (self.clock.now_ms)();
        let mut limit = (self.remaining as u64).min(SLICE_MS);
        if self.clock.input_pending.is_none()
            && let Some(remaining) = &mut self.clock.time_remaining_ms
        {
            limit = limit.min(remaining().saturating_sub(5).max(25));
        }
        let end = now.saturating_add(limit);
        let mut used = 0;
        let result = loop {
            let result = advance(usize::from(used < rounds));
            let Ok(step) = &result else { break result };
            let (advanced, ready) = progress(step);
            used += advanced;
            if ready
                || advanced == 0
                || self
                    .clock
                    .input_pending
                    .as_mut()
                    .is_some_and(|pending| pending())
                || (self.clock.now_ms)() > end
                || used == rounds
            {
                break result;
            }
        };
        let elapsed = (self.clock.now_ms)().saturating_sub(self.start);
        let mut budget = self.window.lock().unwrap();
        budget.remaining = budget
            .remaining
            .saturating_sub(i64::try_from(elapsed).unwrap_or(i64::MAX));
        Ok((result?, used, budget.remaining <= 0))
    }
}
