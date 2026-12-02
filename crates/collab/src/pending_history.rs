//! Share retained queue prefixes without pinning the live update vector.

use std::{fmt, sync::Arc};

pub(crate) trait PendingUpdate: Clone {
    fn take_origin_histories(self) -> [Option<PendingHistory<Self>>; 2];
}

pub(crate) struct PendingHistory<U: PendingUpdate>(Option<Arc<Entries<U>>>);

enum Entries<U: PendingUpdate> {
    Base(Arc<Vec<U>>),
    Append(PendingHistory<U>, U),
}

impl<U: PendingUpdate> Default for PendingHistory<U> {
    fn default() -> Self {
        Self(None)
    }
}

impl<U: PendingUpdate> Clone for PendingHistory<U> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<U: PendingUpdate> fmt::Debug for PendingHistory<U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingHistory").finish_non_exhaustive()
    }
}

impl<U: PendingUpdate> PendingHistory<U> {
    pub(crate) fn base(pending: &Arc<Vec<U>>) -> Self {
        Self((!pending.is_empty()).then(|| Arc::new(Entries::Base(pending.clone()))))
    }

    pub(crate) fn append(&mut self, update: U) {
        let prefix = Self(self.0.take());
        self.0 = Some(Arc::new(Entries::Append(prefix, update)));
    }

    pub(crate) fn last_append(&self) -> Option<(&Self, &U)> {
        match self.0.as_deref()? {
            Entries::Append(prefix, update) => Some((prefix, update)),
            Entries::Base(_) => None,
        }
    }

    pub(crate) fn updates(&self) -> Vec<U> {
        let mut suffix = Vec::new();
        let mut next = self.0.as_deref();
        while let Some(entries) = next {
            match entries {
                Entries::Append(prefix, update) => {
                    suffix.push(update.clone());
                    next = prefix.0.as_deref();
                }
                Entries::Base(updates) => {
                    suffix.extend(updates.iter().rev().cloned());
                    break;
                }
            }
        }
        suffix.reverse();
        suffix
    }
}

impl<U: PendingUpdate> Drop for PendingHistory<U> {
    fn drop(&mut self) {
        let Some(entries) = self.0.take().and_then(Arc::into_inner) else {
            return;
        };
        // A retained origin can be the last owner of a long history. Release
        // unique prefixes and the origins they own without recursing on them.
        let mut work = Vec::new();
        release_entries(entries, &mut work);
        while let Some(entries) = work.pop() {
            if let Some(entries) = Arc::into_inner(entries) {
                release_entries(entries, &mut work);
            }
        }
    }
}

fn release_entries<U: PendingUpdate>(entries: Entries<U>, work: &mut Vec<Arc<Entries<U>>>) {
    match entries {
        Entries::Append(mut prefix, update) => {
            work.extend(prefix.0.take());
            release_update(update, work);
        }
        Entries::Base(updates) => {
            if let Some(updates) = Arc::into_inner(updates) {
                for update in updates {
                    release_update(update, work);
                }
            }
        }
    }
}

fn release_update<U: PendingUpdate>(update: U, work: &mut Vec<Arc<Entries<U>>>) {
    for mut history in update.take_origin_histories().into_iter().flatten() {
        work.extend(history.0.take());
    }
}
