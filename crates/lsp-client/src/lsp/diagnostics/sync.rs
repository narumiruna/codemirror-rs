use std::{
    rc::{Rc, Weak},
    time::Duration,
};

pub(in crate::lsp) const SYNC_DELAY: Duration = Duration::from_millis(500);

/// A one-shot request for the host to schedule a diagnostics sync. It does
/// not start a timer or send a message.
#[derive(Debug)]
pub struct DiagnosticsSyncTimer(Weak<()>);

impl DiagnosticsSyncTimer {
    /// Wait this long after the edit before calling [`Self::fire`].
    pub fn delay(&self) -> Duration {
        SYNC_DELAY
    }

    /// At the deadline, return whether the host should flush the workspace.
    /// A newer edit in the same view or removal of the attachment cancels
    /// this request. A flush by another operation does not cancel it.
    pub fn fire(self) -> bool {
        self.0.strong_count() != 0
    }
}

pub(in crate::lsp) struct DiagnosticsSync {
    pending: Option<Rc<()>>,
    on_schedule: Box<dyn FnMut(DiagnosticsSyncTimer)>,
}

impl DiagnosticsSync {
    pub(in crate::lsp) fn new(on_schedule: impl FnMut(DiagnosticsSyncTimer) + 'static) -> Self {
        Self {
            pending: None,
            on_schedule: Box::new(on_schedule),
        }
    }

    pub(in crate::lsp) fn schedule(&mut self) {
        let pending = Rc::new(());
        let timer = DiagnosticsSyncTimer(Rc::downgrade(&pending));
        self.pending = Some(pending);
        (self.on_schedule)(timer);
    }
}
