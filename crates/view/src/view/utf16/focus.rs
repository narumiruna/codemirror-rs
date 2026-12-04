use std::sync::{Arc, LazyLock};

use codemirror_state::{
    AnnotationType, EditError,
    utf16::{EditorState, Extension, Facet, PreparedTransaction, StateEffect, TransactionSpec},
};

use super::updates::TransactionStep;

type Provider = Arc<dyn Fn(&EditorState, bool) -> Option<StateEffect> + Send + Sync>;

static PROVIDERS: LazyLock<Facet<Provider, Vec<Provider>>> = LazyLock::new(Facet::collect);
static FOCUS_CHANGE: LazyLock<AnnotationType<bool>> = LazyLock::new(AnnotationType::new);

/// Register an effect for host-reported focus transitions. Providers read the
/// same state in extension order. A `None` result adds no effect.
pub fn focus_change_effect(
    provider: impl Fn(&EditorState, bool) -> Option<StateEffect> + Send + Sync + 'static,
) -> Extension {
    PROVIDERS.of(Arc::new(provider))
}

/// Prepare the focus transaction from the current state. Equal focus values
/// do not call providers. If all providers return `None`, no transaction is
/// created. Otherwise the state runs its normal filters and extenders.
pub fn focus_change_transaction(
    state: &EditorState,
    previous: bool,
    focused: bool,
) -> Result<Option<PreparedTransaction<'_>>, EditError> {
    if previous == focused {
        return Ok(None);
    }
    let effects: Vec<_> = state
        .facet(&PROVIDERS)?
        .iter()
        .filter_map(|provide| provide(state, focused))
        .collect();
    if effects.is_empty() {
        return Ok(None);
    }
    state
        .prepare_transaction(&[TransactionSpec {
            effects: &effects,
            annotations: &[FOCUS_CHANGE.of(true)],
            ..TransactionSpec::default()
        }])
        .map(Some)
}

pub(super) fn has_focus_marker(step: &TransactionStep) -> bool {
    step.transaction().annotation(&FOCUS_CHANGE) == Some(&true)
}
