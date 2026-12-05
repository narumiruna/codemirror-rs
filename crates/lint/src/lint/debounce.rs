use std::time::{Duration, Instant};

use super::DEFAULT_LINT_DELAY;

const EARLY_WAKE: Duration = Duration::from_millis(10);

#[derive(Clone, Copy)]
struct Timer {
    since: Instant,
    delay: Duration,
}

impl Timer {
    fn remaining(self, now: Instant) -> Duration {
        self.delay
            .saturating_sub(now.saturating_duration_since(self.since))
    }
}

struct Pending {
    wake: Timer,
    due: Timer,
}

/// The lint plugin's debounce, with a separately tracked timer wake and deadline.
#[derive(Default)]
pub(super) struct Debounce(Option<Pending>);

impl Debounce {
    pub(super) fn schedule(
        &mut self,
        now: Instant,
        delays: impl Iterator<Item = Duration>,
        restart: bool,
    ) {
        let delay = delays.max().unwrap_or(DEFAULT_LINT_DELAY);
        let due = Timer { since: now, delay };
        if let Some(pending) = &mut self.0
            && !restart
        {
            pending.due = due;
        } else {
            self.0 = Some(Pending { wake: due, due });
        }
    }

    pub(super) fn wait_time(&self, now: Instant) -> Option<Duration> {
        Some(self.0.as_ref()?.wake.remaining(now))
    }

    pub(super) fn take_due(&mut self, now: Instant) -> Option<()> {
        let pending = self.0.as_mut()?;
        if !pending.wake.remaining(now).is_zero() {
            return None;
        }
        if pending.due.remaining(now) > EARLY_WAKE {
            pending.wake = pending.due;
            return None;
        }
        self.force()
    }

    pub(super) fn force(&mut self) -> Option<()> {
        self.0.take().map(|_| ())
    }
}
