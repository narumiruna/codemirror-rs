//! Configuration hooks for changing a transaction before it is applied.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Annotation, ChangeDesc, EditError, EditorState, Extension, Facet, StateEffect,
    TRANSACTION_DRAFT_SCOPES, TRANSACTION_TIMESTAMPS, Text, Transaction, TransactionCoordinates,
};

/// Which old-document ranges a transaction is allowed to change.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ChangePermission {
    #[default]
    Allow,
    /// Replace the changes with an empty set bound to the start document's byte length.
    Reject,
    /// Keep edits outside these ranges. Bind the resulting set to the start
    /// document's byte length, even when the list or the resulting set is empty.
    Protect(Vec<Range<usize>>),
}

/// Metadata that an extender can add without changing the document or selection.
#[derive(Debug, Default)]
pub struct TransactionExtension {
    pub effects: Vec<StateEffect>,
    pub annotations: Vec<Annotation>,
    pub scroll_into_view: bool,
}

/// The result of a transaction filter that can return fresh specs.
#[derive(Debug)]
pub enum TransactionFilterResult {
    /// Pass a concrete transaction to the next filter without another extender pass.
    Transaction(Transaction),
    /// Discard the candidate and resolve these specs against the start state.
    /// An empty list replaces the candidate with a transaction with no changes
    /// or metadata. Extenders run on the replacement before the next filter.
    Specs(Vec<(TransactionCoordinates, Transaction)>),
}

type ChangeFilter = Arc<dyn Fn(&EditorState, &Transaction) -> ChangePermission + Send + Sync>;
type Filter = Arc<
    dyn Fn(&EditorState, Transaction) -> Result<TransactionFilterResult, EditError> + Send + Sync,
>;
type Extender = Arc<dyn Fn(&EditorState, &Transaction) -> TransactionExtension + Send + Sync>;
type List<T> = Facet<T, Vec<T>>;

static CHANGE_FILTERS: LazyLock<List<ChangeFilter>> = LazyLock::new(Facet::collect);
static FILTERS: LazyLock<List<Filter>> = LazyLock::new(Facet::collect);
static EXTENDERS: LazyLock<List<Extender>> = LazyLock::new(Facet::collect);

/// Register a change filter. Insertions at a protected range's endpoints are allowed.
/// Touching ranges in a single protection list keep their shared endpoint.
/// If two or more filters return [`ChangePermission::Protect`], join touching
/// ranges before filtering the changes. A zero-width range blocks no bytes,
/// but can split a replacement's change description at that offset.
/// An empty protection list counts; it removes no edits, but effects still
/// map through the resulting change description. Filtering with a protection
/// list joins accepted insertion sections at the same offset. The next filter
/// or extender receives a change set bound to the start document's byte length.
/// [`ChangePermission::Allow`] alone does not map effects or bind raw changes.
pub fn change_filter(
    filter: impl Fn(&EditorState, &Transaction) -> ChangePermission + Send + Sync + 'static,
) -> Extension {
    CHANGE_FILTERS.of(Arc::new(filter))
}

/// Register a hook that can replace the proposed transaction. Later hooks run first.
pub fn transaction_filter(
    filter: impl Fn(&EditorState, Transaction) -> Result<Transaction, EditError> + Send + Sync + 'static,
) -> Extension {
    transaction_spec_filter(move |state, transaction| {
        filter(state, transaction).map(TransactionFilterResult::Transaction)
    })
}

/// Register a transaction filter that can return a concrete transaction or
/// fresh specs. All transaction filters share one precedence order. When a
/// filter returns specs, change filters and earlier steps of the transaction
/// filter loop do not run again. Extenders run on the replacement, and still
/// run after the remaining filters complete.
pub fn transaction_spec_filter(
    filter: impl Fn(&EditorState, Transaction) -> Result<TransactionFilterResult, EditError>
    + Send
    + Sync
    + 'static,
) -> Extension {
    FILTERS.of(Arc::new(filter))
}

/// Register a hook that adds metadata after filtering, even when filtering is disabled.
///
/// In each pass, all extenders read the same transaction without additions
/// from other extenders in that pass. When an extender returns an effect,
/// annotation, or scroll request, map the accumulated effects and then the
/// new effects through an empty description of the new document.
pub fn transaction_extender(
    extend: impl Fn(&EditorState, &Transaction) -> TransactionExtension + Send + Sync + 'static,
) -> Extension {
    EXTENDERS.of(Arc::new(extend))
}

impl EditorState {
    /// Resolve the transaction filters and extenders without changing the state.
    pub fn filter_transaction(&self, transaction: Transaction) -> Result<Transaction, EditError> {
        self.filter_transaction_with_draft_policy(transaction, false)
    }

    /// Resolve one standalone collaboration transaction. Bind and time-stamp each
    /// draft, including concrete filter replacements, before the next hook.
    #[doc(hidden)]
    pub fn resolve_collab_transaction(&self, draft: Transaction) -> Result<Transaction, EditError> {
        let draft = self.combine_transaction_specs([(TransactionCoordinates::Original, draft)])?;
        self.filter_transaction_with_draft_policy(draft, true)
    }

    fn filter_transaction_with_draft_policy(
        &self,
        mut transaction: Transaction,
        prepare_drafts: bool,
    ) -> Result<Transaction, EditError> {
        if !self.extensions.active() {
            return Ok(transaction);
        }

        let context = self.context();
        let source = self.text();
        let bind = *context.facet(&TRANSACTION_DRAFT_SCOPES)? || prepare_drafts;
        let stamp = *context.facet(&TRANSACTION_TIMESTAMPS)? || prepare_drafts;
        let prepare = |mut draft: Transaction| -> Result<Transaction, EditError> {
            draft.check_candidate(source)?;
            if bind {
                draft.changes = draft.changes.bind_length(source.len());
            }
            Ok(if stamp {
                draft.with_default_time()
            } else {
                draft
            })
        };
        transaction = prepare(transaction)?;
        if !transaction.unfiltered {
            let mut protected = Vec::new();
            let mut range_lists = 0;
            let mut rejected = false;
            for filter in context.facet(&CHANGE_FILTERS)?.iter() {
                match filter(self, &transaction) {
                    ChangePermission::Allow => {}
                    ChangePermission::Reject => {
                        rejected = true;
                        break;
                    }
                    ChangePermission::Protect(ranges) => {
                        range_lists += 1;
                        protected.extend(ranges);
                    }
                }
            }
            if rejected || range_lists > 0 {
                transaction =
                    filter_changes(transaction, source, rejected, protected, range_lists > 1)?;
            }
            for filter in context.facet(&FILTERS)?.iter().rev() {
                transaction = match filter(self, transaction)? {
                    TransactionFilterResult::Transaction(transaction) => prepare(transaction)?,
                    TransactionFilterResult::Specs(specs) => {
                        self.extend_transaction(self.combine_transaction_specs(specs)?)?
                    }
                };
            }
        }
        self.extend_transaction(transaction)
    }

    fn extend_transaction(&self, mut transaction: Transaction) -> Result<Transaction, EditError> {
        let mut mapping = None;
        let mut effects: Option<Vec<StateEffect>> = None;
        let mut annotations = Vec::new();
        let mut scroll = false;
        for extend in self.context().facet(&EXTENDERS)?.iter().rev() {
            let extra = extend(self, &transaction);
            if extra.effects.is_empty() && extra.annotations.is_empty() && !extra.scroll_into_view {
                continue;
            }
            let previous = effects.as_deref().unwrap_or(&transaction.effects);
            if !previous.is_empty() || !extra.effects.is_empty() {
                let mapping = match &mapping {
                    Some(mapping) => mapping,
                    None => {
                        let length = transaction.changes.desc(self.text().len())?.new_length();
                        mapping.insert(ChangeDesc::new(length, Vec::new())?)
                    }
                };
                let mut mapped = StateEffect::map_all(previous, mapping);
                mapped.extend(StateEffect::map_all(&extra.effects, mapping));
                effects = Some(mapped);
            }
            annotations.extend(extra.annotations);
            scroll |= extra.scroll_into_view;
        }
        if let Some(effects) = effects {
            transaction.effects = effects;
        }
        transaction.annotations.extend(annotations);
        transaction.scroll_into_view |= scroll;
        Ok(transaction)
    }
}

fn filter_changes(
    mut transaction: Transaction,
    source: &Text,
    rejected: bool,
    protected: Vec<Range<usize>>,
    merge_touching: bool,
) -> Result<Transaction, EditError> {
    let back = if rejected {
        let all = std::mem::replace(
            &mut transaction.changes,
            crate::ChangeSet::default().bind_length(source.len()),
        );
        all.desc(source.len())?.inverted()
    } else {
        let protected = normalize_ranges(source, protected, merge_touching)?;
        let all = std::mem::take(&mut transaction.changes);
        let (allowed, denied) = all.split_protected(source.len(), &protected)?;
        let back = denied.map(&allowed.desc(source.len())?, false)?.inverted();
        transaction.changes = allowed;
        back
    };
    transaction.selection = transaction
        .selection
        .map(|selection| selection.map_desc(&back))
        .transpose()?;
    transaction.effects = StateEffect::map_all(&transaction.effects, &back);
    Ok(transaction)
}

fn normalize_ranges(
    source: &Text,
    mut ranges: Vec<Range<usize>>,
    merge_touching: bool,
) -> Result<Vec<Range<usize>>, EditError> {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if !source.is_valid_range(range.clone()) {
            return Err(EditError::InvalidRange);
        }
        if let Some(previous) = merged.last_mut()
            && (previous.end > range.start || merge_touching && previous.end == range.start)
        {
            previous.end = previous.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    Ok(merged)
}
