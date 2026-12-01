use std::{
    hash::BuildHasher,
    sync::{Arc, LazyLock},
};

use crate::{
    AnnotationType, ChangeDesc, ChangeSet, ConfigurationError, EditError, EditorState, Extension,
    Facet, HISTORY_INFER_SELECTION, PRESERVE_REPLACEMENTS, ResolvedValues, StateContext,
    StateEffect, StateField, StateFieldOptions, TRANSACTION_DRAFT_SCOPES, TRANSACTION_TIMESTAMPS,
    Transaction, TransactionValidation, post_resolve,
};

use super::{
    Collab, CollabError, QueueSnapshot, SharedEffects, SharedEffectsContext, TransactionContext,
    Update, receipt_changes_match,
};

/// Settings for the collaboration state extension.
#[derive(Clone, Default)]
pub struct CollabConfig {
    /// A unique ID for this peer. Omit it to generate one for this extension.
    pub client_id: Option<String>,
    /// The initial version of the authority's document. On a default config,
    /// zero leaves this setting unspecified when combining extensions.
    pub start_version: usize,
    explicit_start_version: bool,
    share: Option<Arc<SharedEffects>>,
}

impl CollabConfig {
    pub fn new(client_id: impl Into<String>, start_version: usize) -> Self {
        Self {
            client_id: Some(client_id.into()),
            start_version,
            explicit_start_version: true,
            share: None,
        }
    }

    /// Set the initial version explicitly, including zero. The client ID
    /// can still be generated if none is configured.
    pub fn with_start_version(mut self, version: usize) -> Self {
        self.start_version = version;
        self.explicit_start_version = true;
        self
    }

    /// Select the effects to send from each accepted local transaction.
    pub fn with_shared_effects(
        self,
        share: impl Fn(&Transaction) -> Vec<StateEffect> + Send + Sync + 'static,
    ) -> Self {
        self.with_shared_effects_context(move |context| share(context.transaction()))
    }

    /// Select effects using the accepted transaction and its text and selection
    /// snapshots. This replaces any previously configured sharing callback.
    pub fn with_shared_effects_context(
        self,
        share: impl Fn(&TransactionContext) -> Vec<StateEffect> + Send + Sync + 'static,
    ) -> Self {
        self.with_shared_effects_state(move |context| share(context.transaction))
    }

    /// Select effects using both state views of the accepted transaction.
    /// The queued update keeps the resolved fields and facets available to the host.
    pub fn with_shared_effects_state(
        mut self,
        share: impl Fn(&SharedEffectsContext<'_>) -> Vec<StateEffect> + Send + Sync + 'static,
    ) -> Self {
        self.share = Some(Arc::new(share));
        self
    }
}

struct ConfigInput {
    config: CollabConfig,
    generated_id: String,
}

struct Config {
    client_id: String,
    start_version: usize,
    share: Option<Arc<SharedEffects>>,
}

static CONFIG: LazyLock<Facet<ConfigInput, Result<Config, ConfigurationError>>> =
    LazyLock::new(|| Facet::new(combine_config));

fn combine_config(inputs: &[&ConfigInput]) -> Result<Config, ConfigurationError> {
    let configs = || inputs.iter().map(|input| &input.config);
    let client_id = combine(
        configs().filter_map(|config| config.client_id.as_ref()),
        |a, b| a == b,
    )?;
    let start_version = combine(
        configs().filter_map(|config| {
            (config.explicit_start_version || config.start_version != 0)
                .then_some(config.start_version)
        }),
        usize::eq,
    )?;
    let share = combine(
        configs().filter_map(|config| config.share.as_ref()),
        |a, b| Arc::ptr_eq(a, b),
    )?;
    Ok(Config {
        client_id: client_id
            .or_else(|| inputs.first().map(|input| &input.generated_id))
            .cloned()
            .unwrap_or_default(),
        start_version: start_version.unwrap_or_default(),
        share: share.cloned(),
    })
}

fn combine<T>(
    mut inputs: impl Iterator<Item = T>,
    equal: impl Fn(&T, &T) -> bool,
) -> Result<Option<T>, ConfigurationError> {
    let first = inputs.next();
    if let Some(first) = &first
        && !inputs.all(|input| equal(first, &input))
    {
        return Err(ConfigurationError::InvalidFieldData);
    }
    Ok(first)
}

struct Acknowledged {
    from: Arc<()>,
    next: Collab,
    changes: ChangeDesc,
    includes_peer_updates: bool,
}

static ACKNOWLEDGED: LazyLock<AnnotationType<Acknowledged>> =
    LazyLock::new(|| AnnotationType::with_validation(validate_receipt));

static COLLAB_STATE: LazyLock<StateField<Collab>> = LazyLock::new(|| {
    StateField::define_shared(
        |state| {
            let config = state.facet(&CONFIG)?;
            let config = config.as_ref().as_ref().map_err(|error| *error)?;
            let mut session =
                Collab::from_text(config.client_id.clone(), config.start_version, state.text());
            session.share.clone_from(&config.share);
            Ok(Arc::new(session))
        },
        |previous: &Arc<Collab>, update| {
            let transaction = update.transaction();
            let text = update.state().text();
            let config = update.state().facet(&CONFIG)?;
            let config = config.as_ref().as_ref().map_err(|error| *error)?;
            let mut next = if let Some(ack) = transaction.annotation(&ACKNOWLEDGED) {
                if !Arc::ptr_eq(&previous.generation, &ack.from)
                    || text != &ack.next.optimistic_text
                {
                    return Err(ConfigurationError::InvalidFieldData);
                }
                ack.next.clone()
            } else {
                let start = update.start();
                let start_config = start.facet(&CONFIG)?;
                let start_config = start_config.as_ref().as_ref().map_err(|error| *error)?;
                let mut next = previous.as_ref().clone();
                // Publish the reconfiguration transaction with its start policy.
                next.client_id.clone_from(&start_config.client_id);
                next.share.clone_from(&start_config.share);
                let recorded = next
                    .record(
                        transaction.clone(),
                        *start,
                        *update.state(),
                        Some(&config.client_id),
                    )
                    .map_err(|_| ConfigurationError::InvalidFieldData)?;
                let same_policy = match (&previous.share, &config.share) {
                    (Some(old), Some(new)) => Arc::ptr_eq(old, new),
                    (None, None) => true,
                    _ => false,
                };
                if recorded.is_none() && previous.client_id == config.client_id && same_policy {
                    return Ok(previous.clone());
                }
                next
            };
            if previous.client_id != config.client_id {
                next.identity = Arc::new(());
                next.generation = Arc::new(());
            }
            next.client_id.clone_from(&config.client_id);
            next.share.clone_from(&config.share);
            Ok(Arc::new(next))
        },
        StateFieldOptions::default().provide(|_| post_resolve(capture_origin_states)),
    )
});

/// Install collaboration state. Ordinary transactions, including local undo
/// and redo, queue their accepted changes and selected effects automatically.
/// When installed at the start of a transaction, bind its changes and any
/// filter replacement to the start document's byte length before running
/// hooks, even for transactions that do not edit the document.
/// Multiple instances combine settings. Conflicting settings reject the
/// configuration with [`ConfigurationError::InvalidFieldData`].
/// Changing a live client's ID keeps its synchronized version and pending
/// updates. A receipt with only echoes leaves the remaining IDs unchanged.
/// A receipt with a peer update relabels the remaining updates with the
/// current ID. The initial ID and IDs previously used by the local queue
/// remain reserved for checked echoes. Do not assign a reserved ID to another
/// peer during this session. A receipt rejects unmatched updates under those IDs.
///
/// If the authority has history from a previous owner of a newly adopted ID,
/// receive it in one batch before the local queue uses that ID. Resolve any
/// in-flight submissions under the old ID before a receipt can relabel them.
/// Reload from the authority before replacing the session.
pub fn collab(config: CollabConfig) -> Extension {
    let random = std::hash::RandomState::new().hash_one(());
    let input = ConfigInput {
        config,
        // The 6.1.1 pin writes a number below one billion in base 36.
        generated_id: base36(random % 1_000_000_000),
    };
    Extension::group([
        COLLAB_STATE.extension(),
        CONFIG.of(input),
        PRESERVE_REPLACEMENTS.of(()),
        HISTORY_INFER_SELECTION.of(()),
        TRANSACTION_DRAFT_SCOPES.of(()),
        TRANSACTION_TIMESTAMPS.of(()),
    ])
}

fn base36(mut value: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut digits = Vec::with_capacity(6);
    loop {
        digits.push(DIGITS[(value % 36) as usize]);
        value /= 36;
        if value == 0 {
            break;
        }
    }
    digits.reverse();
    String::from_utf8(digits).expect("base-36 digits are ASCII")
}

fn capture_origin_states(
    before: StateContext<'_>,
    after: StateContext<'_>,
) -> Result<(), ConfigurationError> {
    if let Some(session) = after.field(&COLLAB_STATE)?
        && let Some(origin) = session
            .pending
            .last()
            .and_then(|update| update.origin.as_ref())
        && !origin.is_captured()
    {
        let initial = before.field(&COLLAB_STATE)?;
        origin.capture(
            origin_values(before)?,
            origin_values(after)?,
            initial
                .as_deref()
                .map(|initial| QueueSnapshot::new(initial, None)),
            Some(QueueSnapshot::new(&session, Some(origin))),
        );
    }
    Ok(())
}

pub(super) fn origin_values(
    context: StateContext<'_>,
) -> Result<ResolvedValues, ConfigurationError> {
    // Keep the live field out of the retained values. The origin captures
    // collaboration separately, without owning the live session or itself.
    context.capture_without(&COLLAB_STATE)
}

/// Read the client ID, confirmed authority text and version, and sendable updates
/// from one snapshot. Ordinary transactions reuse it if they do not queue an
/// update or change the client ID or sharing policy. Accepted receipts replace it.
pub fn collab_state(state: &EditorState) -> Result<Option<Arc<Collab>>, ConfigurationError> {
    state.context().field(&COLLAB_STATE)
}

/// Return a snapshot of the local queue, in send order. This does not
/// acknowledge any updates. Use [`collab_state`] to read the queue without cloning it.
/// For an update's historical queues, see [`TransactionContext::start_collab_state`]
/// and [`TransactionContext::collab_state`].
pub fn sendable_updates(state: &EditorState) -> Result<Vec<Update>, CollabError> {
    Ok(require_collab(state)?.sendable_updates().to_vec())
}

/// Return the authority version through the last received update.
pub fn get_synced_version(state: &EditorState) -> Result<usize, CollabError> {
    Ok(require_collab(state)?.synced_version())
}

/// Return this editor's client ID, or an empty string if collaboration is disabled.
pub fn get_client_id(state: &EditorState) -> Result<String, CollabError> {
    Ok(collab_state(state)
        .map_err(EditError::from)?
        .map_or_else(String::new, |session| session.client_id().to_owned()))
}

fn require_collab(state: &EditorState) -> Result<Arc<Collab>, CollabError> {
    collab_state(state)
        .map_err(EditError::from)?
        .ok_or(CollabError::NotConfigured)
}

fn validate_receipt(
    receipt: &Acknowledged,
    transaction: &Transaction,
    start: StateContext<'_>,
    phase: TransactionValidation<'_>,
) -> Result<(), ConfigurationError> {
    let TransactionValidation::Configuration(reconfiguration) = phase else {
        return Ok(());
    };
    let current = start.field(&COLLAB_STATE)?;
    if transaction
        .annotation_values(&ACKNOWLEDGED)
        .nth(1)
        .is_some()
        || !receipt_changes_match(transaction, &receipt.changes)
        // Equal geometry pairs each edit with its exact result range. Check
        // the bytes there without building another copy of the result text.
        || !transaction
            .changes()
            .changes()
            .zip(receipt.changes.changed_ranges())
            .all(|((_, inserted), (_, result))| receipt.next.optimistic_text.range_eq(result, inserted))
        || (receipt.includes_peer_updates
            && (!transaction.is_remote() || transaction.add_to_history()))
        || reconfiguration.is_some_and(|config| !config.has_facet(&CONFIG))
        || current.is_none_or(|current| !Arc::ptr_eq(&current.generation, &receipt.from))
    {
        return Err(ConfigurationError::InvalidFieldData);
    }
    Ok(())
}

/// Prepare an authority transaction for this state's collaboration extension.
/// Dispatch it to the same editor while the extension is still enabled, before
/// other shared edits or acknowledgements. Dispatch rejects a stale receipt,
/// changes to the prepared edit's geometry or inserted bytes, multiple receipts
/// in one transaction, or removal of the extension. These checks run before
/// resolving the result's fields and facets.
/// The prepared change set is bound to the current editor's byte length,
/// including pending edits, even when empty. Peer receipts bypass filters and
/// local undo. If you merge one with another transaction, keep its remote
/// marker and keep local undo disabled. Empty and acknowledgement-only receipts
/// run filters. A transaction that keeps the receipt annotation cannot change
/// the prepared edit. A filter replacement that discards the annotation is a
/// local transaction and does not acknowledge the batch.
/// The returned transaction has a timestamp in milliseconds since the Unix
/// epoch. Filters and extenders run at dispatch.
pub fn receive_updates(
    state: &EditorState,
    from_version: usize,
    updates: &[Update],
) -> Result<Transaction, CollabError> {
    let current = require_collab(state)?;
    let receipt = current.prepare(state.text(), from_version, updates)?;
    session_receipt(receipt.transaction, &current, receipt.next)
}

/// Prepare a receipt that replaces the text-only suffix queued since `start`
/// with one update. If the text matches `start`, remove the suffix instead.
/// The host must keep this suffix private until dispatching the receipt.
///
/// The receipt does not edit the document or add history. It uses the current
/// queue generation, so dispatch rejects it if subsequent updates change that
/// queue. The receipt's empty change set requires `state`'s byte length.
/// The returned grouped edit requires `start`'s byte length, even when empty.
/// The grouped update's origin records the time this receipt was prepared, in
/// milliseconds since the Unix epoch. Its collaboration snapshots show the start
/// queue and the queue with the committed update, not the private suffix.
/// Return `None` if there are no new queued updates.
pub fn prepare_text_update_group(
    start: &EditorState,
    state: &EditorState,
) -> Result<Option<(Transaction, ChangeSet)>, CollabError> {
    let initial = require_collab(start)?;
    let current = require_collab(state)?;
    initial.check_state(start.text())?;
    current.check_state(state.text())?;
    let length = initial.pending.len();
    let Some((prefix, suffix)) = current.pending.split_at_checked(length) else {
        return Err(CollabError::StateMismatch);
    };
    if !Arc::ptr_eq(&current.identity, &initial.identity)
        || current.version != initial.version
        || current.synced_text != initial.synced_text
        || prefix.iter().zip(initial.pending.iter()).any(|(a, b)| {
            a != b
                || match (&a.origin, &b.origin) {
                    (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                    (None, None) => false,
                    _ => true,
                }
        })
    {
        return Err(CollabError::StateMismatch);
    }
    let Some((first, rest)) = suffix.split_first() else {
        return if start.text() == state.text() {
            Ok(None)
        } else {
            Err(CollabError::StateMismatch)
        };
    };
    if suffix.iter().any(|update| !update.effects.is_empty()) {
        return Err(CollabError::SharedEffectsInTextGroup);
    }
    if suffix
        .iter()
        .any(|update| update.client_id != current.client_id)
    {
        return Err(CollabError::StateMismatch);
    }
    let mut combined = first.edit.clone();
    for update in rest {
        combined = combined.compose(&update.edit)?;
    }
    let mut result = start.text().clone();
    combined.check_length(result.len())?;
    combined.changes.apply_to(&mut result)?;
    if &result != state.text() {
        return Err(CollabError::StateMismatch);
    }
    let mut next = (*current).clone();
    next.pending.clone_from(&initial.pending);
    next.pending_history.clone_from(&initial.pending_history);
    next.generation = Arc::new(());
    let (identity, _) = ChangeSet::default().into_scoped(state.text().len())?;
    let changes = if start.text() == state.text() {
        identity.clone()
    } else {
        let changes = combined.changes.clone();
        let transaction = Transaction::new(changes.clone())
            .with_selection(state.selection().clone())
            .with_user_event("input.type.compose")
            .with_default_time();
        let origin = Arc::new(TransactionContext::new(
            transaction,
            start.context(),
            state.context(),
        ));
        next.push_pending(Update {
            client_id: current.client_id.clone(),
            edit: combined,
            effects: Vec::new(),
            origin: Some(origin.clone()),
        });
        origin.capture(
            origin_values(start.context()).map_err(EditError::from)?,
            origin_values(state.context()).map_err(EditError::from)?,
            Some(QueueSnapshot::new(&initial, None)),
            Some(QueueSnapshot::new(&next, Some(&origin))),
        );
        changes
    };
    let transaction = Transaction::new(identity)
        .with_add_to_history(false)
        .without_filtering();
    Ok(Some((
        session_receipt(transaction, &current, next)?,
        changes,
    )))
}

fn session_receipt(
    transaction: Transaction,
    current: &Collab,
    next: Collab,
) -> Result<Transaction, CollabError> {
    let changes = transaction.changes().desc(current.optimistic_text.len())?;
    let includes_peer_updates = transaction.is_remote();
    Ok(transaction.with_annotation(ACKNOWLEDGED.of(Acknowledged {
        from: current.generation.clone(),
        next,
        changes,
        includes_peer_updates,
    })))
}

#[cfg(test)]
mod tests {
    use super::base36;

    #[test]
    fn formats_pinned_client_id_edge_values() {
        for (value, id) in [(0, "0"), (35, "z"), (36, "10"), (999_999_999, "gjdgxr")] {
            assert_eq!(base36(value), id);
        }
    }
}
