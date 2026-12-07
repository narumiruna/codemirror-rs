use serde_json::Value;

use super::{LspError, SyncKind};

/// The document queue shared by the scalar and lossless editor clients.
pub(super) struct DocumentConnection<E> {
    phase: Phase,
    queued: Vec<E>,
}

enum Phase {
    Disconnected(SyncKind),
    Initializing(SyncKind),
    Ready(SyncKind),
}

impl<E> Default for DocumentConnection<E> {
    fn default() -> Self {
        Self {
            phase: Phase::Disconnected(SyncKind::Full),
            queued: Vec::new(),
        }
    }
}

impl<E> DocumentConnection<E> {
    pub(super) fn connecting(&mut self, opens: impl FnOnce() -> Vec<E>) -> Result<(), LspError> {
        let Phase::Disconnected(sync) = self.phase else {
            return Err(LspError::AlreadyConnected);
        };
        self.queued = opens();
        self.phase = Phase::Initializing(sync);
        Ok(())
    }

    pub(super) fn connected(
        &mut self,
        capabilities: &Value,
        opens: impl FnOnce() -> Vec<E>,
    ) -> Result<(), LspError> {
        if matches!(self.phase, Phase::Ready(_)) {
            return Err(LspError::AlreadyConnected);
        }
        let sync = SyncKind::from_server_capabilities(capabilities)?;
        if matches!(self.phase, Phase::Disconnected(_)) {
            self.queued = opens();
        }
        self.phase = Phase::Ready(sync);
        Ok(())
    }

    pub(super) fn disconnected(&mut self) {
        let sync = match self.phase {
            Phase::Disconnected(sync) | Phase::Initializing(sync) | Phase::Ready(sync) => sync,
        };
        self.phase = Phase::Disconnected(sync);
        self.queued.clear();
    }

    pub(super) fn queue(&mut self, event: E) {
        if !matches!(self.phase, Phase::Disconnected(_)) {
            self.queued.push(event);
        }
    }

    pub(super) fn flush(
        &mut self,
        sync: impl FnOnce(SyncKind) -> Result<Vec<E>, LspError>,
    ) -> Result<Vec<E>, LspError> {
        let kind = match self.phase {
            Phase::Disconnected(_) => return Ok(Vec::new()),
            Phase::Initializing(kind) | Phase::Ready(kind) => kind,
        };
        self.queued.extend(sync(kind)?);
        if matches!(self.phase, Phase::Ready(_)) {
            Ok(std::mem::take(&mut self.queued))
        } else {
            Ok(Vec::new())
        }
    }

    pub(super) fn take_ready(&mut self) -> Vec<E> {
        if matches!(self.phase, Phase::Ready(_)) {
            std::mem::take(&mut self.queued)
        } else {
            Vec::new()
        }
    }

    #[cfg(unix)]
    pub(super) fn take_queued(&mut self) -> Vec<E> {
        std::mem::take(&mut self.queued)
    }
}
