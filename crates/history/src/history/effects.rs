use std::sync::{Arc, LazyLock};

use crate::{
    AppliedEdit, ChangeDesc, ChangeSet, EditError, EditorState, Extension, Facet, StateContext,
    StateEffect, Transaction,
};

type Inverter =
    Arc<dyn Fn(&StateContext<'_>, &Transaction, &ChangeDesc) -> Vec<StateEffect> + Send + Sync>;
static INVERTERS: LazyLock<Facet<Inverter, Vec<Inverter>>> = LazyLock::new(Facet::collect);

/// Register an effect inverter for [`crate::History`]. The callback receives
/// the state before the transaction, the accepted transaction, and its change
/// description. The accepted changes are bound to the length of that state,
/// even when the transaction does not change the document. Return effects in
/// coordinates of the state before the transaction. History also calls the
/// inverter when it replays an event.
pub fn inverted_effects(
    invert: impl Fn(&StateContext<'_>, &Transaction, &ChangeDesc) -> Vec<StateEffect>
    + Send
    + Sync
    + 'static,
) -> Extension {
    INVERTERS.of(Arc::new(invert))
}

// Present the accepted sections and their start-document length to history callbacks.
pub(super) fn callback_changes(
    edit: Option<&AppliedEdit>,
    length: usize,
) -> (ChangeSet, ChangeDesc) {
    edit.map_or_else(ChangeSet::default, |edit| edit.forward.clone())
        .into_scoped(length)
        .expect("accepted changes fit the old document")
}

pub(super) enum ApplyMode {
    Update { record: bool },
    Replay,
}

pub(super) fn apply(
    state: &mut EditorState,
    transaction: Transaction,
    mode: ApplyMode,
) -> Result<(Option<AppliedEdit>, Vec<StateEffect>), EditError> {
    let inversion = if matches!(mode, ApplyMode::Update { record: false }) {
        None
    } else {
        let inverters = state.context().facet(&INVERTERS)?;
        (!inverters.is_empty()).then(|| (inverters, state.clone(), transaction.clone()))
    };
    let edit =
        state.apply_with_replacement_policy(transaction, matches!(mode, ApplyMode::Replay))?;
    let effects = inversion.map_or_else(Vec::new, |(inverters, start, accepted)| {
        let (accepted_changes, changes) = callback_changes(edit.as_ref(), start.text().len());
        let accepted = accepted.with_changes(accepted_changes);
        let context = start.context();
        inverters
            .iter()
            .flat_map(|invert| invert(&context, &accepted, &changes))
            .collect()
    });
    Ok((edit, effects))
}
