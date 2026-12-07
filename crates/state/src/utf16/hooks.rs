//! Hook order and metadata application for lossless transactions.

use std::{
    fmt,
    sync::{Arc, LazyLock},
};

use crate::{Annotation, EditError, TransactionCoordinates};

use super::{
    ChangePermission, ChangeSet, EditorState, EffectMapping, Facet, PreparedTransaction,
    StateEffect, TransactionPlan,
};

use super::numeric;
type NumberChange = dyn Fn(&numeric::PreparedTransaction<'_>) -> Result<ChangePermission<f64>, numeric::Error>
    + Send
    + Sync;
type NumberFilter = dyn Fn(
        &numeric::PreparedTransaction<'_>,
    ) -> Result<CandidateFilterResult<numeric::TransactionPlan>, numeric::Error>
    + Send
    + Sync;
type NumberExtend = dyn Fn(&numeric::PreparedTransaction<'_>) -> Result<Option<TransactionExtension>, numeric::Error>
    + Send
    + Sync;

pub(super) type AdjustAnnotations<'a> = dyn Fn(&ChangeSet, &mut [Annotation]) + 'a;
type ChangeFilterFn =
    dyn Fn(&PreparedTransaction<'_>) -> Result<ChangePermission, EditError> + Send + Sync;
pub(super) type FilterFn = dyn Fn(&EditorState, TransactionPlan) -> Result<TransactionFilterResult, EditError>
    + Send
    + Sync;
pub(super) type CandidateFilterFn =
    dyn Fn(&PreparedTransaction<'_>) -> Result<CandidateFilterResult, EditError> + Send + Sync;
type ExtenderFn = dyn Fn(&PreparedTransaction<'_>) -> Result<Option<TransactionExtension>, EditError>
    + Send
    + Sync;

/// Change filters for the next transaction, in extension precedence order.
/// Add fixed inputs with [`Facet::of`], or compute inputs from state.
/// A transaction uses the starting state's inputs, even if it changes them.
pub static CHANGE_FILTER: LazyLock<Facet<ChangeFilter, Vec<ChangeFilter>>> =
    LazyLock::new(hook_facet);

/// Transaction filters for the next transaction, in reverse extension order.
/// Like [`CHANGE_FILTER`], this uses the starting state's inputs.
pub static TRANSACTION_FILTER: LazyLock<Facet<TransactionFilter, Vec<TransactionFilter>>> =
    LazyLock::new(hook_facet);

/// Metadata hooks from the starting state. They run in reverse extension
/// order, even when a spec disables filtering.
pub static TRANSACTION_EXTENDER: LazyLock<Facet<TransactionExtender, Vec<TransactionExtender>>> =
    LazyLock::new(hook_facet);

fn hook_facet<T: Clone + Eq + Send + Sync + 'static>() -> Facet<T, Vec<T>> {
    Facet::collect_by(PartialEq::eq)
}

/// Decide which changes to accept before transaction filters run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangeFilter(Callback<ChangeFilterFn>, Option<Callback<NumberChange>>);

impl ChangeFilter {
    /// Inspect the candidate without changing it. Its result is evaluated only on request.
    pub fn new(
        filter: impl Fn(&PreparedTransaction<'_>) -> Result<ChangePermission, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Callback(Arc::new(filter)), None)
    }
    pub fn new_numeric(
        filter: impl Fn(
            &numeric::PreparedTransaction<'_>,
        ) -> Result<ChangePermission<f64>, numeric::Error>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let f: Arc<NumberChange> = Arc::new(filter);
        let number = Some(Callback(f.clone()));
        Self(
            Callback(Arc::new(move |tr| {
                Ok(match f(&numeric::PreparedTransaction::from_unit(tr))? {
                    ChangePermission::Allow => ChangePermission::Allow,
                    ChangePermission::Reject => ChangePermission::Reject,
                    ChangePermission::Protect(rs) => ChangePermission::Protect(
                        rs.into_iter()
                            .map(|r| Ok(numeric::index(r.start)?..numeric::index(r.end)?))
                            .collect::<Result<Vec<_>, EditError>>()?,
                    ),
                })
            })),
            number,
        )
    }
    pub(super) fn number(
        &self,
        tr: &numeric::PreparedTransaction<'_>,
    ) -> Result<ChangePermission<f64>, numeric::Error> {
        if let Some(f) = &self.1 {
            return (f.0)(tr);
        }
        Ok(match (self.0.0)(tr.unit()?)? {
            ChangePermission::Allow => ChangePermission::Allow,
            ChangePermission::Reject => ChangePermission::Reject,
            ChangePermission::Protect(rs) => ChangePermission::Protect(
                rs.into_iter()
                    .map(|r| r.start as f64..r.end as f64)
                    .collect(),
            ),
        })
    }
}

/// Keep or replace the filtered transaction candidate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransactionFilter(pub(super) TransactionFilterKind);

impl TransactionFilter {
    /// Use a callback that reads the candidate and returns a filter decision.
    pub fn new(
        filter: impl Fn(&PreparedTransaction<'_>) -> Result<CandidateFilterResult, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(TransactionFilterKind::Candidate(Callback(Arc::new(filter))))
    }
    pub fn new_numeric(
        filter: impl Fn(
            &numeric::PreparedTransaction<'_>,
        )
            -> Result<CandidateFilterResult<numeric::TransactionPlan>, numeric::Error>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(TransactionFilterKind::Number(Callback(Arc::new(filter))))
    }
    pub(super) fn number(
        &self,
        tr: &numeric::PreparedTransaction<'_>,
    ) -> Result<CandidateFilterResult<numeric::TransactionPlan>, numeric::Error> {
        match &self.0 {
            TransactionFilterKind::Number(f) => (f.0)(tr),
            TransactionFilterKind::Candidate(f) => {
                Ok((f.0)(tr.unit()?)?.map(|p| Ok::<_, numeric::Error>((&p).into()))?)
            }
            TransactionFilterKind::Draft(f) => {
                let tr = tr.unit()?;
                Ok(match (f.0)(tr.start(), tr.plan().clone())? {
                    TransactionFilterResult::Transaction(p) => {
                        CandidateFilterResult::Replace((&p).into())
                    }
                    TransactionFilterResult::Specs(specs) => CandidateFilterResult::Specs(
                        specs.into_iter().map(|(k, p)| (k, (&p).into())).collect(),
                    ),
                })
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum TransactionFilterKind {
    Number(Callback<NumberFilter>),
    Draft(Callback<FilterFn>),
    Candidate(Callback<CandidateFilterFn>),
}

/// Optionally add metadata to the final candidate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransactionExtender(Callback<ExtenderFn>, Option<Callback<NumberExtend>>);

impl TransactionExtender {
    /// Return `None` to keep the candidate, or `Some` to create a new one with
    /// the supplied metadata. An explicit empty addition still creates a new candidate.
    pub fn new(
        extend: impl Fn(&PreparedTransaction<'_>) -> Result<Option<TransactionExtension>, EditError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Callback(Arc::new(extend)), None)
    }
    pub fn new_numeric(
        extend: impl Fn(
            &numeric::PreparedTransaction<'_>,
        ) -> Result<Option<TransactionExtension>, numeric::Error>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let f: Arc<NumberExtend> = Arc::new(extend);
        let number = Some(Callback(f.clone()));
        Self(
            Callback(Arc::new(move |tr| {
                Ok(f(&numeric::PreparedTransaction::from_unit(tr))?)
            })),
            number,
        )
    }
    pub(super) fn number(
        &self,
        tr: &numeric::PreparedTransaction<'_>,
    ) -> Result<Option<TransactionExtension>, numeric::Error> {
        match &self.1 {
            Some(f) => (f.0)(tr),
            None => Ok((self.0.0)(tr.unit()?)?),
        }
    }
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
pub enum CandidateFilterResult<P = TransactionPlan> {
    /// Continue with the same candidate and any cached result.
    Keep,
    /// Continue with a new candidate. Check it against the starting state
    /// without rerunning filters, even if it is equal to the old plan.
    Replace(P),
    /// Combine fresh plans as in [`TransactionFilterResult::Specs`].
    Specs(Vec<(TransactionCoordinates, P)>),
}
impl<P> CandidateFilterResult<P> {
    fn map<T, E>(self, f: impl Fn(P) -> Result<T, E>) -> Result<CandidateFilterResult<T>, E> {
        Ok(match self {
            Self::Keep => CandidateFilterResult::Keep,
            Self::Replace(p) => CandidateFilterResult::Replace(f(p)?),
            Self::Specs(v) => CandidateFilterResult::Specs(
                v.into_iter()
                    .map(|(k, p)| Ok((k, f(p)?)))
                    .collect::<Result<_, E>>()?,
            ),
        })
    }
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
            for hook in self.facet(&TRANSACTION_FILTER)?.iter().rev() {
                candidate = match &hook.0 {
                    TransactionFilterKind::Draft(callback) => {
                        match (callback.0)(self, candidate.into_plan())? {
                            TransactionFilterResult::Transaction(plan) => {
                                self.checked_candidate(plan, adjust)?
                            }
                            TransactionFilterResult::Specs(specs) => {
                                self.resolve_replacement(specs, adjust)?
                            }
                        }
                    }
                    kind => match match kind {
                        TransactionFilterKind::Candidate(callback) => (callback.0)(&candidate)?,
                        TransactionFilterKind::Number(callback) => {
                            (callback.0)(&numeric::PreparedTransaction::from_unit(&candidate))?
                                .map(|p| p.as_unit())?
                        }
                        TransactionFilterKind::Draft(_) => unreachable!(),
                    } {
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
        for ChangeFilter(Callback(filter), _) in start.facet(&CHANGE_FILTER)?.iter() {
            match filter(&candidate)? {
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
        for TransactionExtender(Callback(extend), _) in
            start.facet(&TRANSACTION_EXTENDER)?.iter().rev()
        {
            let Some(extra) = extend(&candidate)? else {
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
