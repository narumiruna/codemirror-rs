use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const DELAY: Duration = Duration::from_millis(200);

/// Collect successful results from one provider run in completion order.
pub(super) struct BatchResults<D> {
    finished: Vec<bool>,
    remaining: usize,
    diagnostics: Vec<Arc<D>>,
    since: Option<Instant>,
}

impl<D> BatchResults<D> {
    pub fn new(count: usize) -> Self {
        Self {
            finished: vec![false; count],
            remaining: count,
            diagnostics: Vec::new(),
            since: None,
        }
    }

    pub fn complete(
        &mut self,
        index: usize,
        result: Result<impl IntoIterator<Item = Arc<D>>, String>,
        now: Instant,
    ) -> Result<Option<Vec<Arc<D>>>, String> {
        let Some(finished) = self.finished.get_mut(index) else {
            return Ok(None);
        };
        if std::mem::replace(finished, true) {
            return Ok(None);
        }
        self.diagnostics.extend(result?);
        self.remaining -= 1;
        if self.remaining == 0 {
            self.since = None;
            Ok(Some(std::mem::take(&mut self.diagnostics)))
        } else {
            self.since = Some(now);
            Ok(None)
        }
    }

    pub fn wait_time(&self, now: Instant) -> Option<Duration> {
        Some(DELAY.saturating_sub(now.saturating_duration_since(self.since?)))
    }

    pub fn take_due(&mut self, now: Instant) -> Option<Vec<Arc<D>>> {
        if !self.wait_time(now)?.is_zero() {
            return None;
        }
        self.since = None;
        Some(self.diagnostics.clone())
    }
}
