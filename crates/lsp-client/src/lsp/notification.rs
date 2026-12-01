//! Incoming notification routing from `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{
    DiagnosticPublication, LanguageServerExtensions, LspClient, LspError, WindowMessage,
    rpc::RpcMessage,
    window::{LOG_METHOD, SHOW_METHOD, server_window_message},
};

/// Handle one method. Return `true` to stop routing or `false` to continue.
/// Parameters are `None` when the peer omitted them.
pub type NotificationHandler<'a> = dyn FnMut(&LspClient, Option<&Value>) -> bool + 'a;

/// Handlers keyed by exact notification method.
pub type NotificationHandlers<'a> = BTreeMap<String, Box<NotificationHandler<'a>>>;

/// Observe a notification that no configured or stock handler claimed.
pub type UnhandledNotificationHandler<'a> = dyn FnMut(&LspClient, &str, Option<&Value>) + 'a;

/// One entry in the ordered notification extension list.
pub enum NotificationExtension<'a> {
    Handlers(NotificationHandlers<'a>),
    /// Use the bundle's diagnostics handler, if enabled.
    LanguageServer(LanguageServerExtensions),
}

/// Host-owned notification configuration. Reuse it across messages.
#[derive(Default)]
pub struct NotificationConfig<'a> {
    /// Try the matching client handler first.
    pub handlers: NotificationHandlers<'a>,
    /// Try these entries in order after the client handler declines or is absent.
    pub extensions: Vec<NotificationExtension<'a>>,
    /// Run only when there is no matching stock handler and no earlier claim.
    pub unhandled: Option<Box<UnhandledNotificationHandler<'a>>>,
}

/// A notification action for the host to perform in the originating view or log.
#[derive(Debug)]
pub enum NotificationAction {
    Diagnostics(DiagnosticPublication),
    Window(WindowMessage),
}

impl LspClient {
    /// Route a decoded peer notification; leave requests and responses alone.
    /// Try the client handler, extension handlers, stock window handlers, then
    /// the unhandled callback. A stock method is handled even when it plans no
    /// action. A diagnostics extension declines unknown files and stale
    /// versions, so routing can continue.
    ///
    /// Call this on the host's receive path. Callbacks may inspect this client.
    /// The client does not apply the returned action, start I/O, or send replies.
    /// A built-in handler that rejects malformed data returns its error without
    /// trying later handlers.
    pub fn receive_notification(
        &self,
        config: &mut NotificationConfig<'_>,
        message: &RpcMessage,
    ) -> Result<Option<NotificationAction>, LspError> {
        let RpcMessage::Notification { method, params } = message else {
            return Ok(None);
        };
        let params = params.as_ref();
        if config
            .handlers
            .get_mut(method)
            .is_some_and(|handle| handle(self, params))
        {
            return Ok(None);
        }
        for extension in &mut config.extensions {
            match extension {
                NotificationExtension::Handlers(handlers) => {
                    if handlers
                        .get_mut(method)
                        .is_some_and(|handle| handle(self, params))
                    {
                        return Ok(None);
                    }
                }
                NotificationExtension::LanguageServer(bundle) => {
                    if let Some(publication) = self.with_workspace(|workspace| {
                        bundle.receive_notification(workspace, message)
                    })? {
                        return Ok(Some(NotificationAction::Diagnostics(publication)));
                    }
                }
            }
        }
        if matches!(method.as_str(), LOG_METHOD | SHOW_METHOD) {
            return self.with_workspace(|workspace| {
                server_window_message(workspace, message)
                    .map(|action| action.map(NotificationAction::Window))
            });
        }
        if let Some(unhandled) = &mut config.unhandled {
            unhandled(self, method, params);
        }
        Ok(None)
    }
}
