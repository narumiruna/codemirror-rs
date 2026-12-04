//! Coordinate-independent timing and hit checks for the two hover sessions.

use std::time::{Duration, Instant};

type Alarm = (Instant, u64);
pub(in crate::view) const DEFAULT_DWELL: Duration = Duration::from_millis(300);
const RESTART_TIME: Duration = Duration::from_millis(20);

pub(in crate::view) fn dwell(duration: Duration) -> Duration {
    if duration.is_zero() {
        DEFAULT_DWELL
    } else {
        duration
    }
}

#[derive(Default)]
pub(in crate::view) struct HoverTimers {
    // For hosts that poll one timer at a time, ties follow enqueue order.
    pub check_at: Option<Alarm>,
    pub restart_at: Option<Alarm>,
}

impl HoverTimers {
    pub fn arm_dwell(&mut self, now: Instant, dwell: Duration, order: u64) {
        self.check_at.get_or_insert((now + dwell, order));
    }

    /// Consume a due dwell check. Rearm it when the pointer moved in the meantime.
    pub fn check_dwell(
        &mut self,
        now: Instant,
        last_move: Instant,
        dwell: Duration,
        active: bool,
        order: u64,
    ) -> bool {
        if self.check_at.is_none_or(|(at, _)| now < at) {
            return false;
        }
        self.check_at = None;
        if active {
            return false;
        }
        let at = last_move + dwell;
        if now < at {
            self.check_at = Some((at, order));
            false
        } else {
            true
        }
    }

    pub fn restart(&mut self, now: Instant, order: u64) {
        self.restart_at = Some((now + RESTART_TIME, order));
    }
}

pub(in crate::view) fn outside(
    pos: usize,
    end: usize,
    position: Option<usize>,
    range_position: Option<usize>,
) -> bool {
    if pos == end {
        position != Some(pos)
    } else {
        !range_position.is_some_and(|hit| (pos..=end).contains(&hit))
    }
}
