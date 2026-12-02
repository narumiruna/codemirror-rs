//! Install lossless collaboration as an editor state field.

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    AnnotationType, ConfigurationError, EditError, Transaction as ByteTransaction,
    utf16::{
        ChangeSet, EditorState, Extension, Facet, StateConfig, StateContext, StateEffect,
        StateField, StateFieldOptions, StateUpdate, TransactionChanges, TransactionPlan,
        TransactionSpec,
    },
};

use super::{EchoMatching, Replica, ReplicaError, TransactionContext, Update};
use crate::configuration::{combine, generated_client_id};

type Share = dyn Fn(&StateUpdate<'_>) -> Result<Vec<StateEffect>, ConfigurationError> + Send + Sync;

/// Optional defaults for a collaboration extension. Multiple extension
/// inputs merge. Conflicting explicit values reject the configuration.
#[derive(Clone, Default)]
pub struct CollabConfig {
    /// Omit an ID to generate one when building the extension.
    pub client_id: Option<String>,
    /// The authority version when first installed. Live reconfiguration does
    /// not replace the current confirmed text or version.
    pub start_version: Option<usize>,
    share: Option<Arc<Share>>,
}

impl CollabConfig {
    pub fn new(client_id: impl Into<String>, start_version: usize) -> Self {
        Self {
            client_id: Some(client_id.into()),
            start_version: Some(start_version),
            share: None,
        }
    }

    /// Set an explicit initial version, including zero, without requiring an ID.
    pub fn with_start_version(mut self, version: usize) -> Self {
        self.start_version = Some(version);
        self
    }

    /// Choose which effects to send. The starting configuration supplies this
    /// callback even when the transaction changes the configuration.
    pub fn with_shared_effects(
        mut self,
        share: impl Fn(&StateUpdate<'_>) -> Result<Vec<StateEffect>, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.share = Some(Arc::new(share));
        self
    }
}

struct PolicyInput {
    config: CollabConfig,
    generated: String,
}

#[derive(Default)]
struct Policy {
    client_id: String,
    version: usize,
    share: Option<Arc<Share>>,
}

type ResolvedPolicy = Result<Policy, ConfigurationError>;
static POLICY: LazyLock<Facet<PolicyInput, ResolvedPolicy>> =
    LazyLock::new(|| Facet::new(combine_policy));

fn combine_policy(inputs: &[&PolicyInput]) -> ResolvedPolicy {
    let configs = || inputs.iter().map(|input| &input.config);
    let client_id = combine(
        configs().filter_map(|config| config.client_id.as_ref()),
        |a, b| a == b,
    )?
    .or_else(|| inputs.first().map(|input| &input.generated))
    .cloned()
    .unwrap_or_default();
    let version = combine(
        configs().filter_map(|config| config.start_version),
        usize::eq,
    )?
    .unwrap_or_default();
    let share = combine(
        configs().filter_map(|config| config.share.as_ref()),
        |a, b| Arc::ptr_eq(a, b),
    )?
    .cloned();
    Ok(Policy {
        client_id,
        version,
        share,
    })
}

#[derive(Clone)]
enum PolicyReader {
    Fixed(Arc<ResolvedPolicy>),
    Dynamic,
}

impl PolicyReader {
    fn read(&self, state: StateContext<'_>) -> Result<Arc<ResolvedPolicy>, ConfigurationError> {
        match self {
            Self::Fixed(policy) => Ok(policy.clone()),
            Self::Dynamic => state.facet(&POLICY),
        }
    }
}

struct Acknowledged {
    previous: Arc<Replica>,
    next: Arc<Replica>,
    changes: ChangeSet,
    has_peer_updates: bool,
}

impl Acknowledged {
    fn matches(&self, plan: &TransactionPlan) -> bool {
        plan.changes == self.changes
            && (!self.has_peer_updates
                || (plan.annotation(ByteTransaction::remote_annotation()) == Some(&true)
                    && plan.annotation(ByteTransaction::add_to_history_annotation())
                        == Some(&false)))
    }
}

fn acknowledgement<'a>(
    plan: &'a TransactionPlan,
    key: &AnnotationType<Acknowledged>,
) -> Result<Option<&'a Acknowledged>, ConfigurationError> {
    let mut receipts = plan
        .annotations
        .iter()
        .filter_map(|annotation| annotation.get(key));
    let receipt = receipts.next();
    if receipts.next().is_some() || receipt.is_some_and(|ack| !ack.matches(plan)) {
        return Err(ConfigurationError::InvalidFieldData);
    }
    Ok(receipt)
}

/// A fixed collaboration configuration. Install it in a unit state to queue
/// accepted transactions and receive peer changes into the selection and fields.
#[derive(Clone)]
pub struct Collab {
    field: StateField<Replica>,
    acknowledged: AnnotationType<Acknowledged>,
}

impl Collab {
    /// Start at the given authority version with no shared effects.
    pub fn new(client_id: impl Into<String>, version: usize) -> Self {
        Self::with_shared_effects(client_id, version, |_| Ok(Vec::new()))
    }

    /// Choose which effects to send from each accepted local transaction.
    /// The callback sees the source snapshot, the result context, and the
    /// accepted plan. Return effects in the result document's coordinates.
    /// A receipt does not call this callback. A filter that replaces an
    /// echo-only receipt with an ordinary transaction does call it.
    pub fn with_shared_effects(
        client_id: impl Into<String>,
        version: usize,
        share: impl Fn(&StateUpdate<'_>) -> Result<Vec<StateEffect>, ConfigurationError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let policy = Policy {
            client_id: client_id.into(),
            version,
            share: Some(Arc::new(share)),
        };
        let acknowledged = AnnotationType::new();
        let field = make_field(
            PolicyReader::Fixed(Arc::new(Ok(policy))),
            acknowledged.clone(),
        );
        Self {
            field,
            acknowledged,
        }
    }

    /// Register collaboration for states created with this config.
    pub fn install(&self, config: StateConfig) -> StateConfig {
        config.with_field(&self.field)
    }

    /// Read the replica and its unconfirmed queue without copying it.
    pub fn state(&self, state: &EditorState) -> Result<Option<Arc<Replica>>, ConfigurationError> {
        state.field(&self.field)
    }

    /// Plan a checked receipt on this snapshot. Peer changes bypass filters,
    /// map the selection, and carry remote and excluded-from-history marks.
    /// Extenders still run. Echo-only receipts run the normal transaction hooks.
    /// Apply the plan to the same snapshot without resolving hooks again.
    ///
    /// If a filter keeps the receipt annotation, it must keep its checked
    /// change geometry. Peer receipts must also keep their remote and history
    /// marks. If a filter drops the annotation, the result is ordinary
    /// local input and does not acknowledge the batch.
    pub fn receive_updates(
        &self,
        state: &EditorState,
        from_version: usize,
        updates: &[Update],
    ) -> Result<TransactionPlan, ReplicaError> {
        plan_receipt(
            state,
            state.field(&self.field),
            &self.acknowledged,
            from_version,
            updates,
            EchoMatching::Exact,
        )
    }

    /// Plan a receipt using only the queue-head ID for echo matching. See
    /// [`Replica::receive_pinned_updates`] for the compatibility limits.
    pub fn receive_pinned_updates(
        &self,
        state: &EditorState,
        from_version: usize,
        updates: &[Update],
    ) -> Result<TransactionPlan, ReplicaError> {
        plan_receipt(
            state,
            state.field(&self.field),
            &self.acknowledged,
            from_version,
            updates,
            EchoMatching::QueueHeadId,
        )
    }
}

static ACKNOWLEDGED: LazyLock<AnnotationType<Acknowledged>> = LazyLock::new(AnnotationType::new);
static COLLAB_STATE: LazyLock<StateField<Replica>> =
    LazyLock::new(|| make_field(PolicyReader::Dynamic, ACKNOWLEDGED.clone()));

/// Install configurable lossless collaboration. Use a compartment to
/// change the effective client ID or sharing policy without dropping pending
/// updates. Local publications use the starting configuration. A peer
/// receipt relabels pending updates with the currently configured ID.
/// Echo-only receipts leave pending IDs unchanged. IDs already used by this
/// session remain reserved for checked echoes. Receive a prior owner's
/// history before submitting under a newly adopted ID.
pub fn collab(config: CollabConfig) -> Extension {
    let input = PolicyInput {
        config,
        generated: generated_client_id(),
    };
    Extension::group([POLICY.of(input), (&*COLLAB_STATE).into()])
}

/// Read the replica installed by [`collab`]. Fixed handles use [`Collab::state`].
pub fn collab_state(state: &EditorState) -> Result<Option<Arc<Replica>>, ConfigurationError> {
    state.field(&COLLAB_STATE)
}

/// Read the configurable installation's client ID, or an empty string when
/// it is absent. During shared-effect selection, the result ID is available
/// even though the result queue and version are still being computed.
pub fn get_client_id(state: StateContext<'_>) -> Result<String, ConfigurationError> {
    let policy = state.facet(&POLICY)?;
    Ok(policy
        .as_ref()
        .as_ref()
        .map_err(|error| *error)?
        .client_id
        .clone())
}

/// Read the configurable installation's synchronized version.
pub fn get_synced_version(state: StateContext<'_>) -> Result<usize, ReplicaError> {
    Ok(installed_replica(state)?.synced_version())
}

/// Read the configurable installation's unconfirmed updates in send order.
pub fn sendable_updates(state: StateContext<'_>) -> Result<Vec<Update>, ReplicaError> {
    Ok(installed_replica(state)?.sendable_updates().to_vec())
}

fn installed_replica(state: StateContext<'_>) -> Result<Arc<Replica>, ReplicaError> {
    state
        .field(&COLLAB_STATE)
        .map_err(EditError::from)?
        .ok_or(ReplicaError::NotConfigured)
}

/// Plan a checked receipt for the replica installed by [`collab`]. See
/// [`Collab::receive_updates`] for the same receipt rules on a fixed handle.
pub fn receive_updates(
    state: &EditorState,
    from_version: usize,
    updates: &[Update],
) -> Result<TransactionPlan, ReplicaError> {
    plan_receipt(
        state,
        collab_state(state),
        &ACKNOWLEDGED,
        from_version,
        updates,
        EchoMatching::Exact,
    )
}

/// Plan a receipt for a [`collab`] installation with the pin's queue-head
/// ID rule. See [`Replica::receive_pinned_updates`] for the compatibility limits.
pub fn receive_pinned_updates(
    state: &EditorState,
    from_version: usize,
    updates: &[Update],
) -> Result<TransactionPlan, ReplicaError> {
    plan_receipt(
        state,
        collab_state(state),
        &ACKNOWLEDGED,
        from_version,
        updates,
        EchoMatching::QueueHeadId,
    )
}

fn make_field(reader: PolicyReader, marker: AnnotationType<Acknowledged>) -> StateField<Replica> {
    let initial = reader.clone();
    StateField::define_shared(
        move |state| {
            let policy = initial.read(*state)?;
            let policy = policy.as_ref().as_ref().map_err(|error| *error)?;
            let mut replica = Replica::new(
                policy.client_id.clone(),
                policy.version,
                state.text().clone(),
            );
            replica.pending_history = Some(Default::default());
            Ok(Arc::new(replica))
        },
        move |previous, update| {
            let policy = reader.read(*update.state())?;
            let policy = policy.as_ref().as_ref().map_err(|error| *error)?;
            let plan = update.transaction();
            let mut next = if let Some(receipt) = acknowledgement(plan, &marker)? {
                if !Arc::ptr_eq(previous, &receipt.previous)
                    || update.state().text() != receipt.next.text()
                {
                    return Err(ConfigurationError::InvalidFieldData);
                }
                if receipt.next.client_id == policy.client_id {
                    return Ok(receipt.next.clone());
                }
                receipt.next.as_ref().clone()
            } else {
                let start = reader.read(update.start().context())?;
                let start = start.as_ref().as_ref().map_err(|error| *error)?;
                let effects = start
                    .share
                    .as_ref()
                    .map_or_else(|| Ok(Vec::new()), |share| share(update))?;
                let recorded = !plan.changes.is_empty() || !effects.is_empty();
                if !recorded && previous.client_id == policy.client_id {
                    return Ok(previous.clone());
                }
                let mut next = previous.as_ref().clone();
                if recorded {
                    next.client_id.clone_from(&start.client_id);
                    next.record(
                        plan.changes.clone(),
                        effects,
                        update.state().text().clone(),
                        Some(Arc::new(TransactionContext::new(plan.clone()))),
                    );
                }
                next
            };
            next.client_id.clone_from(&policy.client_id);
            Ok(Arc::new(next))
        },
        StateFieldOptions::default().after_update(|replica: &Replica, previous, start, result| {
            if let Some(origin) = replica
                .pending
                .last()
                .and_then(|update| update.origin.as_ref())
            {
                origin.capture(start, result, previous, replica);
            }
            Ok(())
        }),
    )
}

fn plan_receipt(
    state: &EditorState,
    previous: Result<Option<Arc<Replica>>, ConfigurationError>,
    acknowledged: &AnnotationType<Acknowledged>,
    from_version: usize,
    updates: &[Update],
    matching: EchoMatching,
) -> Result<TransactionPlan, ReplicaError> {
    let previous = previous
        .map_err(EditError::from)?
        .ok_or(ReplicaError::NotConfigured)?;
    if state.text() != previous.text() {
        return Err(ReplicaError::StateMismatch);
    }
    let (next, receipt) = previous.prepare_receipt(from_version, updates, matching)?;
    let mut annotations = vec![acknowledged.of(Acknowledged {
        previous,
        next: Arc::new(next),
        changes: receipt.changes.clone(),
        has_peer_updates: receipt.has_peer_updates,
    })];
    if receipt.has_peer_updates {
        annotations.push(ByteTransaction::add_to_history_annotation().of(false));
        annotations.push(ByteTransaction::remote_annotation().of(true));
    }
    let plan = state.resolve_transaction(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&receipt.changes)),
        effects: &receipt.effects,
        annotations: &annotations,
        unfiltered: receipt.has_peer_updates,
        ..TransactionSpec::default()
    }])?;
    acknowledgement(&plan, acknowledged).map_err(|_| ReplicaError::StateMismatch)?;
    Ok(plan)
}
