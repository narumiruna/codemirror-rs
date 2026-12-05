use codemirror_view::view::utf16::{EditorView, ViewUpdate};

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
    window: Window,
}

impl<V: ScheduledViewport> ClockScheduler<V> {
    pub(crate) fn new(view: &EditorView) -> Result<Self, EditError> {
        Ok(Self {
            scheduler: Scheduler::new(view)?,
            window: Window::default(),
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
        let window = &mut self.window;
        let run = self.scheduler.run_idle_guarded(
            view,
            work,
            || {
                let start = (clock.now_ms)();
                window.admit(start, focused).then_some(Slice {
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
        if !self.scheduler.is_active() {
            self.window = Window::default();
        } else if update.focused() && (update.doc_changed() || update.selection_set()) {
            self.window.remaining = self.window.remaining.saturating_add(CHANGE_BONUS_MS);
        }
    }
}

struct Window {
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
    fn admit(&mut self, now: u64, focused: bool) -> bool {
        if self.end.is_none_or(|end| focused && end < now) {
            self.end = Some(now.saturating_add(WINDOW_MS));
            self.remaining = POOL_MS;
        }
        self.remaining > 0
    }
}

pub(crate) struct Slice<'a, 'b> {
    window: &'a mut Window,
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
        let mut limit = (self.window.remaining as u64).min(SLICE_MS);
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
        self.window.remaining = self
            .window
            .remaining
            .saturating_sub(i64::try_from(elapsed).unwrap_or(i64::MAX));
        Ok((result?, used, self.window.remaining <= 0))
    }
}
