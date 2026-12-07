use super::*;
use crate::lsp::{
    features::Utf16NavigationKind as Jump,
    references::close_reference_panel_utf16,
    signature::{SignatureCommand, Utf16SignatureEffect, Utf16SignatureTrigger},
    utf16_session::{SessionOverlay, command::authorized_view},
};
use crate::view::utf16::panels::{
    DialogConfig, DialogFocus, DialogId, DialogInput, DialogSubmission, get_dialog, show_dialog,
};

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
const RENAME: &str = "cm-lsp-rename-panel";

impl Utf16Session {
    /// Run a command from the registered keymap or a host menu. Local commands
    /// update the authorized attachment immediately. Wire commands are admitted
    /// by `poll`. A rename sends nothing until the host submits the live dialog.
    pub fn run_stock(
        &mut self,
        source: &Utf16DocumentId,
        command: LanguageServerCommand,
        token: u64,
        host: &mut impl Utf16SessionHost,
    ) -> Result<bool, SessionError> {
        use LanguageServerCommand as C;
        let Some(view) = host
            .view(source.uri())
            .filter(|v| bound(self.client(), v, source))
        else {
            return Ok(false);
        };
        let command = match command {
            C::FormatDocument => SessionCommand::Format,
            C::JumpToDefinition => SessionCommand::Navigate(Jump::Definition),
            C::JumpToDeclaration => SessionCommand::Navigate(Jump::Declaration),
            C::JumpToTypeDefinition => SessionCommand::Navigate(Jump::TypeDefinition),
            C::JumpToImplementation => SessionCommand::Navigate(Jump::Implementation),
            C::FindReferences => SessionCommand::References,
            C::CloseReferencePanel => {
                let Some(view) = authorized_view(self.client(), source, host) else {
                    return Ok(false);
                };
                let Some(plan) = close_reference_panel_utf16(view.state()) else {
                    return Ok(false);
                };
                view.dispatch(&[plan.as_spec()])?;
                return Ok(true);
            }
            C::RenameSymbol => {
                if !self.supports("renameProvider") {
                    return Ok(false);
                }
                let Some(view) = authorized_view(self.client(), source, host) else {
                    return Ok(false);
                };
                let state = view.state();
                let Some(word) = state.word_range_at(state.selection().main().head()) else {
                    return Ok(false);
                };
                let value = state.slice_doc(word)?;
                if let Some(dialog) = get_dialog(view, &units(RENAME)) {
                    let id = dialog.id();
                    return Ok(host.refresh_rename(source, id, &value));
                }
                let dialog = show_dialog(
                    state,
                    DialogConfig {
                        classes: vec![units(RENAME)],
                        focus: DialogFocus::First,
                        label: state.phrase(&units("New name"), &[]),
                        input: Some(DialogInput {
                            name: units("name"),
                            value,
                            ..Default::default()
                        }),
                        submit_label: state.phrase(&units("rename"), &[]),
                        ..Default::default()
                    },
                );
                view.dispatch(&[dialog.transaction()])?;
                return Ok(true);
            }
            C::Signature(action) => {
                if !host.overlay_allowed(source, token) {
                    return Ok(false);
                }
                if action != SignatureCommand::Show {
                    let Some(shown) = host.signature(source) else {
                        return Ok(false);
                    };
                    if shown.uri() != source.uri()
                        || self.client.with_workspace(|ws| shown.anchor(ws)).is_err()
                    {
                        return Ok(false);
                    }
                    let next = if action == SignatureCommand::Next {
                        shown.next_signature()
                    } else {
                        shown.prev_signature()
                    };
                    if next.active_index() == shown.active_index() {
                        return Ok(true);
                    }
                    let applied = host.present_overlay(
                        source,
                        token,
                        SessionOverlay::Signature(Utf16SignatureEffect::Show(next)),
                    );
                    if applied {
                        self.client.signature_shown(source, host.signature(source));
                    }
                    return Ok(applied);
                }
                if view
                    .state()
                    .facet(&SIGNATURE)
                    .map_err(crate::EditError::from)?
                    .is_empty()
                {
                    let Some(view) = authorized_view(self.client(), source, host) else {
                        return Ok(false);
                    };
                    view.dispatch(&[TransactionSpec {
                        effects: &[signature_help(false).append()],
                        ..Default::default()
                    }])?;
                }
                self.activate_signature(source, token, host);
                // showSignatureHelp consumes the key even without a provider.
                if !self.supports("signatureHelpProvider") {
                    if host.signature(source).is_some() {
                        host.present_overlay(
                            source,
                            token,
                            SessionOverlay::Signature(Utf16SignatureEffect::Clear),
                        );
                    }
                    return Ok(true);
                }
                SessionCommand::Overlay {
                    token,
                    command: OverlayCommand::Signature(Utf16SignatureTrigger::Invoked),
                }
            }
        };
        if command
            .capability()
            .is_some_and(|provider| !self.supports(provider))
        {
            return Ok(false);
        }
        self.command(source.clone(), command)?;
        Ok(true)
    }

    /// Submit or cancel the prompt that the host rendered. Reject an old dialog
    /// ID, an unauthorized view, or a different open lifetime at the same URI.
    pub fn finish_rename(
        &mut self,
        source: &Utf16DocumentId,
        dialog: DialogId,
        name: Option<Vec<u16>>,
        host: &mut impl Utf16SessionHost,
    ) -> Result<bool, SessionError> {
        let Some(view) = authorized_view(self.client(), source, host) else {
            return Ok(false);
        };
        let class = units(RENAME);
        if get_dialog(view, &class).map(|d| d.id()) != Some(dialog) {
            return Ok(false);
        }
        let effect = match &name {
            None => dialog.cancel(),
            Some(name) => dialog.submit(DialogSubmission {
                fields: vec![(units("name"), name.clone())],
            }),
        };
        view.dispatch(&[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }])?;
        if get_dialog(view, &class).is_some_and(|d| d.id() == dialog) {
            return Ok(false);
        }
        if let Some(name) = name
            && view
                .state()
                .word_range_at(view.state().selection().main().head())
                .is_some()
        {
            self.command(source.clone(), SessionCommand::Rename(name))?;
        }
        Ok(true)
    }
}
