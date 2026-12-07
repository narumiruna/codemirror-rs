//! Synchronous package dispatch and the separate checked pair preflight.
use std::cell::RefCell;

use super::super::pane::SET;
use super::{Chunk, Editor, LiveView, Pair, Published, Side, effect_step};
use crate::{
    ConfigurationError, EditError,
    utf16::{ChangeSet, EditorState, PreparedTransaction, Text, TransactionSpec},
    view::utf16::{EditorView, PendingViewUpdate, TransactionStep},
};

// Filters may read this value while preparing the second transaction. Restore
// the committed value if a hook fails (also on unwind), without notifying views.
struct Staged<'a, T> {
    cell: &'a RefCell<T>,
    old: Option<T>,
}
impl<'a, T> Staged<'a, T> {
    fn new(cell: &'a RefCell<T>, next: T) -> Self {
        Self {
            cell,
            old: Some(cell.replace(next)),
        }
    }
    fn commit(mut self) {
        self.old = None;
    }
}
impl<T> Drop for Staged<'_, T> {
    fn drop(&mut self) {
        if let Some(old) = self.old.take() {
            self.cell.replace(old);
        }
    }
}

impl LiveView {
    fn update_candidate(
        &self,
        prefix: Vec<TransactionStep>,
        candidate: PreparedTransaction<'_>,
    ) -> Result<(), EditError> {
        let update =
            EditorView::update_candidate_deferred(&self.native, prefix, candidate, |state| {
                self.state.replace(state.clone());
            })?;
        update.notify(|| self.state.borrow().clone());
        Ok(())
    }

    fn update(&self, steps: Vec<TransactionStep>) -> Result<(), EditError> {
        let mut native = self
            .native
            .try_borrow_mut()
            .map_err(|_| ConfigurationError::DependencyCycle)?;
        let update = self.accept(&mut native, steps)?;
        drop(native);
        if let Some(update) = update {
            update.notify(|| self.state.borrow().clone());
        }
        Ok(())
    }

    fn publish(&self, view: &mut EditorView, steps: Vec<TransactionStep>) -> Result<(), EditError> {
        if let Some(update) = self.accept(view, steps)? {
            update.notify(|| self.state.borrow().clone());
        }
        Ok(())
    }

    fn accept(
        &self,
        view: &mut EditorView,
        steps: Vec<TransactionStep>,
    ) -> Result<Option<PendingViewUpdate>, EditError> {
        if let Some(last) = steps.last() {
            *self.state.borrow_mut() = last.transaction().state.clone();
        }
        let result = view.update_deferred(steps);
        *self.state.borrow_mut() = view.state().clone();
        result
    }
}

impl Pair {
    fn peer(&self, side: Side) -> &LiveView {
        &self.views[usize::from(side == Side::A)]
    }

    fn publish_changes(
        &self,
        side: Side,
        doc: &Text,
        changes: &ChangeSet,
    ) -> Result<(), EditError> {
        drop(
            self.writing
                .try_borrow()
                .map_err(|_| ConfigurationError::DependencyCycle)?,
        );
        let next = self.changed(side, doc, changes)?;
        self.published.replace(next);
        Ok(())
    }

    fn changed(&self, side: Side, doc: &Text, changes: &ChangeSet) -> Result<Published, EditError> {
        let peer = self.peer(side).state.borrow().clone();
        let docs = if side == Side::A {
            [doc, peer.text()]
        } else {
            [peer.text(), doc]
        };
        let policy = self.policy.borrow().clone();
        let old = self.published.borrow().raw.clone();
        let raw = policy
            .with_stock_options(|opts| Chunk::update(&old, docs, side, changes.desc(), opts))?;
        Ok(Published::new(raw, Some(&self.published.borrow())))
    }
}

impl Editor {
    /// Dispatch in package order. A later filter error does not undo an earlier publication.
    pub fn dispatch(&self, specs: &[TransactionSpec<'_>]) -> Result<(), EditError> {
        // Checked publication reserves its native view before running filters.
        // A stock call from one of those hooks cannot re-enter the reservation.
        if self
            .pair
            .as_ref()
            .is_some_and(|(_, p)| p.writing.try_borrow().is_err())
            && self.view.native.try_borrow().is_err()
        {
            return Err(ConfigurationError::DependencyCycle.into());
        }
        let start = self.state();
        let candidate = start.prepare_transaction(specs)?;
        if let Some((side, pair)) = &self.pair
            && !candidate.plan().changes.is_empty()
        {
            // newDoc does not force result fields. They observe the new pair array.
            pair.publish_changes(*side, candidate.new_doc()?, &candidate.plan().changes)?;
            self.update_panes(pair, *side, vec![TransactionStep::apply(candidate)?])
        } else {
            self.view.update_candidate(Vec::new(), candidate)
        }
    }

    /// Check both publication transactions before notifying either pane.
    pub fn dispatch_atomic(&self, specs: &[TransactionSpec<'_>]) -> Result<(), EditError> {
        self.update_atomic(vec![self.prepare_step(specs)?])
    }

    fn prepare_step(&self, specs: &[TransactionSpec<'_>]) -> Result<TransactionStep, EditError> {
        // Reject a recursive write to a reserved pane before running its hooks.
        drop(
            self.view
                .native
                .try_borrow()
                .map_err(|_| ConfigurationError::DependencyCycle)?,
        );
        TransactionStep::apply(self.state().prepare_transaction(specs)?)
    }

    /// Publish the pair array, then update the target, then the peer. Filters
    /// and listeners may dispatch between these operations. Never roll back
    /// an array or a view that an earlier operation has already published.
    pub fn update(&self, steps: Vec<TransactionStep>) -> Result<(), EditError> {
        if let Some((side, pair)) = &self.pair
            && steps.iter().any(|s| !s.changes().is_empty())
        {
            // In the package, empty change sets are identities. The target
            // checks the snapshot chain only after the array is published.
            let mut edits = steps
                .iter()
                .map(TransactionStep::changes)
                .filter(|c| !c.is_empty());
            let first = edits.next().expect("document edit").clone();
            let changes = edits.try_fold(first, |a, b| a.compose(b))?;
            let last = &steps.last().unwrap().transaction().state;
            pair.publish_changes(*side, last.text(), &changes)?;
            self.update_panes(pair, *side, steps)
        } else {
            self.view.update(steps)
        }
    }

    fn update_panes(
        &self,
        pair: &Pair,
        side: Side,
        steps: Vec<TransactionStep>,
    ) -> Result<(), EditError> {
        let publish = |view: &LiveView, start: &EditorState, prefix| {
            let effect = SET.of(pair.published.borrow().raw.clone());
            let candidate = start.prepare_transaction(&[TransactionSpec {
                effects: &[effect],
                ..Default::default()
            }])?;
            view.update_candidate(prefix, candidate)
        };
        let last = steps
            .last()
            .expect("document edit")
            .transaction()
            .state
            .clone();
        publish(&self.view, &last, steps)?;
        // Read both the peer state and pair array after the target listeners return.
        let peer = pair.peer(side);
        let start = peer.state.borrow().clone();
        publish(peer, &start, Vec::new())
    }

    /// Checked alternative to `update`. A document edit computes the pair array once.
    /// The target receives a filtered chunk transaction in the same update; the
    /// peer receives its own filtered transaction. Accept both before notifying
    /// either view, so a failed outer batch does not publish half a pair.
    pub fn update_atomic(&self, mut steps: Vec<TransactionStep>) -> Result<(), EditError> {
        let busy = |_| ConfigurationError::DependencyCycle;
        let mut native = self.view.native.try_borrow_mut().map_err(busy)?;
        let Some((side, pair)) = &self.pair else {
            return self.view.publish(&mut native, steps);
        };
        if !steps.iter().any(|s| !s.changes().is_empty()) {
            return self.view.publish(&mut native, steps);
        }
        // Stock field reentry can leave the prior viewport outside the new
        // document. Reject before either checked publication needs to map it.
        let check_viewport = |v: &EditorView| {
            if v.viewport().interval().end > v.state().text().len() {
                Err(EditError::InvalidRange)
            } else {
                Ok(())
            }
        };
        check_viewport(&native)?;
        let _writing = pair.writing.try_borrow_mut().map_err(busy)?;
        let mut last = native.state();
        let mut changes = ChangeSet::of(last.text().len(), [])?;
        for step in &steps {
            if !last.same_snapshot(step.start()) {
                return Err(EditError::MismatchedSnapshot);
            }
            changes = changes.compose(step.changes())?;
            last = &step.transaction().state;
        }
        let other = pair.peer(*side);
        let next = pair.changed(*side, last.text(), &changes)?;
        let effect = SET.of(next.raw.clone());
        let published = Staged::new(&pair.published, next);
        let target = effect_step(last, effect.clone())?;
        changes.compose(target.changes())?;
        // A target filter may have dispatched a selection to the peer. Base
        // the peer effect on that accepted state, not the pre-diff snapshot.
        let mut native_peer = other.native.try_borrow_mut().map_err(busy)?;
        let readable = Staged::new(&self.view.state, target.transaction().state.clone());
        let peer = effect_step(native_peer.state(), effect)?;
        if !peer.changes().is_empty() {
            check_viewport(&native_peer)?;
        }
        steps.push(target);
        self.view.publish(&mut native, steps)?;
        readable.commit();
        published.commit();
        other.publish(&mut native_peer, vec![peer])
    }
}
