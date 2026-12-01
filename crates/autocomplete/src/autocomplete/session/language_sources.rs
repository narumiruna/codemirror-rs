use std::sync::Arc;

use crate::{Assoc, EditorState, LanguageData, line_projection::splits_crlf};

use super::{CompletionItem, CompletionQuery, ListSource, SourceId, SourceResult};

/// A synchronous `autocomplete` language-data callback. The state and position
/// are from the request snapshot, not from the current view.
pub type StateCompletionSource =
    Arc<dyn Fn(&EditorState, usize, bool) -> Option<SourceResult> + Send + Sync>;

type Function = fn(&EditorState, usize, bool) -> Option<SourceResult>;

enum Value {
    Callback(StateCompletionSource),
    Function(Function),
    Items(Arc<[CompletionItem]>),
    Labels(&'static [&'static str]),
}

impl Value {
    fn from_row(data: &LanguageData) -> Option<Self> {
        const NAME: &str = "autocomplete";
        if let Some(callback) = data.get::<StateCompletionSource>(NAME) {
            Some(Self::Callback(Arc::clone(callback)))
        } else if let Some(function) = data.get::<Function>(NAME) {
            Some(Self::Function(*function))
        } else if let Some(options) = data.get::<Arc<[CompletionItem]>>(NAME) {
            Some(Self::Items(Arc::clone(options)))
        } else {
            data.get::<&[&str]>(NAME).map(|labels| Self::Labels(labels))
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Callback(a), Self::Callback(b)) => Arc::ptr_eq(a, b),
            (Self::Function(a), Self::Function(b)) => std::ptr::fn_addr_eq(*a, *b),
            (Self::Items(a), Self::Items(b)) => Arc::ptr_eq(a, b),
            (Self::Labels(a), Self::Labels(b)) => std::ptr::eq(*a, *b),
            _ => false,
        }
    }

    fn list(&self) -> Result<Option<ListSource>, regex::Error> {
        match self {
            Self::Items(items) => ListSource::new(Arc::clone(items)).map(Some),
            Self::Labels(labels) => ListSource::new(
                labels
                    .iter()
                    .map(|label| CompletionItem::new(*label))
                    .collect::<Vec<_>>(),
            )
            .map(Some),
            _ => Ok(None),
        }
    }
}

struct Registered {
    id: SourceId,
    value: Value,
    list: Option<ListSource>,
}

/// Resolve synchronous sources from an editor's positional `autocomplete` data.
/// Use one registry for the language-data providers of one completion session.
/// The host still owns query scheduling, result acceptance, and the popup.
#[derive(Default)]
pub struct LanguageCompletionSources {
    next: u64,
    registered: Vec<Registered>,
}

impl LanguageCompletionSources {
    /// Read the preceding language at `position`. Retain IDs and compiled
    /// sources for unchanged values, in the data's current precedence order.
    /// Identical registrations occupy one slot, at the first occurrence.
    /// Accept shared callbacks, function pointers, `Arc<[CompletionItem]>`,
    /// and static label slices. Skip unsupported values or invalid lists.
    /// Pass [`Self::source_ids`] to the session after refreshing.
    pub fn refresh(&mut self, state: &EditorState, position: usize) {
        let mut old = std::mem::take(&mut self.registered);
        if splits_crlf(state.text().as_str(), position) {
            return;
        }
        for value in state
            .language_data_objects(position, Assoc::Before)
            .iter()
            .filter_map(|row| Value::from_row(row))
        {
            if self.registered.iter().any(|entry| entry.value.same(&value)) {
                continue;
            }
            if let Some(index) = old.iter().position(|entry| entry.value.same(&value)) {
                self.registered.push(old.swap_remove(index));
            } else if let Ok(list) = value.list() {
                let id = SourceId(self.next);
                self.next = self
                    .next
                    .checked_add(1)
                    .expect("completion source IDs exhausted");
                self.registered.push(Registered { id, value, list });
            }
        }
    }

    /// Get the current provider IDs. A provider that returns no result still
    /// has a slot. Do not combine IDs from independent registries.
    pub fn source_ids(&self) -> impl ExactSizeIterator<Item = SourceId> + '_ {
        self.registered.iter().map(|entry| entry.id)
    }

    /// Run a current provider on the immutable request. Return `None` for an
    /// unknown, removed, or canceled provider.
    pub fn complete(&self, query: &CompletionQuery) -> Option<SourceResult> {
        if query.is_cancelled() || splits_crlf(query.state().text().as_str(), query.position) {
            return None;
        }
        let entry = self
            .registered
            .iter()
            .find(|entry| entry.id == query.source())?;
        match &entry.value {
            Value::Callback(callback) => callback(query.state(), query.position, query.explicit),
            Value::Function(function) => function(query.state(), query.position, query.explicit),
            Value::Items(_) | Value::Labels(_) => entry.list.as_ref()?.complete(query),
        }
    }
}
