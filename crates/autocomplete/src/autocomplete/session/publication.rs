use std::collections::VecDeque;

/// The plugin stores the last timeout handle. Starting a disabled-list refresh
/// replaces that handle without canceling its callback. An early publication
/// cancels only the timeout for which the plugin still has the handle.
pub(in crate::autocomplete) struct PublicationTimers<T> {
    current: Option<T>,
    earlier: VecDeque<T>,
}

impl<T: Copy + Ord> PublicationTimers<T> {
    pub const fn new() -> Self {
        Self {
            current: None,
            earlier: VecDeque::new(),
        }
    }

    pub fn next(&self) -> Option<T> {
        self.earlier
            .front()
            .copied()
            .into_iter()
            .chain(self.current)
            .min()
    }

    pub fn armed(&self) -> bool {
        self.current.is_some()
    }

    pub fn arm(&mut self, timer: T) {
        if let Some(old) = self.current.replace(timer) {
            self.earlier.push_back(old);
        }
    }

    pub fn fire(&mut self, timer: T) {
        if self.earlier.front() == Some(&timer) {
            self.earlier.pop_front();
        }
        self.cancel_current();
    }

    pub fn cancel_current(&mut self) {
        self.current = None;
    }
}
