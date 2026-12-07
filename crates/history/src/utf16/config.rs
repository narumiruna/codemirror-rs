//! Typed policy providers for lossless history.

use std::{
    fmt,
    sync::{Arc, LazyLock},
};

use codemirror_state::{
    ConfigurationError, EditError, HistoryPolicy as StateHistoryPolicy,
    utf16::{CandidateUpdate, EditorState, Extension, Facet, Transaction, TransactionPlan},
};

use super::UpdateMetadata;

/// The accepted edit and its snapshots, in UTF-16 coordinates.
pub struct JoinContext<'a> {
    /// The snapshot before the edit.
    pub start: &'a EditorState,
    /// The accepted forward changes, selection, effects, and annotations.
    pub plan: &'a TransactionPlan,
    /// The applied transaction. Its state is the result used to read policy.
    pub transaction: &'a Transaction,
    /// History's grouping inputs. For direct updates, read this instead of
    /// the plan's annotations to get the caller-supplied metadata.
    pub metadata: UpdateMetadata<'a>,
}

/// Decide whether to join an eligible edit to the preceding event. The second
/// argument is whether the two edits touch in their shared document. Return
/// `Ok(true)` to join or `Ok(false)` to try the next provider. The predicate
/// runs only after the time, user event, preceding edit, and intervening
/// selection checks pass. Composition continuation can still join after all
/// predicates return false, or when the predicates are skipped.
///
/// Return an [`EditError`] to stop the update, including composition. History
/// leaves its snapshot, branches, and grouping clock unchanged. It cannot
/// roll back side effects of callbacks or transaction hooks.
pub type JoinToEvent = dyn Fn(&JoinContext<'_>, bool) -> Result<bool, EditError> + Send + Sync;

/// One contribution to the lossless history policy. Omit a key to let other
/// providers set it. Defaults apply only to keys that no input supplies.
#[derive(Clone, Default)]
pub struct HistoryConfig {
    /// Minimum branch depth. The largest supplied value wins. Default: 100.
    pub min_depth: Option<usize>,
    /// Exclusive grouping delay in milliseconds. The smallest supplied value
    /// wins. Default: 500.
    pub new_group_delay: Option<u64>,
    /// Join callbacks run in extension precedence order, stopping at the first
    /// true result or error. If none is supplied, use the adjacency rule.
    pub join_to_event: Option<Arc<JoinToEvent>>,
}

/// Combined settings for the active history providers.
pub struct HistoryPolicy {
    /// Minimum depth used when a branch stores an edit event.
    pub min_depth: usize,
    /// Exclusive time limit for grouping edits and selection steps.
    pub new_group_delay: u64,
    pub(super) joins: Vec<Arc<JoinToEvent>>,
}

impl Default for HistoryPolicy {
    fn default() -> Self {
        Self {
            min_depth: DEFAULT_DEPTH,
            new_group_delay: DEFAULT_DELAY,
            joins: Vec::new(),
        }
    }
}

impl fmt::Debug for HistoryPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryPolicy")
            .field("min_depth", &self.min_depth)
            .field("new_group_delay", &self.new_group_delay)
            .field("join_callback_count", &self.joins.len())
            .finish()
    }
}

impl HistoryPolicy {
    fn combine(inputs: &[&HistoryConfig]) -> Option<Self> {
        if inputs.is_empty() {
            return None;
        }
        Some(Self {
            min_depth: depth(inputs.iter().filter_map(|config| config.min_depth)),
            new_group_delay: delay(inputs.iter().filter_map(|config| config.new_group_delay)),
            joins: combine_joins(
                inputs
                    .iter()
                    .filter_map(|config| config.join_to_event.as_ref()),
            ),
        })
    }

    pub(super) fn join_edit(
        &self,
        context: &JoinContext<'_>,
        adjacent: bool,
    ) -> Result<bool, EditError> {
        try_joins(&self.joins, adjacent, |join| join(context, adjacent))
    }
}

const DEFAULT_DEPTH: usize = 100;
const DEFAULT_DELAY: u64 = StateHistoryPolicy::DEFAULT_DELAY;

fn depth(inputs: impl Iterator<Item = usize>) -> usize {
    inputs.max().unwrap_or(DEFAULT_DEPTH)
}

fn delay(inputs: impl Iterator<Item = u64>) -> u64 {
    inputs.min().unwrap_or(DEFAULT_DELAY)
}

fn combine_joins<'a, J: ?Sized + 'a>(inputs: impl Iterator<Item = &'a Arc<J>>) -> Vec<Arc<J>> {
    let mut joins = Vec::new();
    for join in inputs {
        // combineConfig skips a value identical to the current one. Once
        // two functions are combined, the result has a new identity.
        if !matches!(joins.as_slice(), [only] if Arc::ptr_eq(only, join)) {
            joins.push(join.clone());
        }
    }
    joins
}

fn try_joins<J: ?Sized, E>(
    joins: &[Arc<J>],
    adjacent: bool,
    mut invoke: impl FnMut(&J) -> Result<bool, E>,
) -> Result<bool, E> {
    if joins.is_empty() {
        return Ok(adjacent);
    }
    for join in joins {
        if invoke(join)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The lossless history facet. Use `of` for a static input, or `compute`,
/// `compute_many`, or `from_field` for dynamic inputs. The output is `None`
/// when there are no inputs, including when all computed lists are empty.
/// One empty [`HistoryConfig`] instead selects the Commands defaults.
/// A configuration error from a dynamic input rejects the resulting update
/// or replay with [`EditError::Configuration`].
///
/// State resolves provider order and de-duplicates cloned extensions by
/// identity. Separate extensions are separate inputs. A shared callback is
/// skipped if it is identical to the accumulated callback; after two
/// different callbacks combine, that result has its own identity.
pub static HISTORY_CONFIG: LazyLock<Facet<HistoryConfig, Option<HistoryPolicy>>> =
    LazyLock::new(|| Facet::define(HistoryPolicy::combine, |_| {}));

/// Contribute a static [`HistoryConfig`] to the result state's policy. This
/// does not install a history field or commands. Pass the state to
/// [`super::History`] to track undo and redo.
pub fn history(config: HistoryConfig) -> Extension {
    HISTORY_CONFIG.of(config)
}

/// Join an eligible installed edit. The callback can read noncyclic fields
/// and facets on the borrowed result, but cannot start transactions on it.
/// The second argument reports whether the edits touch.
pub type InstalledJoinToEvent =
    dyn Fn(&CandidateUpdate<'_>, bool) -> Result<bool, ConfigurationError> + Send + Sync;

/// Policy input for the installed field. This does not use the legacy
/// full-result [`JoinToEvent`] callback.
#[derive(Clone, Default)]
pub struct InstalledHistoryConfig {
    /// Largest supplied minimum depth wins. Default: 100.
    pub min_depth: Option<usize>,
    /// Smallest supplied exclusive delay in milliseconds wins. Default: 500.
    pub new_group_delay: Option<u64>,
    /// Try callbacks in precedence order until one joins or fails. If none
    /// are configured, join adjacent edits.
    pub join_to_event: Option<Arc<InstalledJoinToEvent>>,
}

/// Combined policy for the installed field.
pub struct InstalledHistoryPolicy {
    /// Minimum depth used when storing an edit event.
    pub min_depth: usize,
    /// Exclusive delay used for edit and selection grouping, in milliseconds.
    pub new_group_delay: u64,
    joins: Vec<Arc<InstalledJoinToEvent>>,
}

impl InstalledHistoryPolicy {
    fn combine(inputs: &[&InstalledHistoryConfig]) -> Self {
        Self {
            min_depth: depth(inputs.iter().filter_map(|config| config.min_depth)),
            new_group_delay: delay(inputs.iter().filter_map(|config| config.new_group_delay)),
            joins: combine_joins(
                inputs
                    .iter()
                    .filter_map(|config| config.join_to_event.as_ref()),
            ),
        }
    }

    pub(super) fn join_edit(
        &self,
        tr: &CandidateUpdate<'_>,
        adjacent: bool,
    ) -> Result<bool, EditError> {
        Ok(try_joins(&self.joins, adjacent, |join| join(tr, adjacent))?)
    }
}

/// Policy read from the candidate result by the installed history field.
pub static INSTALLED_HISTORY_CONFIG: LazyLock<
    Facet<InstalledHistoryConfig, InstalledHistoryPolicy>,
> = LazyLock::new(|| Facet::define(InstalledHistoryPolicy::combine, |_| {}));
