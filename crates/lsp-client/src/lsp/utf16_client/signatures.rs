//! Signature timers run from accepted attachment updates, not keyboard events.
use std::{collections::BTreeMap, time::Instant};

use serde_json::Value;

use super::{Utf16DocumentId, Utf16LspClient};
use crate::{
    lsp::signature::{Utf16SignaturePlan, Utf16SignatureScheduler, Utf16SignatureStart},
    utf16::EditorState,
    view::utf16::ViewUpdate,
};

pub(super) struct SignatureInput {
    origin: Instant,
    triggers: Vec<Vec<u16>>,
    retriggers: Vec<Vec<u16>>,
    watches: BTreeMap<String, Watch>,
}
struct Watch {
    id: Utf16DocumentId,
    token: u64,
    scheduler: Utf16SignatureScheduler,
    shown: Option<Utf16SignaturePlan>,
    // Keep only the latest pending timer or unsent typing request for this view.
    timer_state: Option<EditorState>,
    ready: Option<Utf16SignatureStart>,
}

impl SignatureInput {
    pub(super) fn new(now: Instant, provider: &Value) -> Self {
        let characters = |key: &str| {
            provider[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|s| s.encode_utf16().collect())
                .collect()
        };
        Self {
            origin: now,
            triggers: characters("triggerCharacters"),
            retriggers: characters("retriggerCharacters"),
            watches: BTreeMap::new(),
        }
    }
    pub(super) fn remove(&mut self, uri: &str) {
        self.watches.remove(uri);
    }
    pub(super) fn update(
        &mut self,
        id: &Utf16DocumentId,
        update: &ViewUpdate,
        now: Instant,
    ) -> bool {
        let Some(w) = self.watches.get_mut(id.uri()) else {
            return false;
        };
        if update.selection_set() || update.doc_changed() {
            w.ready = None;
        }
        let start = w.scheduler.update(
            now - self.origin,
            update,
            w.shown.as_ref(),
            &self.triggers,
            &self.retriggers,
        );
        w.timer_state = w.scheduler.deadline().map(|_| update.state().clone());
        if start.is_some() {
            w.ready = start;
            true
        } else {
            false
        }
    }
}

impl Utf16LspClient {
    pub(in crate::lsp) fn watch_signature(
        &self,
        id: &Utf16DocumentId,
        token: u64,
        shown: Option<&Utf16SignaturePlan>,
    ) -> bool {
        let mut state = self.state.write().unwrap();
        if state.workspace.file(id).is_none() {
            return false;
        }
        let Some(input) = &mut state.signatures else {
            return false;
        };
        if let Some(watch) = input.watches.get_mut(id.uri())
            && watch.id.same_lifetime(id)
            && watch.token == token
        {
            watch.shown = shown.cloned();
            return true;
        }
        input.watches.insert(
            id.uri().into(),
            Watch {
                scheduler: Utf16SignatureScheduler::new(id.clone()),
                id: id.clone(),
                token,
                shown: shown.cloned(),
                timer_state: None,
                ready: None,
            },
        );
        true
    }
    pub(in crate::lsp) fn unwatch_signature(&self, id: &Utf16DocumentId) {
        let mut state = self.state.write().unwrap();
        if state.workspace.file(id).is_some()
            && let Some(input) = &mut state.signatures
        {
            input.remove(id.uri());
        }
    }
    pub(in crate::lsp) fn signature_shown(
        &self,
        id: &Utf16DocumentId,
        shown: Option<&Utf16SignaturePlan>,
    ) {
        if let Some(w) = self
            .state
            .write()
            .unwrap()
            .signatures
            .as_mut()
            .and_then(|s| s.watches.get_mut(id.uri()))
            && w.id.same_lifetime(id)
        {
            w.shown = shown.cloned();
        }
    }
    pub(in crate::lsp) fn cancel_signature_timer(&self, id: &Utf16DocumentId, token: u64) {
        if let Some(w) = self
            .state
            .write()
            .unwrap()
            .signatures
            .as_mut()
            .and_then(|s| s.watches.get_mut(id.uri()))
            && w.id.same_lifetime(id)
            && w.token == token
        {
            w.scheduler.cancel();
            w.timer_state = None;
            w.ready = None;
        }
    }
    pub(in crate::lsp) fn signature_deadline(&self) -> Option<Instant> {
        let state = self.state.read().unwrap();
        let s = state.signatures.as_ref()?;
        s.watches
            .values()
            .filter_map(|w| w.scheduler.deadline().map(|t| s.origin + t))
            .min()
    }
    pub(in crate::lsp) fn fire_signature_timers(&self, now: Instant) {
        if let Some(s) = &mut self.state.write().unwrap().signatures {
            for w in s.watches.values_mut() {
                if let Some(state) = &w.timer_state
                    && let Some(start) = w.scheduler.poll(now - s.origin, state)
                {
                    w.ready = Some(start);
                    w.timer_state = None;
                }
            }
        }
    }
    pub(in crate::lsp) fn signature_ready(&self) -> bool {
        self.state
            .read()
            .unwrap()
            .signatures
            .as_ref()
            .is_some_and(|s| s.watches.values().any(|w| w.ready.is_some()))
    }
    pub(in crate::lsp) fn take_signature(
        &self,
    ) -> Option<(Utf16DocumentId, u64, Utf16SignatureStart)> {
        self.state
            .write()
            .unwrap()
            .signatures
            .as_mut()?
            .watches
            .values_mut()
            .find_map(|w| w.ready.take().map(|start| (w.id.clone(), w.token, start)))
    }
}
