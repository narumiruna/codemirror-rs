use std::{collections::HashMap, time::Instant};

use super::ACTION_BUTTON_INTERVAL;

/// The last accepted press or click for each button in one rendered list.
#[derive(Debug, Default)]
pub(super) struct ActionEvents(HashMap<(usize, usize), Instant>);

impl ActionEvents {
    pub fn handle<R, E>(
        &mut self,
        button: (usize, usize),
        now: Instant,
        run: impl FnOnce() -> Result<Option<R>, E>,
    ) -> Result<Option<R>, E> {
        if self
            .0
            .get(&button)
            .is_some_and(|last| now.saturating_duration_since(*last) < ACTION_BUTTON_INTERVAL)
        {
            return Ok(None);
        }
        let update = run()?;
        self.0.insert(button, now);
        Ok(update)
    }
}
