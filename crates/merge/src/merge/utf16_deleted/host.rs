use std::{
    collections::HashMap,
    ops::Range,
    rc::{Rc, Weak},
};

use super::{Utf16MountedDeletion, Utf16UnifiedWidgets, unified_merge_state_utf16};
use crate::merge::{MergeControlKind, Side, accept_chunk_utf16, reject_chunk_utf16};
use crate::{
    EditError,
    utf16::{EditorState, TransactionPlan},
};

/// Bind to a host event when constructing a custom control. Resolve against
/// the live state, never the position at the time the button was created.
#[derive(Clone, Debug)]
pub struct Utf16DeletionAction {
    pub kind: MergeControlKind,
    owner: Weak<()>,
}

struct Rendered<T> {
    owner: Rc<()>,
    node: Rc<T>,
    mounted: bool,
}

/// Per-view cache of host widget bodies (including syntax paint and controls).
/// A factory can return any host handle. Keep only returned bodies mounted.
/// The cache releases its handle when the changes are rebuilt or the view drops.
pub struct Utf16DeletionHosts<T> {
    widgets: Utf16UnifiedWidgets,
    rendered: HashMap<usize, Rendered<T>>,
    state: Option<EditorState>,
}
impl<T> Default for Utf16DeletionHosts<T> {
    fn default() -> Self {
        Self {
            widgets: Default::default(),
            rendered: HashMap::new(),
            state: None,
        }
    }
}
impl<T> Utf16DeletionHosts<T> {
    /// Call once per accepted state or render viewport change. Build a new
    /// body only on first mount. Give the factory accept then reject actions,
    /// or no actions when merge controls are disabled.
    pub fn update(
        &mut self,
        state: &EditorState,
        viewport: Range<usize>,
        mut render: impl FnMut(&Utf16MountedDeletion, &[Utf16DeletionAction]) -> T,
    ) -> Result<Vec<(Utf16MountedDeletion, Rc<T>)>, EditError> {
        let visible = self.widgets.update(state, viewport)?;
        self.state = Some(state.clone());
        self.rendered.retain(|key, r| {
            r.mounted = false;
            self.widgets.retains(*key)
        });
        let Some(merge) = unified_merge_state_utf16(state)? else {
            return Ok(Vec::new());
        };
        Ok(visible
            .into_iter()
            .map(|item| {
                let id = super::mounted::key(&merge.chunks()[item.chunk]);
                let entry = self.rendered.entry(id).or_insert_with(|| {
                    let owner = Rc::new(());
                    let actions =
                        [MergeControlKind::Accept, MergeControlKind::Reject].map(|kind| {
                            Utf16DeletionAction {
                                kind,
                                owner: Rc::downgrade(&owner),
                            }
                        });
                    let node = render(
                        &item,
                        if item.widget.controls.is_some() {
                            &actions
                        } else {
                            &[]
                        },
                    );
                    Rendered {
                        owner,
                        node: Rc::new(node),
                        mounted: true,
                    }
                });
                entry.mounted = true;
                (item, entry.node.clone())
            })
            .collect())
    }

    /// Expand a gap in a mounted body. Keep the host node and its controls;
    /// update the rows from the returned body without calling the factory again.
    pub fn expand(&mut self, node: &Rc<T>) -> Result<Option<Utf16MountedDeletion>, EditError> {
        let Some(state) = &self.state else {
            return Ok(None);
        };
        let Some(merge) = unified_merge_state_utf16(state)? else {
            return Ok(None);
        };
        let Some((chunk, ch)) = merge.chunks().iter().enumerate().find(|(_, ch)| {
            self.rendered
                .get(&super::mounted::key(ch))
                .is_some_and(|r| r.mounted && Rc::ptr_eq(node, &r.node))
        }) else {
            return Ok(None);
        };
        let at = ch.range(Side::B).start;
        let Some(body) = self.widgets.body(ch) else {
            return Ok(None);
        };
        if !self.widgets.expand(&body)? {
            return Ok(None);
        }
        Ok(Some(Utf16MountedDeletion {
            at,
            chunk,
            widget: self.widgets.body(ch).expect("expanded body"),
        }))
    }

    /// Detached, replaced and foreign controls do not dispatch. Dispatch
    /// the returned plan through the live editor's normal transaction path.
    pub fn activate(
        &self,
        state: &EditorState,
        action: &Utf16DeletionAction,
    ) -> Result<Option<TransactionPlan>, EditError> {
        if !self.state.as_ref().is_some_and(|s| s.same_snapshot(state)) {
            return Ok(None);
        }
        let Some(owner) = action.owner.upgrade() else {
            return Ok(None);
        };
        let Some(merge) = unified_merge_state_utf16(state)? else {
            return Ok(None);
        };
        let Some(ch) = merge.chunks().iter().find(|ch| {
            self.rendered
                .get(&super::mounted::key(ch))
                .is_some_and(|r| r.mounted && Rc::ptr_eq(&owner, &r.owner))
        }) else {
            return Ok(None);
        };
        let at = Some(ch.range(Side::B).start);
        match action.kind {
            MergeControlKind::Accept => accept_chunk_utf16(state, at),
            MergeControlKind::Reject => reject_chunk_utf16(state, at),
        }
    }
}
