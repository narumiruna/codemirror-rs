//! Hook order and metadata application for lossless transactions.

use std::{fmt, sync::Arc};

use crate::{Annotation, EditError, TransactionCoordinates};

use super::{
    ChangePermission, ChangeSet, EditorState, EffectMapping, PreparedTransaction, StateEffect,
    TransactionPlan,
};

pub(super) type AdjustAnnotations<'a> = dyn Fn(&ChangeSet, &mut [Annotation]) + 'a;
pub(super) type ChangeFilterFn =
    dyn Fn(&EditorState, &TransactionPlan) -> ChangePermission + Send + Sync;
pub(super) type CandidateChangeFilterFn =
    dyn Fn(&PreparedTransaction<'_>) -> Result<ChangePermission, EditError> + Send + Sync;
pub(super) type FilterFn = dyn Fn(&EditorState, TransactionPlan) -> Result<TransactionFilterResult, EditError>
    + Send
    + Sync;
pub(super) type ExtenderFn =
    dyn Fn(&EditorState, &TransactionPlan) -> TransactionExtension + Send + Sync;
pub(super) type CandidateFilterFn =
    dyn Fn(&PreparedTransaction<'_>) -> Result<CandidateFilterResult, EditError> + Send + Sync;
pub(super) type CandidateExtenderFn = dyn Fn(&PreparedTransaction<'_>) -> Result<Option<TransactionExtension>, EditError>
    + Send
    + Sync;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ChangeFilter {
    Draft(Callback<ChangeFilterFn>),
    Candidate(Callback<CandidateChangeFilterFn>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Filter {
    Draft(Callback<FilterFn>),
    Candidate(Callback<CandidateFilterFn>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Extender {
    Draft(Callback<ExtenderFn>),
    Candidate(Callback<CandidateExtenderFn>),
}

pub(super) struct Callback<T: ?Sized>(pub Arc<T>);

impl<T: ?Sized> Clone for Callback<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: ?Sized> PartialEq for Callback<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: ?Sized> Eq for Callback<T> {}

impl<T: ?Sized> fmt::Debug for Callback<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Callback(..)")
    }
}

/// Add metadata without replacing the accepted changes or selection.
#[derive(Debug, Default)]
pub struct TransactionExtension {
    pub effects: Vec<StateEffect>,
    pub annotations: Vec<Annotation>,
    pub scroll_into_view: bool,
}

impl TransactionExtension {
    pub(super) fn is_empty(&self) -> bool {
        self.effects.is_empty() && self.annotations.is_empty() && !self.scroll_into_view
    }
}

/// The candidate for the next transaction filter.
#[derive(Debug)]
pub enum TransactionFilterResult {
    /// Pass a concrete plan directly to the next filter.
    Transaction(TransactionPlan),
    /// Combine fresh prepared plans against the start state. Extenders run
    /// on the replacement before the next filter and after the filter pass.
    /// Change filters do not run again.
    Specs(Vec<(TransactionCoordinates, TransactionPlan)>),
}

/// The decision of a read-only transaction filter.
#[derive(Debug)]
pub enum CandidateFilterResult {
    /// Continue with the same candidate and any cached result.
    Keep,
    /// Continue with a new candidate. Check it against the starting state
    /// without rerunning filters, even if it is equal to the old plan.
    Replace(TransactionPlan),
    /// Combine fresh plans as in [`TransactionFilterResult::Specs`].
    Specs(Vec<(TransactionCoordinates, TransactionPlan)>),
}

impl EditorState {
    fn checked_candidate(
        &self,
        mut plan: TransactionPlan,
        adjust: &AdjustAnnotations<'_>,
    ) -> Result<PreparedTransaction<'_>, EditError> {
        plan.check(self)?;
        adjust(&plan.changes, &mut plan.annotations);
        plan.stamp();
        Ok(PreparedTransaction::new(self, plan))
    }

    pub(super) fn resolve_hooks(
        &self,
        plan: TransactionPlan,
        filter: bool,
        adjust: &AdjustAnnotations<'_>,
    ) -> Result<PreparedTransaction<'_>, EditError> {
        let mut candidate = self.checked_candidate(plan, adjust)?;
        if filter {
            candidate = Self::filter_changes(candidate, adjust)?;
            for hook in self.config().filters.iter().rev() {
                candidate = match hook {
                    Filter::Draft(callback) => match (callback.0)(self, candidate.into_plan())? {
                        TransactionFilterResult::Transaction(plan) => {
                            self.checked_candidate(plan, adjust)?
                        }
                        TransactionFilterResult::Specs(specs) => {
                            self.resolve_replacement(specs, adjust)?
                        }
                    },
                    Filter::Candidate(callback) => match (callback.0)(&candidate)? {
                        CandidateFilterResult::Keep => candidate,
                        CandidateFilterResult::Replace(plan) => {
                            self.checked_candidate(plan, adjust)?
                        }
                        CandidateFilterResult::Specs(specs) => {
                            self.resolve_replacement(specs, adjust)?
                        }
                    },
                };
            }
        }
        Self::extend_transaction(candidate, adjust)
    }

    fn filter_changes<'a>(
        candidate: PreparedTransaction<'a>,
        adjust: &AdjustAnnotations<'_>,
    ) -> Result<PreparedTransaction<'a>, EditError> {
        let start = candidate.start();
        let mut protected = Vec::new();
        for filter in &start.config().change_filters {
            let permission = match filter {
                ChangeFilter::Draft(callback) => (callback.0)(start, candidate.plan()),
                ChangeFilter::Candidate(callback) => (callback.0)(&candidate)?,
            };
            match permission {
                ChangePermission::Allow => {}
                ChangePermission::Reject => {
                    let plan = candidate.into_plan().reject_changes()?;
                    return start.checked_candidate(plan, adjust);
                }
                ChangePermission::Protect(ranges) => protected.push(ranges),
            }
        }
        let plan = match protected.as_slice() {
            [] => return Ok(candidate),
            [ranges] => candidate.into_plan().filter_protected(ranges)?,
            _ => {
                let plan = candidate.into_plan();
                let ranges = plan.changes.join_protected_ranges(protected)?;
                plan.filter_protected(&ranges)?
            }
        };
        start.checked_candidate(plan, adjust)
    }

    fn resolve_replacement(
        &self,
        specs: Vec<(TransactionCoordinates, TransactionPlan)>,
        adjust: &AdjustAnnotations<'_>,
    ) -> Result<PreparedTransaction<'_>, EditError> {
        let mut specs = specs.into_iter();
        let mut first = match specs.next() {
            Some((_, first)) => first,
            None => TransactionPlan::new(ChangeSet::of(self.text().len(), [])?),
        };
        for (coordinates, next) in specs {
            first = first.merge(next, coordinates == TransactionCoordinates::Sequential)?;
        }
        self.resolve_hooks(first, false, adjust)
    }

    fn extend_transaction<'a>(
        candidate: PreparedTransaction<'a>,
        adjust: &AdjustAnnotations<'_>,
    ) -> Result<PreparedTransaction<'a>, EditError> {
        let start = candidate.start();
        let plan = candidate.plan();
        let mut mapping = None;
        let mut effects: Option<Vec<StateEffect>> = None;
        let mut annotations = Vec::new();
        let mut scroll = false;
        let mut extended = false;
        for extender in start.config().extenders.iter().rev() {
            let extra = match extender {
                Extender::Draft(callback) => {
                    let extra = (callback.0)(start, plan);
                    (!extra.is_empty()).then_some(extra)
                }
                Extender::Candidate(callback) => (callback.0)(&candidate)?,
            };
            let Some(extra) = extra else {
                continue;
            };
            extended = true;
            let previous = effects.as_deref().unwrap_or(&plan.effects);
            if !previous.is_empty() || !extra.effects.is_empty() {
                let mapping = match &mapping {
                    Some(mapping) => mapping,
                    None => mapping.insert(ChangeSet::of(plan.changes.new_length(), [])?),
                };
                let mapping = EffectMapping::Full(mapping);
                let mut mapped = mapping.map_effects(previous);
                mapped.extend(mapping.map_effects(&extra.effects));
                effects = Some(mapped);
            }
            annotations.extend(extra.annotations);
            scroll |= extra.scroll_into_view;
        }
        if !extended {
            return Ok(candidate);
        }
        let mut plan = candidate.into_plan();
        if let Some(effects) = effects {
            plan.effects = effects;
        }
        plan.annotations.extend(annotations);
        plan.scroll_into_view |= scroll;
        start.checked_candidate(plan, adjust)
    }
}
