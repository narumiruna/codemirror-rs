use crate::{EditError, EditorState, StateEffect, Transaction, history::UpdateReport};

use super::{EditorView, Transition};

/// One accepted transaction and its before and after states. Changes use the
/// start state's byte positions; the selection and effects use the result's.
#[derive(Debug)]
pub struct TransactionStep {
    pub start_state: EditorState,
    pub state: EditorState,
    pub transaction: Transaction,
}

impl TransactionStep {
    pub(super) fn accepted(
        start_state: EditorState,
        state: &EditorState,
        transaction: Transaction,
        report: &UpdateReport,
    ) -> Self {
        let mut transaction = transaction.with_changes(report.changes.clone().unwrap_or_default());
        if report.selection_set {
            transaction = transaction.with_selection(state.selection().clone());
        }
        Self {
            start_state,
            state: state.clone(),
            transaction,
        }
    }
}

impl<M: Clone> EditorView<M> {
    /// Apply sequential proposals and publish one view update. Each proposal
    /// uses the state after the preceding proposal. Filters, extenders, and
    /// history run for each step; the view uses the supplied metadata for
    /// both sides of each history entry. An empty batch does not notify.
    /// A rejected batch leaves the view and history unchanged. Callback side
    /// effects outside editor state cannot be rolled back.
    pub fn update_batch(
        &mut self,
        proposals: impl IntoIterator<Item = Transaction>,
        metadata: M,
    ) -> Result<(), EditError> {
        self.update_batch_checked(proposals, metadata, |_, _| Ok(()))
    }

    /// Apply a batch with a host check on each filtered proposal. The check
    /// receives that step's start state. Do not dispatch from the check.
    pub fn update_batch_checked(
        &mut self,
        proposals: impl IntoIterator<Item = Transaction>,
        metadata: M,
        mut check: impl FnMut(&EditorState, &Transaction) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let mut proposals = proposals.into_iter().peekable();
        if proposals.peek().is_none() {
            return Ok(());
        }
        let length = self.state().text().len();
        let mut history = self.history.staging_copy();
        let mut steps = Vec::new();
        let mut report = UpdateReport::default();
        for proposal in proposals {
            let start_state = history.state().clone();
            let transaction = start_state.filter_transaction(proposal)?;
            check(&start_state, &transaction)?;
            let (_, accepted) = history.update_resolved_reporting(
                transaction.clone(),
                metadata.clone(),
                |_| (None, metadata.clone()),
                true,
            )?;
            let step =
                TransactionStep::accepted(start_state, history.state(), transaction, &accepted);
            append_report(&mut report, accepted, length, step.start_state.text().len())?;
            steps.push(step);
        }
        self.history = history;
        self.report_transition(
            Some(steps[0].start_state.clone()),
            report,
            length,
            Transition::Transactions {
                steps: &steps,
                input: false,
                focus_changed: false,
            },
        );
        Ok(())
    }
}

/// Compose changes and bring earlier effects into the latest coordinates.
pub(super) fn append_report(
    report: &mut UpdateReport,
    next: UpdateReport,
    original_length: usize,
    step_length: usize,
) -> Result<(), EditError> {
    if let Some(changes) = &next.changes {
        report.effects = StateEffect::map_all(&report.effects, &changes.desc(step_length)?);
    }
    report.effects.extend(next.effects);
    report.selection_set |= next.selection_set;
    report.scroll_into_view |= next.scroll_into_view;
    report.changes = match (report.changes.take(), next.changes) {
        (Some(first), Some(last)) => Some(first.compose(&last, original_length)?),
        (first, last) => first.or(last),
    };
    Ok(())
}
