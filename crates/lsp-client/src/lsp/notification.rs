//! Incoming notification routing from `@codemirror/lsp-client` 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{
    DiagnosticPublication, LanguageServerExtensions, LspClient, LspError,
    Utf16DiagnosticPublication, Utf16DocumentId, Utf16LspClient, Utf16WindowMessage, WindowMessage,
    diagnostics::{PUBLISH_METHOD, server_diagnostics_from_json_utf16},
    rpc::RpcMessage,
    window::{LOG_METHOD, SHOW_METHOD, server_window_message, server_window_message_utf16},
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

/// Handle one method. Return `true` to stop routing or `false` to continue.
/// Parameters are the original JSON text, or `None` if omitted.
pub type Utf16NotificationHandler<'a> = dyn FnMut(&Utf16LspClient, Option<&str>) -> bool + 'a;

/// Lossless handlers keyed by exact notification method.
pub type Utf16NotificationHandlers<'a> = BTreeMap<String, Box<Utf16NotificationHandler<'a>>>;

/// Observe a notification that no configured or stock handler claimed.
pub type Utf16UnhandledNotificationHandler<'a> =
    dyn FnMut(&Utf16LspClient, &str, Option<&str>) + 'a;

/// One entry in the ordered lossless notification extension list.
pub enum Utf16NotificationExtension<'a> {
    Handlers(Utf16NotificationHandlers<'a>),
    /// Enable stock push diagnostics at this point in the list.
    Diagnostics,
}

/// Host-owned lossless notification configuration. Reuse it across messages.
#[derive(Default)]
pub struct Utf16NotificationConfig<'a> {
    /// Try the matching client handler first.
    pub handlers: Utf16NotificationHandlers<'a>,
    /// Try these entries in order after the client handler declines or is absent.
    pub extensions: Vec<Utf16NotificationExtension<'a>>,
    /// Run only when there is no matching stock window method and no earlier claim.
    pub unhandled: Option<Box<Utf16UnhandledNotificationHandler<'a>>>,
}

/// A lossless notification action for the host to apply or display.
#[derive(Debug)]
pub enum Utf16NotificationAction {
    Diagnostics(Utf16DiagnosticPublication),
    Window(Utf16WindowMessage),
}

impl Utf16LspClient {
    /// Route a validated peer notification. The host separates notifications
    /// from requests and responses and supplies the original `params` JSON
    /// when available. Re-serializing a decoded scalar value can change the
    /// spelling, but not the string units. Use `None` for omitted params.
    ///
    /// Try the client handler, extension handlers, stock window handlers, then
    /// the unhandled callback. Diagnostics for unknown files or stale versions
    /// fall through. A stock window method consumes the message even if it
    /// plans no action. A built-in decoding error stops routing.
    ///
    /// Supply displayed editor IDs in workspace order for window messages.
    /// Callbacks run without the workspace lock. The client does not apply
    /// the returned action, display anything, or send replies.
    pub fn receive_notification(
        &self,
        config: &mut Utf16NotificationConfig<'_>,
        displayed: &[Utf16DocumentId],
        method: &str,
        params_json: Option<&str>,
    ) -> Result<Option<Utf16NotificationAction>, LspError> {
        self.route_notification(config, method, params_json, || displayed.to_vec())
    }

    /// Look up displayed editors only if no earlier callback claimed a show
    /// notification. Do not call host code while the workspace is locked.
    pub(super) fn route_notification(
        &self,
        config: &mut Utf16NotificationConfig<'_>,
        method: &str,
        params_json: Option<&str>,
        displayed: impl FnOnce() -> Vec<Utf16DocumentId>,
    ) -> Result<Option<Utf16NotificationAction>, LspError> {
        if config
            .handlers
            .get_mut(method)
            .is_some_and(|handle| handle(self, params_json))
        {
            return Ok(None);
        }
        for extension in &mut config.extensions {
            match extension {
                Utf16NotificationExtension::Handlers(handlers) => {
                    if handlers
                        .get_mut(method)
                        .is_some_and(|handle| handle(self, params_json))
                    {
                        return Ok(None);
                    }
                }
                Utf16NotificationExtension::Diagnostics if method == PUBLISH_METHOD => {
                    if let Some(publication) = self.with_workspace(|workspace| {
                        server_diagnostics_from_json_utf16(workspace, params_json.unwrap_or("null"))
                    })? {
                        return Ok(Some(Utf16NotificationAction::Diagnostics(publication)));
                    }
                }
                Utf16NotificationExtension::Diagnostics => {}
            }
        }
        if matches!(method, LOG_METHOD | SHOW_METHOD) {
            let displayed = if method == SHOW_METHOD {
                displayed()
            } else {
                Vec::new()
            };
            return self.with_workspace(|workspace| {
                server_window_message_utf16(
                    workspace,
                    &displayed,
                    method,
                    params_json.unwrap_or("null"),
                )
                .map(|action| action.map(Utf16NotificationAction::Window))
            });
        }
        if let Some(unhandled) = &mut config.unhandled {
            unhandled(self, method, params_json);
        }
        Ok(None)
    }
}
