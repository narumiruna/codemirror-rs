use std::time::Duration;

use crate::{
    lsp::{LspError, Utf16DocumentId, Utf16DocumentWorkspace, features::FeatureError},
    utf16::{EditorState, Text},
    view::utf16::ViewUpdate,
};

use super::{
    Utf16SignaturePlan, Utf16SignatureRequest, Utf16SignatureTrigger, signature_request_utf16,
};

const SELECTION_DELAY: Duration = Duration::from_millis(250);

/// Host-clock signature scheduling for one lossless editor and open document.
/// The host supplies accepted updates and the displayed plan. It still owns
/// capability checks, synchronization, transport, and display.
#[derive(Debug)]
pub struct Utf16SignatureScheduler {
    id: Utf16DocumentId,
    delayed: Option<(Duration, Utf16SignaturePlan)>,
}

impl Utf16SignatureScheduler {
    pub fn new(id: Utf16DocumentId) -> Self {
        Self { id, delayed: None }
    }

    /// Observe an accepted view update. The caller must record it in the
    /// workspace once. An immediate typing trigger cancels the pending timer.
    /// Otherwise an explicit selection with a displayed plan replaces it.
    pub fn update(
        &mut self,
        now: Duration,
        update: &ViewUpdate,
        current: Option<&Utf16SignaturePlan>,
        trigger_characters: &[Vec<u16>],
        retrigger_characters: &[Vec<u16>],
    ) -> Option<Utf16SignatureStart> {
        if update.doc_changed()
            && update
                .transactions()
                .iter()
                .any(|step| step.transaction().is_user_event("input.type"))
        {
            let triggered = update
                .changes()
                .iter_changes(false)
                .filter_map(|(_, _, inserted)| {
                    Utf16SignatureTrigger::automatic(
                        [inserted.to_units().as_slice()],
                        current.is_some(),
                        trigger_characters,
                        retrigger_characters,
                    )
                })
                .last();
            if let Some(trigger) = triggered {
                self.cancel();
                return Some(self.start(update.state(), trigger, current.cloned()));
            }
        }
        if update.selection_set()
            && let Some(current) = current
        {
            self.delayed = Some((now.saturating_add(SELECTION_DELAY), current.clone()));
        }
        None
    }

    /// Start a manual request and cancel any pending selection retrigger.
    pub fn invoke(
        &mut self,
        state: &EditorState,
        current: Option<&Utf16SignaturePlan>,
    ) -> Utf16SignatureStart {
        self.cancel();
        self.start(state, Utf16SignatureTrigger::Invoked, current.cloned())
    }

    pub fn deadline(&self) -> Option<Duration> {
        self.delayed.as_ref().map(|(deadline, _)| *deadline)
    }

    /// At the deadline use the latest editor selection, but preserve the
    /// previous server data captured when the selection set the timer.
    pub fn poll(&mut self, now: Duration, state: &EditorState) -> Option<Utf16SignatureStart> {
        if now < self.deadline()? {
            return None;
        }
        let (_, current) = self.delayed.take()?;
        Some(self.start(state, Utf16SignatureTrigger::ContentChange, Some(current)))
    }

    /// Cancel the timer, for example when the host detaches the editor.
    pub fn cancel(&mut self) {
        self.delayed = None;
    }

    fn start(
        &self,
        state: &EditorState,
        trigger: Utf16SignatureTrigger,
        current: Option<Utf16SignaturePlan>,
    ) -> Utf16SignatureStart {
        Utf16SignatureStart {
            id: self.id.clone(),
            document: state.text().clone(),
            offset: state.selection().main().head(),
            trigger,
            current,
        }
    }
}

/// A request start with the caret and document captured when it became due.
/// Synchronize the workspace before preparation, and send its notifications
/// before sending the prepared request.
#[derive(Debug)]
pub struct Utf16SignatureStart {
    id: Utf16DocumentId,
    document: Text,
    offset: usize,
    trigger: Utf16SignatureTrigger,
    current: Option<Utf16SignaturePlan>,
}

impl Utf16SignatureStart {
    /// Prepare once after sync. Return no request if the draft has changed
    /// since this start. The original open lifetime must still exist.
    pub fn prepare(
        self,
        workspace: &Utf16DocumentWorkspace,
    ) -> Result<Option<Utf16SignatureRequest>, FeatureError> {
        let file = workspace
            .file(&self.id)
            .ok_or_else(|| LspError::MissingDocument(self.id.uri().into()))?;
        if file.draft() != &self.document {
            return Ok(None);
        }
        signature_request_utf16(
            workspace,
            &self.id,
            self.offset,
            self.trigger,
            self.current.as_ref(),
        )
    }
}
