//! Literal command-error dialogs in the original editor, not in the first workspace view.
use super::{
    Prepared, SessionError, Utf16SessionHost, command::authorized_view, overlays::Request,
};
use crate::{
    lsp::{Utf16DocumentId, Utf16LspClient, signature::Utf16SignatureTrigger},
    view::utf16::panels::{DialogConfig, PanelPlacement, show_dialog},
};

pub(super) struct CommandError {
    source: Utf16DocumentId,
    prefix: &'static str,
    token: Option<u64>,
}

impl Prepared {
    pub(super) fn error_dialog(&self, source: &Utf16DocumentId) -> Option<CommandError> {
        let (prefix, token) = match self {
            Self::Formatting(_) => ("Formatting request failed", None),
            Self::Rename(_) => ("Rename request failed", None),
            Self::References(_) => ("Finding references failed", None),
            Self::Navigation(_) => ("Find definition failed", None),
            Self::Overlay(token, r) if matches!(r.as_ref(), Request::Signature(sig) if sig.context().trigger() == &Utf16SignatureTrigger::Invoked) => {
                ("Signature request failed", Some(*token))
            }
            _ => return None,
        };
        Some(CommandError {
            source: source.clone(),
            prefix,
            token,
        })
    }
}

impl CommandError {
    pub(super) fn show(
        self,
        client: &Utf16LspClient,
        host: &mut impl Utf16SessionHost,
        message: &str,
    ) -> Result<(), SessionError> {
        if self
            .token
            .is_some_and(|t| !host.overlay_allowed(&self.source, t))
        {
            return Ok(());
        }
        if let Some(view) = authorized_view(client, &self.source, host) {
            let mut label = view
                .state()
                .phrase(&self.prefix.encode_utf16().collect::<Vec<_>>(), &[]);
            label.extend(": ".encode_utf16());
            label.extend(message.encode_utf16());
            let dialog = show_dialog(
                view.state(),
                DialogConfig {
                    label,
                    placement: PanelPlacement::Top,
                    classes: ["cm-lsp-message", "cm-lsp-message-error"]
                        .map(|s| s.encode_utf16().collect())
                        .into(),
                    ..Default::default()
                },
            );
            view.dispatch(&[dialog.transaction()])?;
        }
        Ok(())
    }
}
