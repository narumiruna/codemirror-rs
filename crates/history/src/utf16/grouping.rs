//! Runtime-only grouping for the lossless history field.

use codemirror_state::{
    EditError, HistoryIsolation,
    utf16::{ChangeSet, EditorSelection},
};

use super::journal::Entry;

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

impl UpdateMetadata<'_> {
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

#[derive(Clone, Debug, Eq, PartialEq)]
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
        delay: u64,
        join: impl FnOnce(bool) -> Result<bool, EditError>,
    ) -> Result<bool, EditError> {
        let Some((time, prev_time)) = metadata.time.zip(self.time) else {
            return Ok(false);
        };
        if previous.edit.changes.is_empty()
            || metadata.user_event.is_some_and(|event| {
                !event.is_empty() && !in_family(event, "input.type") && !in_family(event, "delete")
            })
        {
            return Ok(false);
        }
        Ok((previous.selections_after().is_empty()
            && within_delay(time, prev_time, delay)
            && join(adjacent(&previous.edit.changes, changes))?)
            || metadata.user_event == Some("input.type.compose"))
    }

    pub fn joins_selection(
        &self,
        previous: Option<&EditorSelection>,
        incoming: &EditorSelection,
        metadata: UpdateMetadata<'_>,
        delay: u64,
    ) -> bool {
        let Some((time, prev_time)) = metadata.time.zip(self.time) else {
            return false;
        };
        self.selection_event.is_some()
            && metadata.user_event == self.selection_event.as_deref()
            && within_delay(time, prev_time, delay)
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

fn within_delay(time: u64, previous: u64, delay: u64) -> bool {
    // Upstream compares signed elapsed time to the delay, strictly.
    time.checked_sub(previous)
        .is_none_or(|elapsed| elapsed < delay)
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
