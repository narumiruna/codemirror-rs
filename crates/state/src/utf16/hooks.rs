//! Hook order and metadata application for lossless transactions.

use std::{fmt, sync::Arc};

use crate::{Annotation, EditError, TransactionCoordinates};

use super::{ChangePermission, ChangeSet, EditorState, StateEffect, TransactionPlan};

pub(super) type ChangeFilterFn =
    dyn Fn(&EditorState, &TransactionPlan) -> ChangePermission + Send + Sync;
pub(super) type FilterFn = dyn Fn(&EditorState, TransactionPlan) -> Result<TransactionFilterResult, EditError>
    + Send
    + Sync;
pub(super) type ExtenderFn =
    dyn Fn(&EditorState, &TransactionPlan) -> TransactionExtension + Send + Sync;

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

impl EditorState {
    pub(super) fn resolve_hooks(
        &self,
        mut plan: TransactionPlan,
        filter: bool,
    ) -> Result<TransactionPlan, EditError> {
        plan.check(self)?;
        plan.stamp();
        if filter {
            plan = self.filter_changes(plan)?;
            for callback in self.config().filters.iter().rev() {
                plan = match (callback.0)(self, plan)? {
                    TransactionFilterResult::Transaction(mut plan) => {
                        plan.check(self)?;
                        plan.stamp();
                        plan
                    }
                    TransactionFilterResult::Specs(specs) => self.resolve_replacement(specs)?,
                };
            }
        }
        self.extend_transaction(plan)
    }

    fn filter_changes(&self, plan: TransactionPlan) -> Result<TransactionPlan, EditError> {
        let mut protected = Vec::new();
        for filter in &self.config().change_filters {
            match (filter.0)(self, &plan) {
                ChangePermission::Allow => {}
                ChangePermission::Reject => return plan.reject_changes(),
                ChangePermission::Protect(ranges) => protected.push(ranges),
            }
        }
        match protected.as_slice() {
            [] => Ok(plan),
            [ranges] => plan.filter_protected(ranges),
            _ => {
                let ranges = plan.changes.join_protected_ranges(protected)?;
                plan.filter_protected(&ranges)
            }
        }
    }

    fn resolve_replacement(
        &self,
        specs: Vec<(TransactionCoordinates, TransactionPlan)>,
    ) -> Result<TransactionPlan, EditError> {
        let mut specs = specs.into_iter();
        let mut first = match specs.next() {
            Some((_, first)) => first,
            None => TransactionPlan::new(ChangeSet::of(self.text().len(), [])?),
        };
        for (coordinates, next) in specs {
            first = first.merge(next, coordinates == TransactionCoordinates::Sequential)?;
        }
        self.resolve_hooks(first, false)
    }

    fn extend_transaction(&self, mut plan: TransactionPlan) -> Result<TransactionPlan, EditError> {
        let mut mapping = None;
        let mut effects: Option<Vec<StateEffect>> = None;
        let mut annotations = Vec::new();
        let mut scroll = false;
        for extender in self.config().extenders.iter().rev() {
            let extra = (extender.0)(self, &plan);
            if extra.effects.is_empty() && extra.annotations.is_empty() && !extra.scroll_into_view {
                continue;
            }
            let previous = effects.as_deref().unwrap_or(&plan.effects);
            if !previous.is_empty() || !extra.effects.is_empty() {
                let mapping = match &mapping {
                    Some(mapping) => mapping,
                    None => mapping.insert(ChangeSet::of(plan.changes.new_length(), [])?),
                };
                let mut mapped = StateEffect::map_all(previous, mapping.desc());
                mapped.extend(StateEffect::map_all(&extra.effects, mapping.desc()));
                effects = Some(mapped);
            }
            annotations.extend(extra.annotations);
            scroll |= extra.scroll_into_view;
        }
        if let Some(effects) = effects {
            plan.effects = effects;
        }
        plan.annotations.extend(annotations);
        plan.scroll_into_view |= scroll;
        Ok(plan)
    }
}
