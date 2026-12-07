use std::sync::{
    Arc, Weak,
    atomic::{AtomicUsize, Ordering},
};

pub(crate) mod clock;
pub(crate) mod scheduler;

use crate::{
    EditError, Transaction as ByteTransaction,
    utf16::{ChangeDesc, ChangeSet, StateEffectType, StateUpdate, TransactionPlan},
};

/// One installed parser and source revision. The weak parent lets a worker
/// verify an adjacent edit without retaining the old document or a chain.
pub(crate) struct Revision {
    timed: bool,
    edit: Option<(Weak<Self>, ChangeDesc)>,
    // Geometry belongs to the pinned parse context, not to the published
    // syntax tree. Selection-only snapshots can share the context.
    viewport_end: AtomicUsize,
}

impl Default for Revision {
    fn default() -> Self {
        Self::new(false)
    }
}

impl Revision {
    pub(crate) fn new(timed: bool) -> Self {
        Self {
            timed,
            edit: None,
            viewport_end: AtomicUsize::new(usize::MAX),
        }
    }

    pub(crate) fn changed(self: &Arc<Self>, changes: &ChangeDesc) -> Arc<Self> {
        Arc::new(Self {
            timed: self.timed,
            edit: Some((Arc::downgrade(self), changes.clone())),
            viewport_end: AtomicUsize::new(self.mapped_view_end(changes)),
        })
    }

    pub(crate) fn report_view_end(&self, end: usize) {
        self.viewport_end.store(end, Ordering::Relaxed);
    }

    fn mapped_view_end(&self, changes: &ChangeDesc) -> usize {
        let reported = self.viewport_end.load(Ordering::Relaxed);
        let end = if reported == usize::MAX {
            3000
        } else {
            reported
        };
        changes
            .map_pos(
                end.min(changes.length()),
                crate::Assoc::After,
                crate::MapMode::Simple,
            )
            .expect("valid viewport end")
    }

    pub(crate) fn edit_target(&self, changes: &ChangeDesc, covered: usize) -> usize {
        if covered == changes.length() {
            changes.new_length()
        } else {
            self.mapped_view_end(changes).max(
                changes
                    .map_pos(covered, crate::Assoc::Before, crate::MapMode::Simple)
                    .expect("valid parse coverage"),
            )
        }
    }

    pub(crate) fn changes_from(&self, parent: &Arc<Self>) -> Option<&ChangeDesc> {
        let (previous, changes) = self.edit.as_ref()?;
        previous.ptr_eq(&Arc::downgrade(parent)).then_some(changes)
    }
}

pub(crate) struct Publication<S> {
    revision: Arc<Revision>,
    syntax: Arc<S>,
}

impl<S: Send + Sync + 'static> Publication<S> {
    pub(crate) fn effect_type() -> StateEffectType<Self> {
        StateEffectType::with_mapping(|value: &Self, changes| {
            changes.is_empty().then(|| Self {
                revision: value.revision.clone(),
                syntax: value.syntax.clone(),
            })
        })
    }

    /// Inspect syntax effects after the caller has checked for text edits
    /// and parser replacements. Neither one can carry a prior publication.
    pub(crate) fn newest<'a>(
        effect_type: &StateEffectType<Self>,
        revision: &Arc<Revision>,
        current: Option<&Arc<S>>,
        update: &'a StateUpdate<'_>,
        key: impl Fn(&S) -> (usize, bool),
    ) -> Option<&'a Arc<S>> {
        update
            .transaction()
            .effects
            .iter()
            .filter_map(|effect| effect.get(effect_type))
            .filter(|ready| Arc::ptr_eq(&ready.revision, revision))
            .map(|ready| &ready.syntax)
            .max_by_key(|syntax| key(syntax))
            .filter(|syntax| current.is_none_or(|old| key(syntax) > key(old)))
    }

    pub(crate) fn plan(
        effect_type: &StateEffectType<Self>,
        ready: (&Arc<Revision>, &Arc<S>),
        current: (Option<&Arc<Revision>>, Option<&Arc<S>>),
        length: usize,
        key: impl Fn(&S) -> (usize, bool),
    ) -> Result<Option<TransactionPlan>, EditError> {
        let (revision, syntax) = ready;
        if !current.0.is_some_and(|old| Arc::ptr_eq(old, revision))
            || current.1.is_some_and(|old| key(syntax) <= key(old))
        {
            return Ok(None);
        }
        let mut plan = TransactionPlan::new(ChangeSet::of(length, [])?);
        plan.effects.push(effect_type.of(Self {
            revision: revision.clone(),
            syntax: syntax.clone(),
        }));
        plan.annotations
            .push(ByteTransaction::add_to_history_annotation().of(false));
        Ok(Some(plan))
    }
}
