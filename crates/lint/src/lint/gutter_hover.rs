use std::time::{Duration, Instant};

use crate::view::tooltips::{TooltipPoint, TooltipRect};

/// Pointer state for one rendered lint gutter marker. Keep its captured
/// content with it. Resolve the current document anchor only when `poll`
/// returns true. The same clock works with byte and UTF-16 gutter plans.
#[derive(Default, Debug)]
pub struct LintGutterHover {
    pending: Option<(Duration, Instant)>,
    tracking: bool,
}

impl LintGutterHover {
    /// Start a fresh dwell with the delay from the current entry's plan.
    pub fn enter(&mut self, now: Instant, delay: Duration) {
        self.pending = now.checked_add(delay).map(|due| (delay, due));
    }

    /// A marker mouseout cancels dwell. It does not dismiss an open tooltip.
    pub fn leave(&mut self) {
        self.pending = None;
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.pending.map(|(_, due)| due)
    }

    /// True once per completed dwell, including after re-entry. Early or
    /// cancelled timer callbacks have no effect.
    pub fn poll(&mut self, now: Instant) -> bool {
        if !self.deadline().is_some_and(|due| due <= now) {
            return false;
        }
        self.pending = None;
        self.tracking = true;
        true
    }

    /// Handle a window mousemove. Supply actual event-target membership;
    /// a tooltip may overlap its marker. Movement on the marker restarts
    /// pending dwell. After dwell, return true to dismiss on the first move
    /// outside both the strict ten-pixel margin and any lint tooltip child.
    pub fn pointer_move(
        &mut self,
        now: Instant,
        point: TooltipPoint,
        marker: TooltipRect,
        on_marker: bool,
        over_lint_tooltip: bool,
    ) -> bool {
        if on_marker {
            if let Some((delay, _)) = self.pending {
                self.enter(now, delay);
            }
        } else {
            self.leave();
        }
        let near = point.x > marker.left - 10.0
            && point.x < marker.right + 10.0
            && point.y > marker.top - 10.0
            && point.y < marker.bottom + 10.0;
        if near || over_lint_tooltip {
            false
        } else {
            std::mem::take(&mut self.tracking)
        }
    }
}
