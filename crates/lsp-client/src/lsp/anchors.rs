use std::sync::{Arc, Mutex, Weak};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AnchorKind {
    Request,
    Tooltip,
}

#[derive(Debug)]
struct AnchorOffset {
    kind: AnchorKind,
    offset: Mutex<usize>,
}

/// A position in the current draft, valid only in its tracking registry.
#[derive(Clone, Debug)]
pub(super) struct DraftAnchor(Arc<AnchorOffset>);

#[derive(Debug, Default)]
pub(super) struct DraftAnchors(Mutex<Vec<Weak<AnchorOffset>>>);

impl DraftAnchors {
    pub(super) fn track(
        &self,
        offset: usize,
        kind: AnchorKind,
        supersedes_requests: bool,
    ) -> DraftAnchor {
        let anchor = Arc::new(AnchorOffset {
            kind,
            offset: Mutex::new(offset),
        });
        let mut anchors = self.0.lock().expect("draft anchor list lock");
        anchors.retain(|anchor| {
            anchor
                .upgrade()
                .is_some_and(|anchor| !supersedes_requests || anchor.kind != AnchorKind::Request)
        });
        anchors.push(Arc::downgrade(&anchor));
        DraftAnchor(anchor)
    }

    pub(super) fn offset(&self, anchor: &DraftAnchor) -> Option<usize> {
        let anchors = self.0.lock().expect("draft anchor list lock");
        if !anchors
            .iter()
            .any(|entry| entry.as_ptr() == Arc::as_ptr(&anchor.0))
        {
            return None;
        }
        Some(*anchor.0.offset.lock().expect("draft anchor offset lock"))
    }

    pub(super) fn map(&mut self, kind: Option<AnchorKind>, map_pos: impl Fn(usize) -> usize) {
        self.0
            .get_mut()
            .expect("draft anchor list lock")
            .retain(|anchor| {
                let Some(anchor) = anchor.upgrade() else {
                    return false;
                };
                if kind.is_none_or(|kind| anchor.kind == kind) {
                    let mut offset = anchor.offset.lock().expect("draft anchor offset lock");
                    *offset = map_pos(*offset);
                }
                true
            });
    }

    pub(super) fn invalidate_requests(&mut self) {
        self.0
            .get_mut()
            .expect("draft anchor list lock")
            .retain(|anchor| {
                anchor
                    .upgrade()
                    .is_some_and(|anchor| anchor.kind != AnchorKind::Request)
            });
    }
}
