use std::sync::Arc;

use super::{
    ParseError,
    session::{Advance, RecoveringSession},
};

/// The host clock for ParseContext.work(20, upto) during initialization and edits.
/// Equality compares the clock, not a sample or a wall-clock deadline.
#[derive(Clone)]
pub(crate) struct PrefixClock(Arc<dyn Fn() -> u64 + Send + Sync>);

impl PartialEq for PrefixClock {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for PrefixClock {}

/// Deterministic round quotas and actual host time use the same stopping-token rule.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum PrefixBudget {
    Rounds(usize),
    Timed(PrefixClock),
}

impl PrefixBudget {
    pub(crate) fn run(
        &self,
        job: &mut RecoveringSession,
        target: usize,
    ) -> Result<(usize, Advance), ParseError> {
        match self {
            Self::Rounds(n) => super::job::advance_until_stopping_token(job, target, *n),
            Self::Timed(clock) => clock.run(job, target),
        }
    }
}

impl PrefixClock {
    pub(super) fn deadline(&self) -> impl Fn() -> bool + '_ {
        let end = (self.0)().saturating_add(20);
        move || (self.0)() > end
    }

    pub(crate) fn new(now_ms: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self(Arc::new(now_ms))
    }

    pub(crate) fn run(
        &self,
        job: &mut RecoveringSession,
        target: usize,
    ) -> Result<(usize, Advance), ParseError> {
        let expired = self.deadline();
        let mut rounds = 0;
        loop {
            // The LR engine consumes the crossing token in one advance. It
            // closes at stopAt in the next advance. Sample time in between.
            let mut step = job.advance(usize::MAX, 1)?;
            rounds += step.rounds;
            if step.output.is_some() || step.rounds == 0 {
                step.rounds = rounds;
                return Ok((target, step));
            }
            let pos = job.position().expect("unfinished parse has a frontier");
            let expired = expired();
            if pos > target || expired {
                // takeTree reports the observed position, even if an earlier
                // stopAt still governs closure. It cannot raise that stopAt.
                let mut close = job.advance(target.min(pos), 1)?;
                close.rounds += rounds;
                return Ok((if expired { pos } else { target }, close));
            }
        }
    }
}
