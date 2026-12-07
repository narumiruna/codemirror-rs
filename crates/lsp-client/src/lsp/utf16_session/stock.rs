//! Stock editor composition. The host owns the clock, focus, pointer hit
//! testing and rendering. No command opens a URI or starts a process.
use std::{sync::LazyLock, time::Duration};

use super::{
    OverlayCommand, SessionCommand, SessionCompletionSource, SessionError, Utf16Session,
    Utf16SessionHost, command::bound,
};
use crate::lsp::{
    LanguageServerCommand, LspError, Utf16DocumentId, features::hover_tooltips_utf16,
    support::editor_keymap,
};
use crate::{
    Precedence,
    utf16::{Extension, Facet, TransactionSpec},
    view::utf16::{
        EditorView,
        keymap::keymap_input,
        tooltips::{HoverRequest, HoverTooltip},
    },
};
use codemirror_autocomplete::autocomplete::utf16::{
    autocompletion, override_deferred_completion_source,
};

pub use crate::lsp::support::{
    find_references_keymap, format_keymap, jump_to_definition_keymap, rename_keymap,
    signature_keymap,
};
mod commands;

static SIGNATURE: LazyLock<Facet<bool, Vec<bool>>> = LazyLock::new(Facet::collect);

/// Install signature event support, with optional high-priority stock bindings.
/// Call `activate_signature` after initialization and when the host token changes.
pub fn signature_help(keymap: bool) -> Extension {
    static HELP: LazyLock<Extension> = LazyLock::new(|| SIGNATURE.of(true));
    static KEYS: LazyLock<Extension> = LazyLock::new(|| {
        keymap_input(Vec::from(signature_keymap())).with_precedence(Precedence::High)
    });
    if keymap {
        Extension::group([HELP.clone(), KEYS.clone()])
    } else {
        HELP.clone()
    }
}

impl SessionCompletionSource {
    /// Install the native picker. By default it queries positional sources
    /// alongside the LSP source. An override queries only the LSP source,
    /// without changing the editor's positional language data.
    pub fn server_completion(&self, override_sources: bool) -> Extension {
        let source = if override_sources {
            override_deferred_completion_source(self.source().clone())
        } else {
            self.extension()
        };
        Extension::group([autocompletion(), source])
    }
}

/// Per-attachment handles for the public languageServerExtensions editor group.
/// Retain the handle while installed. Drive `completion` after accepted edits,
/// timer wakes and peer replies. Route pointer dwell through `hover_request`.
pub struct StockEditor {
    source: Utf16DocumentId,
    pub completion: SessionCompletionSource,
    pub hover: HoverTooltip,
}
impl StockEditor {
    pub fn new(source: Utf16DocumentId) -> Self {
        Self {
            completion: SessionCompletionSource::new(source.clone()),
            hover: hover_tooltips_utf16(Duration::ZERO),
            source,
        }
    }
    /// Install in the same attached editor. Run commands with `run_stock`.
    pub fn extension(&self) -> Extension {
        static KEYS: LazyLock<Extension> =
            LazyLock::new(|| keymap_input::<LanguageServerCommand>(editor_keymap().collect()));
        Extension::group([
            self.completion.server_completion(false),
            self.hover.extension(),
            KEYS.clone(),
            signature_help(true),
        ])
    }
    /// Drive the installed signature watcher and picker for an authorized
    /// editor after initialization, accepted updates, replies and timer wakes.
    /// This does not start a timer or dispatch a pending wire request.
    pub fn drive(
        &self,
        session: &mut Utf16Session,
        token: u64,
        host: &mut impl Utf16SessionHost,
    ) -> Result<(), SessionError> {
        if !host.overlay_allowed(&self.source, token) {
            session.unwatch_signature(&self.source);
            return Ok(());
        }
        session.activate_signature(&self.source, token, host);
        if let Some(view) = super::command::authorized_view(session.client(), &self.source, host) {
            self.completion.drive(session, view, token)?;
        }
        Ok(())
    }
    /// Queue a dwell call from this installed source. The host must revoke its
    /// token when the hit, hover source or displayed editor changes.
    pub fn hover_request(
        &self,
        session: &mut Utf16Session,
        call: HoverRequest,
        token: u64,
        host: &impl Utf16SessionHost,
    ) -> Result<bool, SessionError> {
        if call.source != self.hover.id()
            || !host.overlay_allowed(&self.source, token)
            || !host.view(self.source.uri()).is_some_and(|v| {
                bound(session.client(), v, &self.source) && self.hover.active(v.state()).is_some()
            })
            || !session.supports("hoverProvider")
        {
            return Ok(false);
        }
        session.command(
            self.source.clone(),
            SessionCommand::Overlay {
                token,
                command: OverlayCommand::Hover(call.target.pos),
            },
        )?;
        Ok(true)
    }
}

impl Utf16Session {
    /// Install the client binding and editor group on a host-supplied view.
    /// With `LanguageServerExtensions::legacy()` this is languageServerSupport:
    /// the same keys and sources, but no client diagnostics handler or sync timer.
    pub fn attach_stock(
        &self,
        view: &mut EditorView,
        uri: &str,
        language_id: &str,
    ) -> Result<StockEditor, SessionError> {
        if self
            .client
            .with_workspace(|ws| ws.file_by_uri(uri).is_some())
            || self.client.document_id(view).is_some()
        {
            return Err(LspError::DocumentAlreadyOpen(uri.into()).into());
        }
        view.dispatch(&[TransactionSpec {
            effects: &[self.client.plugin(uri, language_id).append()],
            ..Default::default()
        }])?;
        let id = self
            .client
            .document_id(view)
            .filter(|id| id.uri() == uri)
            .ok_or_else(|| LspError::MissingDocument(uri.into()))?;
        let stock = StockEditor::new(id);
        view.dispatch(&[TransactionSpec {
            effects: &[stock.extension().append()],
            ..Default::default()
        }])?;
        Ok(stock)
    }
    /// Activate automatic triggers for the installed signatureHelp extension.
    /// Call again after reconnect or a host token change.
    pub fn activate_signature(
        &self,
        source: &Utf16DocumentId,
        token: u64,
        host: &impl Utf16SessionHost,
    ) -> bool {
        if !host.view(source.uri()).is_some_and(|v| {
            bound(self.client(), v, source)
                && v.state()
                    .facet(&SIGNATURE)
                    .is_ok_and(|enabled| !enabled.is_empty())
        }) {
            self.unwatch_signature(source);
            return false;
        }
        self.watch_signature(source, token, host)
    }
    fn supports(&self, provider: &str) -> bool {
        self.rpc.server_capabilities().is_none_or(|caps| {
            caps.get(provider)
                .is_some_and(|cap| cap.is_object() || *cap == true)
        })
    }
}
