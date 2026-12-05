//! Opt-in, headless publication of one diagnostic point in a lossless editor.
//!
//! Install [`extension`], capture a [`LintDocument`] before scanning, then use
//! [`LintDocument::publication_plan`] to publish the result or clear the point.
//! Adopt the resulting state to make the change visible to [`diagnostic`]. This
//! does not schedule scans, use byte offsets, or install any view services.
//! Use [`batch`] for an installed list of ranged diagnostics.

pub mod batch;

use std::sync::{Arc, LazyLock};

use codemirror_state::{
    Assoc, EditError, MapMode, Transaction,
    utf16::{
        ChangeSet, EditorState, Extension, StateEffectType, StateField, StateFieldOptions, Text,
        TransactionPlan,
    },
};

use super::Severity;

/// The source diagnostic before any edit mapping.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PointDiagnostic {
    /// The signed UTF-16 offset reported by the source.
    pub position: isize,
    pub severity: Severity,
    /// Exact message units, which can include lone surrogates.
    pub message: Vec<u16>,
}

/// A published point and its current UTF-16 position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocatedDiagnostic {
    /// The mapped offset in UTF-16 units in the queried state.
    pub position: usize,
    /// The same source payload is retained as the point maps through edits.
    pub diagnostic: Arc<PointDiagnostic>,
}

/// Exact unit text and an opaque lint revision for a whole-document scan.
#[derive(Clone, Debug)]
pub struct LintDocument {
    text: Text,
    revision: Arc<()>,
}

impl LintDocument {
    /// Capture the text to scan. Return `None` if unit lint is not installed.
    pub fn capture(state: &EditorState) -> Result<Option<Self>, EditError> {
        Ok(state.field(&LINT)?.map(|lint| Self {
            text: state.text().clone(),
            revision: lint.revision.clone(),
        }))
    }

    /// Read the exact captured units and stored line boundaries.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Plan a no-edit, no-history replacement. Pass `None` as the result only
    /// after a successful scan found no diagnostic. Return `Ok(None)` if lint
    /// is disabled or this document revision is stale.
    ///
    /// Accept positions from zero through EOF, including surrogate interiors.
    /// For a current revision, return [`EditError::InvalidRange`] for a
    /// negative or past-EOF position, without replacing the published point.
    ///
    /// Both replacement and clear are checked again at commit. They may
    /// accompany a selection update, but not an edit. Every accepted nonempty
    /// change description, including equal-text replacement, invalidates old
    /// results. Detaching and reinstalling lint starts a new revision too.
    /// As with other plans, applying to a state of a different length returns
    /// [`EditError::MismatchedLength`].
    pub fn publication_plan(
        &self,
        state: &EditorState,
        result: Option<PointDiagnostic>,
    ) -> Result<Option<TransactionPlan>, EditError> {
        let Some(lint) = state.field(&LINT)? else {
            return Ok(None);
        };
        if !Arc::ptr_eq(&self.revision, &lint.revision) {
            return Ok(None);
        }
        let point = result
            .map(|diagnostic| {
                let position =
                    usize::try_from(diagnostic.position).map_err(|_| EditError::InvalidRange)?;
                if position > self.text.len() {
                    return Err(EditError::InvalidRange);
                }
                Ok(LocatedDiagnostic {
                    position,
                    diagnostic: Arc::new(diagnostic),
                })
            })
            .transpose()?;
        let mut plan = TransactionPlan::new(ChangeSet::of(self.text.len(), [])?);
        plan.effects.push(PUBLISH.of(Publication {
            revision: self.revision.clone(),
            point,
        }));
        plan.annotations
            .push(Transaction::add_to_history_annotation().of(false));
        Ok(Some(plan))
    }
}

/// Install the lossless point field. No source runs automatically.
pub fn extension() -> Extension {
    (&*LINT).into()
}

/// Read the current point, if any. Edits map it with [`Assoc::Before`] and
/// [`MapMode::TrackDel`]: it stays before insertions at its position and is
/// dropped if a deletion spans it strictly. Other edits, including a repair,
/// keep the mapped point until a publication replaces or clears it.
pub fn diagnostic(state: &EditorState) -> Result<Option<LocatedDiagnostic>, EditError> {
    Ok(state.field(&LINT)?.and_then(|lint| lint.point.clone()))
}

#[derive(Clone)]
struct Publication {
    revision: Arc<()>,
    point: Option<LocatedDiagnostic>,
}

static PUBLISH: LazyLock<StateEffectType<Publication>> = LazyLock::new(|| {
    StateEffectType::with_mapping(|value: &Publication, changes| {
        changes.is_empty().then(|| value.clone())
    })
});

struct LintState {
    revision: Arc<()>,
    point: Option<LocatedDiagnostic>,
}

static LINT: LazyLock<StateField<LintState>> = LazyLock::new(|| {
    StateField::define_shared(
        |_| {
            Ok(Arc::new(LintState {
                revision: Arc::new(()),
                point: None,
            }))
        },
        |previous, update| {
            let changes = update.changes();
            if !changes.is_empty() {
                let point = previous.point.as_ref().and_then(|point| {
                    let position =
                        changes.map_pos(point.position, Assoc::Before, MapMode::TrackDel)?;
                    Some(LocatedDiagnostic {
                        position,
                        diagnostic: point.diagnostic.clone(),
                    })
                });
                return Ok(Arc::new(LintState {
                    revision: Arc::new(()),
                    point,
                }));
            }
            // Without an edit, the last publication for the starting revision wins.
            let publication = update
                .transaction()
                .effects
                .iter()
                .rev()
                .filter_map(|effect| effect.get(&PUBLISH))
                .find(|value| Arc::ptr_eq(&value.revision, &previous.revision));
            Ok(match publication {
                Some(value) => Arc::new(LintState {
                    revision: previous.revision.clone(),
                    point: value.point.clone(),
                }),
                None => previous.clone(),
            })
        },
        StateFieldOptions::default(),
    )
});
