//! Collaboration with a central authority.
//!
//! The update transforms are adapted from `@codemirror/collab` 6.1.1. See
//! `docs/licenses/codemirror-collab.txt` for the upstream MIT notice.
//!
//! # Authority batches and recovery
//!
//! The pinned upstream (`collab` 6.1.1 with `state` 6.7.6) is not invariant to
//! batch boundaries. For example, start with `abc` and queue a local insertion
//! of `X` at 0. Accept `b` inserting `X` at 0, then `c` replacing `0..2` with
//! `YY`, in that order. Both authority paths end at `YYbc` before the echo:
//!
//! - Rebasing the stale submission over `[b, c]` in one call inserts `X` at 0
//!   (`XYYbc`). A client that receives `[b, c]` in one call agrees.
//! - Rebasing over `[b]` and then `[c]` inserts `X` at 2 (`YYXbc`). A client
//!   that receives the same two batches agrees.
//!
//! Upstream acknowledges by client ID alone. A sequential client that receives
//! the first echo advances to version 3 and clears its queue, but stays at
//! `YYXbc`. The reverse mismatch also clears the queue and leaves the wrong
//! text. Upstream also accepts an echo with the right range but different
//! bytes: with `abc` and a local insertion of `!` at 3, it accepts `?` at 3
//! and keeps `abc!` while the authority has `abc?`.
//!
//! Rust rejects an echo that does not match the pending edit on the client's
//! path. Equal resulting text alone is not enough: different edit
//! positions can change the mapping of selections, effects, and undo events.
//! For example, if `c` inserts `X` rather than `YY` in the example above,
//! both paths produce `XXbc`, but the echo positions are 0 and 1.
//!
//! Batch boundaries can also change shared effects when the edit geometry
//! agrees. For example, queue only a mark at 1 in `abc` that tracks deletion
//! with [`crate::MapMode::TrackDel`]. If `b` and `c` each delete `0..1`, the
//! mark stays at 0 after two separate receipts but is dropped by a single
//! receipt. Both paths have an empty pending edit against `c`. Rust checks
//! echoed edits, not shared effect values. The host must preserve the effect
//! policy and cannot use a successful text acknowledgement to verify effects.
//!
//! A host can avoid this conflict by accepting submissions only at their exact
//! base version. If a stale submission was not accepted, the host can pull and
//! submit the client's current rebased queue at its new version. When rebasing
//! a stale submission, match the client's batch boundaries from that base.
//! If an incompatible echo was already accepted, do not discard the failed
//! receipt or blindly resubmit. Recover from a matching checkpoint and replay
//! the authority batches, or reload authority text and version and explicitly
//! reconcile unresolved local edits. The host must track which submissions the
//! authority accepted. A snapshot reload does not preserve native undo history.
//!
//! # Native API differences
//!
//! Rust uses UTF-8 byte coordinates and a checked `usize` authority version.
//! `receive_updates` requires the batch's starting version. Hosts must supply
//! the authority, serialize updates, and decode shared effects into local types.
//! [`Update::changes`] retains the update's original byte length. For wire
//! conversion, start with [`Collab::synced_text`] and advance through each
//! update. The editor's optimistic text includes the pending edits.
//! [`rebase_updates_mixed`] accepts both full edits and descriptions in one
//! authority history. A full echo checks inserted bytes as well as edit
//! geometry. A description can check only the geometry.
//!
//! Collaboration keeps the geometry of same-text replacements for local
//! publication, rebasing, and selection mapping. This includes edits that
//! install collaboration in the same transaction. Ordinary edits without
//! collaboration still discard replacements that do not change the text.
//!
//! Wire changes can contain separate deletions that share a boundary. A receipt
//! preserves that boundary for effect mapping when no nonidentity transform has
//! normalized the changes. Full authority rebase can normalize those deletions
//! even over an effect-only local update, unlike description-only rebase.
//! Composition uses the individual wire sections as input. Joining them before
//! composition can change where a pending edit lands. An echo must match
//! individual deletion boundaries, not just the resulting text.
//!
//! Even when both sides process the same batch, a concrete authority rebase
//! can produce a different echo from a description-only rebase. For example,
//! start with `a` and queue an effect-only update, then insert `!` at 0. In
//! one batch, a peer inserts `X` and `B` in separate wire sections at 0,
//! the authority acknowledges the effect-only update, and another peer
//! inserts `Z` after `X` and deletes `Ba`. The concrete rebase inserts `!`
//! before `XZ`; the description-only rebase and the client put it after `XZ`.
//! Upstream clears the queue for either echo. Rust rejects the concrete echo
//! without changing the document, version, or queue, whether the echo arrives
//! in that batch or in a separate receipt after the prefix. The compatible
//! description-only echo leaves both sides at `XZ!`.
//!
//! A receipt checks every echo before it calls shared effect mappers. A
//! mismatched or unexpected echo does not run those callbacks.
//! Inbound effects map through the composition of the remaining pending edits.
//! For example, with two pending front deletions in `abc`, a confirmed
//! `TrackDel` mark at 1 is dropped. Mapping the mark through each deletion
//! separately would keep it at 0.

use std::{borrow::Cow, collections::HashSet, fmt, ops::Range, sync::Arc};

use crate::{
    AnnotationType, ChangeDesc, ChangeSet, ConfigurationError, EditError, EditorState,
    StateContext, StateEffect, Text, Transaction,
};

mod authority;
mod extension;
mod origin;
use crate::pending_history::PendingHistory;
pub use authority::{
    AuthorityUpdate, UpdateDescription, rebase_updates, rebase_updates_described,
    rebase_updates_mixed,
};
pub use extension::{
    CollabConfig, collab, collab_state, get_client_id, get_synced_version,
    prepare_text_update_group, receive_updates, sendable_updates,
};
use origin::QueueSnapshot;
pub use origin::{OriginCollabState, TransactionContext};

/// Whether a transaction is marked as coming from another source.
pub fn is_remote(transaction: &Transaction) -> bool {
    transaction.is_remote()
}

/// The transaction and both state views while selecting shared effects.
/// The result view includes computed fields, facets, and the result client
/// ID. It cannot read the result queue or version while that queue is being built.
pub struct SharedEffectsContext<'a> {
    transaction: &'a TransactionContext,
    start: StateContext<'a>,
    result: StateContext<'a>,
    start_collab: &'a Collab,
    result_client_id: &'a str,
}

impl SharedEffectsContext<'_> {
    /// The accepted local transaction used as the origin.
    /// Its changes, including an empty set, require the start document's byte
    /// length. Collaboration supplies a missing timestamp on the local draft
    /// before hooks run. If a standalone filter replaces the draft, the
    /// accepted replacement receives a timestamp before result fields update.
    /// Times are Unix epoch milliseconds unless the caller supplies an explicit
    /// timestamp.
    pub fn transaction(&self) -> &Transaction {
        self.transaction.transaction()
    }

    pub fn start(&self) -> &StateContext<'_> {
        &self.start
    }

    pub fn state(&self) -> &StateContext<'_> {
        &self.result
    }

    /// Read the queue, client ID, and version before the transaction.
    pub fn start_collab(&self) -> &Collab {
        self.start_collab
    }

    /// Read the configured client ID after the transaction, including reconfiguration.
    pub fn result_client_id(&self) -> &str {
        self.result_client_id
    }
}

/// An update measured against a document of a known byte length. Equality
/// compares client ID and edit contents, and uses identity for effect values.
#[derive(Clone, Debug)]
pub struct Update {
    client_id: String,
    edit: VersionedChange,
    effects: Vec<StateEffect>,
    origin: Option<Arc<TransactionContext>>,
}

impl PartialEq for Update {
    fn eq(&self, other: &Self) -> bool {
        self.client_id == other.client_id
            && self.edit == other.edit
            && self.effects.len() == other.effects.len()
            && self
                .effects
                .iter()
                .zip(&other.effects)
                .all(|(left, right)| left.same_value(right))
    }
}

impl Eq for Update {}

impl Update {
    pub fn new(
        client_id: impl Into<String>,
        changes: ChangeSet,
        old_length: usize,
    ) -> Result<Self, EditError> {
        Ok(Self {
            client_id: client_id.into(),
            edit: VersionedChange::new(changes, old_length)?,
            effects: Vec::new(),
            origin: None,
        })
    }

    /// Supply decoded shared effects from a trusted peer or authority. Effects
    /// describe positions after this update's changes. Local policy and transport
    /// must decide which effect types can be shared.
    pub fn with_effects(mut self, effects: impl IntoIterator<Item = StateEffect>) -> Self {
        self.effects.extend(effects);
        self
    }

    pub fn effects(&self) -> &[StateEffect] {
        &self.effects
    }

    /// The accepted local transaction for an update from the local queue.
    /// Its changes require the original start document's byte length, even
    /// after receipt rebasing. Rebasing does not change its positions or time.
    /// See [`SharedEffectsContext::transaction`] for how local timestamps are set.
    /// Updates mapped by an authority rebase have no origin.
    pub fn origin(&self) -> Option<&Transaction> {
        self.origin_context().map(TransactionContext::transaction)
    }

    /// The original local transaction and snapshots, unchanged by receipt rebasing.
    /// Updates created by [`Update::new`] do not have an origin.
    pub fn origin_context(&self) -> Option<&TransactionContext> {
        self.origin.as_deref()
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    /// The edits bound to this update's original byte length. Use the exact
    /// text before this update with [`ChangeSet::to_utf16_json`]. For a local
    /// queue, start with [`Collab::synced_text`] and apply each preceding update.
    /// Length and boundary checks cannot identify a different document with
    /// the same length and valid boundaries.
    pub fn changes(&self) -> &ChangeSet {
        &self.edit.changes
    }

    /// Get the same changes as [`Self::changes`] after checking the base
    /// length and UTF-8 boundaries in `base`.
    pub fn checked_changes(&self, base: &Text) -> Result<&ChangeSet, EditError> {
        self.changes().check(base)?;
        Ok(self.changes())
    }

    /// The change geometry, including individual boundaries in wire edits.
    pub fn change_desc(&self) -> &ChangeDesc {
        &self.edit.desc
    }

    /// Check the old length and UTF-8 boundaries before applying this update.
    pub fn apply_to(&self, text: &mut Text) -> Result<(), EditError> {
        self.changes().apply_to(text)
    }

    fn with_mapped_edit(
        &self,
        edit: VersionedChange,
        through: &ChangeDesc,
        keep_origin: bool,
    ) -> Self {
        Self {
            client_id: self.client_id.clone(),
            edit,
            effects: StateEffect::map_all(self.effects(), through),
            origin: if keep_origin {
                self.origin.clone()
            } else {
                None
            },
        }
    }
}

/// An invalid collaboration operation. Errors do not change the session or editor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollabError {
    Edit(EditError),
    UnexpectedVersion { expected: usize, received: usize },
    VersionOverflow,
    UnexpectedAcknowledgement,
    MismatchedAcknowledgement,
    StateMismatch,
    SharedEffectsInTextGroup,
    NotConfigured,
}

impl From<EditError> for CollabError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

/// A client session for one editor and one authority.
///
/// Give each active client a distinct ID. Apply all document edits to the editor
/// through the session. Direct selection-only transactions are permitted.
/// Use [`collab`] instead to include local edits and undo with an editor's state.
#[derive(Clone)]
pub struct Collab {
    client_id: String,
    // Reserve the initial ID and every ID that has labeled a sendable edit.
    local_ids: Arc<HashSet<String>>,
    version: usize,
    synced_text: Text,
    optimistic_text: Text,
    pending: Arc<Vec<Update>>,
    pending_history: PendingHistory<Update>,
    share: Option<Arc<SharedEffects>>,
    identity: Arc<()>,
    generation: Arc<()>,
}

type SharedEffects = dyn Fn(&SharedEffectsContext<'_>) -> Vec<StateEffect> + Send + Sync;

impl fmt::Debug for Collab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Collab")
            .field("client_id", &self.client_id)
            .field("version", &self.version)
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

impl Collab {
    /// Start at an authority version with its text already loaded in `state`.
    pub fn new(client_id: impl Into<String>, start_version: usize, state: &EditorState) -> Self {
        Self::from_text(client_id.into(), start_version, state.text())
    }

    fn from_text(client_id: String, start_version: usize, text: &Text) -> Self {
        Self {
            local_ids: Arc::new(HashSet::from([client_id.clone()])),
            client_id,
            version: start_version,
            synced_text: text.clone(),
            optimistic_text: text.clone(),
            pending: Arc::new(Vec::new()),
            pending_history: PendingHistory::default(),
            share: None,
            identity: Arc::new(()),
            generation: Arc::new(()),
        }
    }

    /// Select effects to send from each accepted local transaction. By default
    /// the session shares only document changes. Unselected effects stay local.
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

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn synced_version(&self) -> usize {
        self.version
    }

    /// The confirmed authority text at [`Self::synced_version`], before pending edits.
    /// Use it as the starting document to decode an authority batch or to encode
    /// [`Self::sendable_updates`]. Apply each update to a working copy before
    /// converting the next update in the batch. The origin text of a rebased
    /// update may no longer be its wire base.
    pub fn synced_text(&self) -> &Text {
        &self.synced_text
    }

    /// Unconfirmed updates in order from the synced version. Reading or sending
    /// them does not acknowledge them. The host tracks submissions in flight.
    /// If a receipt rebases the queue, the host must keep the original version
    /// and payload to retry an earlier submission unchanged.
    pub fn sendable_updates(&self) -> &[Update] {
        &self.pending
    }

    /// Apply a local transaction and queue its accepted changes or shared effects.
    /// Selection-only transactions with no shared effects are not queued.
    /// Before running filters and extenders, bind the draft's changes to the
    /// starting document length, even for an empty edit. Set a missing time to
    /// milliseconds since the Unix epoch. Prepare a concrete filter replacement
    /// the same way before later filters and extenders read it. The origin
    /// retains the accepted changes, bound length, and time.
    pub fn apply_local(
        &mut self,
        state: &mut EditorState,
        transaction: Transaction,
    ) -> Result<(), CollabError> {
        self.check_state(state.text())?;
        let accepted = state.resolve_collab_transaction(transaction)?;
        self.apply_accepted_local(state, accepted)
    }

    fn apply_accepted_local(
        &mut self,
        state: &mut EditorState,
        accepted: Transaction,
    ) -> Result<(), CollabError> {
        // Keep the applied edit and the queued origin on the same scoped base.
        let (changes, _) = accepted.changes().clone().into_scoped(state.text().len())?;
        let accepted = accepted.with_changes(changes).with_default_time();
        let mut candidate = state.clone();
        candidate.apply_with_replacement_policy(accepted.clone(), true)?;
        let before = QueueSnapshot::new(self, None);
        if let Some(origin) = self.record(accepted, state.context(), candidate.context(), None)? {
            origin.capture(
                extension::origin_values(state.context()).map_err(EditError::from)?,
                extension::origin_values(candidate.context()).map_err(EditError::from)?,
                Some(before),
                Some(QueueSnapshot::new(self, Some(&origin))),
            );
        }
        *state = candidate;
        Ok(())
    }

    fn record(
        &mut self,
        transaction: Transaction,
        start: StateContext<'_>,
        state: StateContext<'_>,
        result_client_id: Option<&str>,
    ) -> Result<Option<Arc<TransactionContext>>, EditError> {
        let mut recorded = None;
        if !transaction.changes().is_empty() || self.share.is_some() {
            // A direct update or filter can return unbound changes. The sharing
            // callback and retained origin must see the same base as the update.
            let edit = VersionedChange::new(transaction.changes().clone(), start.text().len())?;
            let transaction = transaction.with_changes(edit.changes.clone());
            let origin = Arc::new(TransactionContext::new(
                transaction.with_default_time(),
                start,
                state,
            ));
            let effects = self.share.as_ref().map_or_else(Vec::new, |share| {
                share(&SharedEffectsContext {
                    transaction: &origin,
                    start,
                    result: state,
                    start_collab: self,
                    result_client_id: result_client_id.unwrap_or(&self.client_id),
                })
            });
            if !edit.changes.is_empty() || !effects.is_empty() {
                self.remember_local_id();
                self.push_pending(Update {
                    client_id: self.client_id.clone(),
                    edit,
                    effects,
                    origin: Some(origin.clone()),
                });
                self.generation = Arc::new(());
                recorded = Some(origin);
            }
        }
        self.optimistic_text = state.text().clone();
        Ok(recorded)
    }

    fn remember_local_id(&mut self) {
        if !self.local_ids.contains(&self.client_id) {
            Arc::make_mut(&mut self.local_ids).insert(self.client_id.clone());
        }
    }

    fn push_pending(&mut self, update: Update) {
        self.pending_history.append(update.clone());
        Arc::make_mut(&mut self.pending).push(update);
    }

    fn replace_pending(&mut self, pending: Vec<Update>) {
        self.pending = Arc::new(pending);
        self.pending_history = PendingHistory::base(&self.pending);
    }

    /// Apply contiguous authoritative updates, acknowledge matching local updates,
    /// and rebase any remaining local updates. The first update must start at
    /// `from_version`, which must equal the current synced version.
    ///
    /// Edits echoed for this client must match the next pending edit after mapping over
    /// earlier changes in the batch. If an authority and a client mapped the same
    /// edit through different batches and got different results, this method returns
    /// [`CollabError::MismatchedAcknowledgement`] instead of silently diverging.
    /// The receipt's change set is bound to the current editor's byte length,
    /// including pending edits, even when empty. Empty and acknowledgement-only
    /// receipts run the editor's filters and extenders too. Before the next hook,
    /// bind a concrete filter replacement to the same starting byte length and
    /// set its time if missing. A transaction that keeps the receipt annotation
    /// cannot change the prepared edit. If a filter drops the annotation on an
    /// empty or acknowledgement-only receipt, apply the replacement as a local
    /// transaction. Queue its edits and selected effects without acknowledging
    /// the batch. The receipt gets a timestamp in milliseconds since the Unix
    /// epoch before hooks run.
    pub fn receive_updates(
        &mut self,
        state: &mut EditorState,
        from_version: usize,
        updates: &[Update],
    ) -> Result<(), CollabError> {
        let Receipt { next, transaction } = self.prepare(state.text(), from_version, updates)?;
        let expected = transaction.changes().desc(state.text().len())?;
        // A fresh transaction from a filter no longer acknowledges this batch.
        let marker = AnnotationType::new();
        let accepted =
            state.resolve_collab_transaction(transaction.with_annotation(marker.of(())))?;
        let invalid = CollabError::from(EditError::from(ConfigurationError::InvalidFieldData));
        match accepted.annotation_values(&marker).count() {
            1 if receipt_changes_match(&accepted, &expected) => {
                state.apply_with_replacement_policy(accepted, true)?;
                *self = next;
                Ok(())
            }
            0 if expected.is_empty() => {
                drop(next);
                self.apply_accepted_local(state, accepted)
            }
            _ => Err(invalid),
        }
    }

    fn prepare(
        &self,
        text: &Text,
        from_version: usize,
        updates: &[Update],
    ) -> Result<Receipt, CollabError> {
        if from_version != self.version {
            return Err(CollabError::UnexpectedVersion {
                expected: self.version,
                received: from_version,
            });
        }
        self.check_state(text)?;
        if updates.is_empty() {
            return Receipt::without_edit(self.clone());
        }
        let version = self
            .version
            .checked_add(updates.len())
            .ok_or(CollabError::VersionOverflow)?;
        let mut synced_text = self.synced_text.clone();
        for update in updates {
            update.apply_to(&mut synced_text)?;
        }
        let Reconciled {
            pending,
            remote,
            effects,
        } = reconcile_receipt(&self.pending, updates, &self.client_id, &self.local_ids)?;
        let mut next = self.clone();
        next.version = version;
        next.synced_text = synced_text;
        next.replace_pending(pending);
        next.generation = Arc::new(());
        let transaction = if let Some(remote) = remote {
            remote.check_length(text.len())?;
            remote.changes.apply_to(&mut next.optimistic_text)?;
            if !next.pending.is_empty() {
                // A peer receipt relabels every remaining entry with the current ID.
                next.remember_local_id();
            }
            Transaction::new(remote.changes)
                .with_effects(effects)
                .with_remote(true)
                .with_add_to_history(false)
                .without_filtering()
        } else {
            return Receipt::without_edit(next);
        };
        Ok(Receipt::new(next, transaction))
    }

    fn check_state(&self, text: &Text) -> Result<(), CollabError> {
        if text != &self.optimistic_text {
            return Err(CollabError::StateMismatch);
        }
        Ok(())
    }
}

struct Receipt {
    next: Collab,
    transaction: Transaction,
}

impl Receipt {
    fn without_edit(next: Collab) -> Result<Self, CollabError> {
        let (changes, _) = ChangeSet::default().into_scoped(next.optimistic_text.len())?;
        Ok(Self::new(next, Transaction::new(changes)))
    }

    fn new(next: Collab, transaction: Transaction) -> Self {
        Self {
            next,
            transaction: transaction.with_default_time(),
        }
    }
}

fn receipt_changes_match(transaction: &Transaction, expected: &ChangeDesc) -> bool {
    // Effects and pending edits have already been mapped through these sections.
    transaction.changes().desc(expected.length()).as_ref() == Ok(expected)
}

fn matches_echo_geometry(expected: &ChangeDesc, echo: &ChangeDesc) -> bool {
    expected == echo
        || expected.length() == echo.length()
            && expected.new_length() == echo.new_length()
            && echo_ranges(expected).eq(echo_ranges(echo))
}

fn echo_ranges(desc: &ChangeDesc) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
    // Ignore splits in gaps and same-position insertions, but not splits in
    // replacements or deletions. Those boundaries can affect position mapping.
    let mut ranges = desc.changed_ranges().peekable();
    std::iter::from_fn(move || {
        let (old, mut new) = ranges.next()?;
        if old.is_empty() {
            while let Some((_, part)) = ranges.next_if(|(range, _)| range == &old) {
                new.end = part.end;
            }
        }
        Some((old, new))
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct VersionedChange {
    changes: ChangeSet,
    desc: ChangeDesc,
}

impl VersionedChange {
    fn new(changes: ChangeSet, old_length: usize) -> Result<Self, EditError> {
        let (changes, desc) = changes.into_scoped(old_length)?;
        Ok(Self { changes, desc })
    }

    fn check_length(&self, old_length: usize) -> Result<(), EditError> {
        if self.desc.length() != old_length {
            return Err(EditError::MismatchedLength);
        }
        Ok(())
    }

    fn map(&self, over: &ChangeDesc, before: bool) -> Result<Self, EditError> {
        self.check_length(over.length())?;
        if over.is_empty() {
            return Ok(self.clone());
        }
        Self::new(self.changes.map_desc(over, before)?, over.new_length())
    }

    fn compose(&self, after: &Self) -> Result<Self, EditError> {
        after.check_length(self.desc.new_length())?;
        let length = self.desc.length();
        Self::new(self.changes.compose(&after.changes, length)?, length)
    }

    fn matches_echo(&self, echo: &Self) -> bool {
        fn inserted_wire(changes: &ChangeSet) -> impl Iterator<Item = (u8, bool)> + '_ {
            changes.text_changes().flat_map(|(_, text)| {
                let mut cursor = text.cursor();
                std::iter::from_fn(move || cursor.next().map(|chunk| (chunk, cursor.line_break())))
                    .flat_map(|(chunk, ending)| {
                        chunk
                            .bytes()
                            .map(move |byte| (byte, ending && byte == b'\n'))
                    })
            })
        }
        matches_echo_geometry(&self.desc, &echo.desc)
            && inserted_wire(&self.changes).eq(inserted_wire(&echo.changes))
    }
}

struct Reconciled {
    pending: Vec<Update>,
    remote: Option<VersionedChange>,
    effects: Vec<StateEffect>,
}

fn reconcile_receipt(
    queue: &[Update],
    accepted: &[Update],
    current_id: &str,
    local_ids: &HashSet<String>,
) -> Result<Reconciled, CollabError> {
    let mut pending = queue;
    let mut remote: Option<VersionedChange> = None;
    let mut has_inbound_effects = false;
    for update in accepted {
        if let Some((next, rest)) = pending.split_first()
            && next.client_id == update.client_id
        {
            let matches = match &remote {
                Some(changes) => next
                    .edit
                    .map(&changes.desc, false)?
                    .matches_echo(&update.edit),
                None => next.edit.matches_echo(&update.edit),
            };
            if !matches {
                return Err(CollabError::MismatchedAcknowledgement);
            }
            if let Some(changes) = &mut remote {
                *changes = changes.map(&next.edit.desc, true)?;
            }
            pending = rest;
        } else if local_ids.contains(update.client_id()) {
            return Err(CollabError::UnexpectedAcknowledgement);
        } else {
            has_inbound_effects |= !update.effects().is_empty();
            remote = Some(match remote {
                Some(changes) => changes.compose(&update.edit)?,
                None => update.edit.clone(),
            });
        }
    }

    // Mapping calls user code. Do not start until every echo has passed.
    let mut effects = if has_inbound_effects {
        collect_inbound_effects(accepted, &queue[..queue.len() - pending.len()])
    } else {
        Vec::new()
    };
    let mut rebased = Vec::with_capacity(pending.len());
    for update in pending {
        if let Some(changes) = &mut remote {
            let edit = update.edit.map(&changes.desc, false)?;
            *changes = changes.map(&update.edit.desc, true)?;
            let mut mapped = update.with_mapped_edit(edit, &changes.desc, true);
            // A receive uses the current configuration for mapped entries.
            current_id.clone_into(&mut mapped.client_id);
            rebased.push(mapped);
        } else {
            rebased.push(update.clone());
        }
    }
    if !effects.is_empty()
        && let Some(first) = rebased.first()
    {
        let mut mapped = Cow::Borrowed(first.change_desc());
        for next in &rebased[1..] {
            mapped = Cow::Owned(mapped.compose(next.change_desc())?);
        }
        effects = StateEffect::map_all(&effects, &mapped);
    }
    Ok(Reconciled {
        pending: rebased,
        remote,
        effects,
    })
}

fn collect_inbound_effects(accepted: &[Update], mut echoes: &[Update]) -> Vec<StateEffect> {
    let mut effects = Vec::new();
    for update in accepted {
        // Map through every update, including effect-only updates and echoes.
        effects = StateEffect::map_all(&effects, update.change_desc());
        if let Some((echo, rest)) = echoes.split_first()
            && echo.client_id() == update.client_id()
        {
            echoes = rest;
        } else {
            effects.extend_from_slice(update.effects());
        }
    }
    effects
}
