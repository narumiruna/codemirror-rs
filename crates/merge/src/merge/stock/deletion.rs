//! GUI-thread adapter for the pin's cached deletion body and captured event handler.
use super::{Editor, accept_chunk, reject_chunk};
use crate::merge::{
    MergeControlKind, Utf16Chunk, Utf16MountedDeletion, Utf16UnifiedWidget, Utf16UnifiedWidgets,
    utf16_unified::{descriptor_state, fields},
};
use crate::{EditError, utf16::EditorState};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::{Rc, Weak},
    sync::Arc,
};

struct Origin {
    view: Editor,
    painted: RefCell<Option<EditorState>>,
}
#[derive(Default)]
struct Placement {
    parent: RefCell<Weak<Origin>>,
    at: Cell<usize>,
}
struct Body<T> {
    placement: Rc<Placement>,
    widget: RefCell<Arc<Utf16UnifiedWidget>>,
    node: Rc<T>,
}

/// A saved GUI callback is bound to the creating view. It never accepts a target view or an ID.
#[derive(Clone)]
pub struct DeletionCallback {
    pub kind: MergeControlKind,
    origin: Weak<Origin>,
    installation: Arc<()>,
    placement: Rc<Placement>,
}
impl DeletionCallback {
    /// Invoke the saved handler, even when the body is disconnected. The pinned
    /// Chromium resolves a disconnected body to EOF in the creating view. Use
    /// `DeletionHost::click` for ordinary input; do not look up saved handlers by stale IDs.
    pub fn invoke_saved(&self) -> Result<bool, EditError> {
        let Some(origin) = self.origin.upgrade() else {
            return Ok(false);
        };
        let state = origin.view.state();
        if !origin
            .painted
            .borrow()
            .as_ref()
            .is_some_and(|s| s.same_snapshot(&state))
            || !fields(&state)?.is_some_and(|m| Arc::ptr_eq(&self.installation, &m.installation))
        {
            return Ok(false);
        }
        let local = self
            .placement
            .parent
            .borrow()
            .upgrade()
            .is_some_and(|o| Rc::ptr_eq(&o, &origin));
        let pos = Some(if local {
            self.placement.at.get()
        } else {
            state.text().len()
        });
        match self.kind {
            MergeControlKind::Accept => accept_chunk(&origin.view, pos),
            MergeControlKind::Reject => reject_chunk(&origin.view, pos),
        }
    }
}

type Cache<T> = Rc<RefCell<HashMap<usize, Weak<Body<T>>>>>;
/// Views on the same GUI surface can reparent a body. Unrelated changes never share a node.
pub struct DeletionSurface<T>(Cache<T>);
impl<T> Default for DeletionSurface<T> {
    fn default() -> Self {
        Self(Default::default())
    }
}
impl<T> DeletionSurface<T> {
    pub fn host(&self, view: Editor) -> DeletionHost<T> {
        DeletionHost {
            surface: self.0.clone(),
            origin: Rc::new(Origin {
                view,
                painted: Default::default(),
            }),
            widgets: Default::default(),
            retained: Default::default(),
            visible: Default::default(),
        }
    }
}

pub struct DeletionHost<T> {
    surface: Cache<T>,
    origin: Rc<Origin>,
    widgets: Utf16UnifiedWidgets,
    retained: HashMap<usize, Rc<Body<T>>>,
    visible: HashSet<usize>,
}
fn key(ch: &Utf16Chunk) -> usize {
    Arc::as_ptr(ch.change_list()) as usize
}
impl<T> DeletionHost<T> {
    /// Reparent the returned GUI nodes to this view. A stolen node stays with
    /// its new parent until another mount (not just another frame).
    pub fn update(
        &mut self,
        viewport: Range<usize>,
        mut render: impl FnMut(&Utf16MountedDeletion, &[DeletionCallback]) -> T,
    ) -> Result<Vec<(Utf16MountedDeletion, Rc<T>)>, EditError> {
        let state = self.origin.view.state();
        let merge = descriptor_state(&state)?;
        self.surface
            .borrow_mut()
            .retain(|_, b| b.strong_count() != 0);
        let items = self
            .widgets
            .update_cached(&state, merge.as_deref(), viewport, |ch| {
                self.surface
                    .borrow()
                    .get(&key(ch))?
                    .upgrade()
                    .map(|b| b.widget.borrow().clone())
            })?;
        let mut visible = HashSet::new();
        let mut result = vec![];
        for item in items {
            let m = merge.as_ref().expect("mounted merge");
            let id = key(&m.chunks()[item.chunk]);
            let existing = self.surface.borrow().get(&id).and_then(Weak::upgrade);
            let body = existing.unwrap_or_else(|| {
                let placement = Rc::<Placement>::default();
                let actions = [MergeControlKind::Accept, MergeControlKind::Reject].map(|kind| {
                    DeletionCallback {
                        kind,
                        origin: Rc::downgrade(&self.origin),
                        installation: m.installation().clone(),
                        placement: placement.clone(),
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
                Rc::new(Body {
                    placement,
                    widget: RefCell::new(item.widget.clone()),
                    node: Rc::new(node),
                })
            });
            if !self.visible.contains(&id) {
                *body.placement.parent.borrow_mut() = Rc::downgrade(&self.origin);
            }
            if self.owns(&body.placement) {
                body.placement.at.set(item.at);
                result.push((item, body.node.clone()));
            }
            self.surface.borrow_mut().insert(id, Rc::downgrade(&body));
            self.retained.insert(id, body);
            visible.insert(id);
        }
        for id in self.visible.difference(&visible) {
            let p = &self.retained[id].placement;
            if self.owns(p) {
                *p.parent.borrow_mut() = Weak::new();
            }
        }
        self.visible = visible;
        self.retained.retain(|id, _| self.widgets.retains(*id));
        *self.origin.painted.borrow_mut() = Some(state);
        Ok(result)
    }
    fn owns(&self, p: &Placement) -> bool {
        p.parent
            .borrow()
            .upgrade()
            .is_some_and(|o| Rc::ptr_eq(&o, &self.origin))
    }
    /// Deliver ordinary GUI input only from a current, attached control.
    pub fn click(&self, callback: &DeletionCallback) -> Result<bool, EditError> {
        if !self.owns(&callback.placement)
            || !self
                .origin
                .painted
                .borrow()
                .as_ref()
                .is_some_and(|s| s.same_snapshot(&self.origin.view.state()))
        {
            return Ok(false);
        }
        callback.invoke_saved()
    }
    pub fn expand(&mut self, node: &Rc<T>) -> Result<Option<Utf16MountedDeletion>, EditError> {
        let state = self.origin.view.state();
        if !self
            .origin
            .painted
            .borrow()
            .as_ref()
            .is_some_and(|s| s.same_snapshot(&state))
        {
            return Ok(None);
        }
        let Some(m) = descriptor_state(&state)? else {
            return Ok(None);
        };
        for (i, ch) in m.chunks().iter().enumerate() {
            if let Some(b) = self.retained.get(&key(ch))
                && Rc::ptr_eq(node, &b.node)
                && self.owns(&b.placement)
                && self.widgets.expand(&b.widget.borrow())?
            {
                let widget = self.widgets.body(ch).expect("expanded body");
                *b.widget.borrow_mut() = widget.clone();
                return Ok(Some(Utf16MountedDeletion {
                    at: b.placement.at.get(),
                    chunk: i,
                    widget,
                }));
            }
        }
        Ok(None)
    }
}
