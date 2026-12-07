//! Transaction publication for a host that keeps Number selection endpoints.
//! The host owns layout, drawing, and scrolling. Unlike the checked view,
//! publishing a selection does not require converting every range to `usize`.
use super::ScrollTarget;
use codemirror_state::{
    EditError,
    utf16::numeric::{EditorState, Error, PreparedTransaction, SelectionRange, TransactionPlan},
};
use codemirror_state::{
    EffectMap,
    utf16::{StateEffect, StateEffectType},
};
use std::sync::{Arc, LazyLock};

/// A reveal whose range cannot be stored in the checked scroll effect. Read
/// either representation with `scroll_target`, including in transaction hooks.
pub static SCROLL_INTO_VIEW: LazyLock<StateEffectType<ScrollTarget<SelectionRange>>> =
    LazyLock::new(|| {
        StateEffectType::with_numeric_mapping(|target: &ScrollTarget<SelectionRange>, changes| {
            if changes.desc().is_empty() {
                return EffectMap::Keep;
            }
            match target.range.map(changes.desc(), -1.) {
                Ok(range) => EffectMap::Replace(ScrollTarget { range, ..*target }),
                Err(_) => EffectMap::Drop,
            }
        })
    });

pub fn scroll_target(effect: &StateEffect) -> Option<ScrollTarget<SelectionRange>> {
    effect.get(&SCROLL_INTO_VIEW).copied().or_else(|| {
        effect.get(&super::SCROLL_INTO_VIEW).map(|s| ScrollTarget {
            range: s.range.into(),
            x: s.x,
            y: s.y,
            x_margin: s.x_margin,
            y_margin: s.y_margin,
        })
    })
}

pub fn scroll_effect(target: ScrollTarget<SelectionRange>) -> StateEffect {
    match target.range.to_checked() {
        Ok(range) => super::SCROLL_INTO_VIEW.of(ScrollTarget {
            range,
            x: target.x,
            y: target.y,
            x_margin: target.x_margin,
            y_margin: target.y_margin,
        }),
        Err(_) => SCROLL_INTO_VIEW.of(target),
    }
}

#[derive(Debug)]
pub struct EditorView {
    state: Arc<EditorState>,
}
#[derive(Debug)]
pub struct ViewUpdate {
    pub start: Arc<EditorState>,
    pub state: Arc<EditorState>,
    pub transaction: TransactionPlan,
    /// Implicit reveal target. Explicit scroll effects remain on the transaction.
    pub reveal: Option<SelectionRange>,
}
impl EditorView {
    pub fn new(state: EditorState) -> Self {
        Self {
            state: Arc::new(state),
        }
    }
    pub fn state(&self) -> &Arc<EditorState> {
        &self.state
    }
    /// Publish the same candidate its hooks evaluated. A missing reveal target
    /// fails after field resolution and leaves the current snapshot unchanged.
    pub fn dispatch_prepared(
        &mut self,
        candidate: PreparedTransaction<'_>,
    ) -> Result<ViewUpdate, Error> {
        if !self.state.snapshot_identity().matches(candidate.start()) {
            return Err(EditError::MismatchedSnapshot.into());
        }
        let result = candidate.state()?;
        let reveal = candidate
            .plan()
            .scroll_into_view
            .then(|| result.snapshot().selection().main().ok_or(Error::TypeError))
            .transpose()?;
        let transaction = candidate.plan().clone();
        let state = Arc::new(candidate.apply()?);
        let start = std::mem::replace(&mut self.state, state.clone());
        Ok(ViewUpdate {
            start,
            state,
            transaction,
            reveal,
        })
    }
}
