//! The stock editor source owns activation, debounce, abort and result replay.
//! This bridge owns only the transfer between that source and the RPC session.
use std::sync::{Arc, Mutex, Weak};

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionRequest, CompletionResultWithHooks, DeferredCompletionSource, ViewCompletions,
    deferred_completion_source,
};

use super::{Deferred, RequestId, SessionError, Utf16Session};
use crate::{
    lsp::{
        Utf16DocumentId,
        features::{Utf16CompletionList, Utf16CompletionTrigger},
    },
    utf16::Extension,
    view::utf16::EditorView,
};

#[derive(Default)]
struct Mailbox {
    start: Option<CompletionRequest>,
    reply: Option<Reply>,
}
struct Reply {
    receipt: CompletionRequest,
    token: u64,
    epoch: Option<RequestId>,
    list: Option<Utf16CompletionList>,
}

/// One deferred language-data source for one authorized editor lifetime. Install
/// `extension()` in that editor alongside native `autocompletion`. Keep this
/// handle until detach. Use `ViewCompletions::next_wake` as well as the session
/// deadline. Drive after each wake, view update, peer message or timeout.
/// Other positional sources continue to participate in the native picker.
/// On a focus or connection change, dismiss already displayed rows in the
/// old editor. Changing a token prevents publication; it does not undo a pick.
pub struct SessionCompletionSource {
    id: Utf16DocumentId,
    mailbox: Arc<Mutex<Mailbox>>,
    source: DeferredCompletionSource,
}
impl SessionCompletionSource {
    pub fn new(id: Utf16DocumentId) -> Self {
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let weak = Arc::downgrade(&mailbox);
        let source = DeferredCompletionSource::new(false, move |receipt| {
            if let Some(m) = weak.upgrade() {
                m.lock().unwrap().start = Some(receipt);
            }
        });
        Self {
            id,
            mailbox,
            source,
        }
    }
    pub(super) fn source(&self) -> &DeferredCompletionSource {
        &self.source
    }

    pub fn extension(&self) -> Extension {
        deferred_completion_source(self.source().clone())
    }

    /// Deliver replies and one due editor timer. The token is checked at RPC
    /// admission and delivery. Stop driving and revoke the token on detach.
    /// Source replay maps the additional edits of a completion before a pick.
    pub fn drive(
        &self,
        session: &mut Utf16Session,
        view: &mut EditorView,
        token: u64,
    ) -> Result<(), SessionError> {
        self.drive_with(session, view, token, |list| Some(list.into_source_result()))
    }
    /// Supply a host-specific conversion for a picker with additional actions.
    pub fn drive_with(
        &self,
        session: &mut Utf16Session,
        view: &mut EditorView,
        token: u64,
        map: impl FnOnce(Utf16CompletionList) -> Option<Arc<CompletionResultWithHooks>>,
    ) -> Result<(), SessionError> {
        if !session
            .client
            .document_id(view)
            .is_some_and(|id| id.same_lifetime(&self.id))
        {
            return Ok(());
        }
        let reply = self.mailbox.lock().unwrap().reply.take();
        if let Some(reply) = reply
            && !reply.receipt.aborted()
            && let Some(driver) = ViewCompletions::get_mut(view)
        {
            let result = reply
                .list
                .filter(|_| reply.token == token && reply.epoch == session.epoch)
                .and_then(map);
            driver
                .session
                .resolve_with_hooks(&reply.receipt, Ok(result))?;
        }
        ViewCompletions::poll(view)?;
        let Some(receipt) = self.mailbox.lock().unwrap().start.take() else {
            return Ok(());
        };
        let provider = session
            .rpc
            .server_capabilities()
            .and_then(|c| c.get("completionProvider"))
            .filter(|c| c.is_object() || **c == true);
        let trigger = provider.and_then(|provider| {
            let chars: Vec<_> = provider["triggerCharacters"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str())
                .map(|s| s.encode_utf16().collect())
                .collect();
            Utf16CompletionTrigger::for_query(
                receipt.state(),
                receipt.position(),
                receipt.explicit(),
                &chars,
            )
        });
        let query = Query {
            receipt: Some(receipt),
            token,
            epoch: session.epoch,
            mailbox: Arc::downgrade(&self.mailbox),
        };
        if let Some(trigger) = trigger
            && !query.aborted()
        {
            session.defer(Deferred::Completion(self.id.clone(), token, trigger, query))?;
        } else if let Some(driver) = ViewCompletions::get_mut(view) {
            driver.session.resolve(query.receipt(), Ok(None))?;
            query.discard();
        }
        Ok(())
    }
}

pub(super) struct Query {
    receipt: Option<CompletionRequest>,
    token: u64,
    epoch: Option<RequestId>,
    mailbox: Weak<Mutex<Mailbox>>,
}
impl Query {
    pub(super) fn receipt(&self) -> &CompletionRequest {
        self.receipt.as_ref().unwrap()
    }
    pub(super) fn aborted(&self) -> bool {
        self.mailbox.strong_count() == 0 || self.receipt().aborted()
    }
    fn discard(mut self) {
        self.receipt.take();
    }
    pub(super) fn finish(&mut self, result: Option<Utf16CompletionList>) -> bool {
        if let Some(receipt) = self.receipt.take()
            && !receipt.aborted()
            && let Some(m) = self.mailbox.upgrade()
        {
            m.lock().unwrap().reply = Some(Reply {
                receipt,
                list: result,
                token: self.token,
                epoch: self.epoch,
            });
            true
        } else {
            false
        }
    }
}
impl Drop for Query {
    fn drop(&mut self) {
        self.finish(None);
    }
}
