//! Runtime-only grouping for the lossless history field.

use std::fmt;

use codemirror_state::{HistoryIsolation, HistoryPolicy, Transaction, utf16::TransactionPlan};

use super::{ChangeSet, EditorSelection, Entry};

/// Optional inputs to the Commands 6.11.2 grouping policy.
#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateMetadata<'a> {
    /// Caller-supplied time in milliseconds. No wall clock is read. A recorded
    /// edit or selection step without a time does not join and breaks the run.
    pub time: Option<u64>,
    /// The CodeMirror user event name, such as `input.type`, `delete.backward`,
    /// or `select.pointer`. An absent or empty event permits timed edit joins.
    pub user_event: Option<&'a str>,
    /// Reset the grouping clock before, after, or on both sides of the update.
    /// On unrecorded updates, only the before side applies. A reset has the
    /// pinned zero-time semantics and does not block composition continuation.
    pub isolation: Option<HistoryIsolation>,
}

impl<'a> UpdateMetadata<'a> {
    pub(super) fn from_plan(plan: &'a TransactionPlan) -> Self {
        Self {
            time: plan.annotation(Transaction::time_annotation()).copied(),
            user_event: plan
                .annotation(Transaction::user_event_annotation())
                .map(String::as_str),
            isolation: plan
                .annotation(Transaction::history_isolation_annotation())
                .copied(),
        }
    }

    pub(super) fn isolate_before(self) -> bool {
        matches!(
            self.isolation,
            Some(HistoryIsolation::Before | HistoryIsolation::Full)
        )
    }

    pub(super) fn isolate_after(self) -> bool {
        matches!(
            self.isolation,
            Some(HistoryIsolation::After | HistoryIsolation::Full)
        )
    }
}

type JoinPredicate = dyn Fn(&ChangeSet, UpdateMetadata<'_>, bool) -> bool + Send + Sync;

pub(super) struct Config {
    pub min_depth: usize,
    pub delay: u64,
    pub join_to_event: Option<Box<JoinPredicate>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            min_depth: 100,
            delay: HistoryPolicy::DEFAULT_DELAY,
            join_to_event: None,
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("min_depth", &self.min_depth)
            .field("delay", &self.delay)
            .field("has_join_to_event", &self.join_to_event.is_some())
            .finish()
    }
}

impl Config {
    fn within_delay(&self, time: u64, previous: u64) -> bool {
        // Upstream compares signed elapsed time to the delay, strictly.
        time.checked_sub(previous)
            .is_none_or(|elapsed| elapsed < self.delay)
    }

    fn joins(
        &self,
        previous: &ChangeSet,
        changes: &ChangeSet,
        metadata: UpdateMetadata<'_>,
    ) -> bool {
        let adjacent = adjacent(previous, changes);
        self.join_to_event
            .as_ref()
            .map_or(adjacent, |join| join(changes, metadata, adjacent))
    }
}

#[derive(Clone, Debug)]
pub(super) struct Grouping {
    time: Option<u64>,
    selection_event: Option<String>,
}

impl Default for Grouping {
    fn default() -> Self {
        Self {
            time: Some(0),
            selection_event: None,
        }
    }
}

impl Grouping {
    pub fn reset(&mut self) {
        self.time = Some(0);
        self.selection_event = None;
    }

    pub fn isolate(&mut self) {
        // A zero time keeps the previous user event in Commands. An untimed
        // legacy update is already a boundary and stays one.
        if self.time.is_some_and(|time| time != 0) {
            self.reset();
        }
    }

    pub fn record(&mut self, metadata: UpdateMetadata<'_>) {
        self.time = metadata.time;
        self.selection_event = metadata
            .time
            .and(metadata.user_event)
            .filter(|event| in_family(event, "select"))
            .map(str::to_owned);
    }

    pub fn joins_edit(
        &self,
        previous: &Entry,
        changes: &ChangeSet,
        metadata: UpdateMetadata<'_>,
        config: &Config,
    ) -> bool {
        let Some((time, prev_time)) = metadata.time.zip(self.time) else {
            return false;
        };
        !previous.changes.is_empty()
            && metadata.user_event.is_none_or(|event| {
                event.is_empty() || in_family(event, "input.type") || in_family(event, "delete")
            })
            && ((previous.selections_after.is_empty()
                && config.within_delay(time, prev_time)
                && config.joins(&previous.changes, changes, metadata))
                || metadata.user_event == Some("input.type.compose"))
    }

    pub fn joins_selection(
        &self,
        previous: Option<&EditorSelection>,
        incoming: &EditorSelection,
        metadata: UpdateMetadata<'_>,
        config: &Config,
    ) -> bool {
        let Some((time, prev_time)) = metadata.time.zip(self.time) else {
            return false;
        };
        self.selection_event.is_some()
            && metadata.user_event == self.selection_event.as_deref()
            && config.within_delay(time, prev_time)
            && previous.is_some_and(|previous| {
                previous.ranges().len() == incoming.ranges().len()
                    && previous
                        .ranges()
                        .iter()
                        .zip(incoming.ranges())
                        .all(|(a, b)| a.is_empty() == b.is_empty())
            })
    }
}

fn in_family(event: &str, family: &str) -> bool {
    event == family
        || event
            .strip_prefix(family)
            .is_some_and(|suffix| suffix.starts_with('.'))
}

fn adjacent(previous: &ChangeSet, incoming: &ChangeSet) -> bool {
    // The previous edit is stored as an inverse. Compare input ranges in
    // the shared document (after the previous edit and before the new one).
    let mut previous = previous.desc().changed_range_groups().map(|(old, _)| old);
    let mut incoming = incoming.desc().changed_range_groups().map(|(old, _)| old);
    let (mut a, mut b) = (previous.next(), incoming.next());
    while let (Some(left), Some(right)) = (&a, &b) {
        if left.end < right.start {
            a = previous.next();
        } else if right.end < left.start {
            b = incoming.next();
        } else {
            return true;
        }
    }
    false
}
