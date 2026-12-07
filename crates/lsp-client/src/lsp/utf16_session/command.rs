use super::{SessionError, Utf16SessionHost};
use crate::{
    lsp::{
        FormattingOptions, LspError, Utf16DocumentId, Utf16FormattingRequest, Utf16LspClient,
        Utf16RenameRequest, Utf16TextEdit, Utf16WorkspaceEdit,
        features::{Utf16NavigationKind, Utf16NavigationRequest, navigation_request_utf16},
        formatting_request_utf16,
        references::{Utf16ReferencesRequest, references_request_utf16},
        rename_request_utf16,
    },
    utf16::TransactionPlan,
    view::utf16::{EditorView, TransactionStep},
};

/// Commands use the originating attachment and its current primary selection at admission.
#[derive(Debug)]
pub enum SessionCommand {
    /// The host token identifies one authorized invocation, not a wire request ID.
    Overlay {
        token: u64,
        command: super::OverlayCommand,
    },
    /// Format the attached document with its current indentation settings.
    Format,
    Navigate(Utf16NavigationKind),
    References,
    Rename(Vec<u16>),
}

pub(super) enum Prepared {
    Overlay(u64, Box<super::overlays::Request>),
    Completion(
        u64,
        super::completion::Query,
        Box<crate::lsp::features::Utf16CompletionRequest>,
    ),
    Formatting(Utf16FormattingRequest),
    Navigation(Utf16NavigationRequest),
    References(Utf16ReferencesRequest),
    Rename(Utf16RenameRequest),
}

impl SessionCommand {
    // formatDocument checks only for the plugin. Other stock sources check
    // the capability before asking the client to synchronize pending edits.
    pub(super) fn capability(&self) -> Option<&'static str> {
        match self {
            Self::Format => None,
            Self::Overlay { command, .. } => Some(command.capability()),
            Self::Navigate(kind) => Some(kind.protocol().1),
            Self::References => Some("referencesProvider"),
            Self::Rename(_) => Some("renameProvider"),
        }
    }
    pub(super) fn prepare(
        self,
        client: &Utf16LspClient,
        source: &Utf16DocumentId,
        host: &impl Utf16SessionHost,
    ) -> Result<Option<Prepared>, SessionError> {
        let Some(view) = host
            .view(source.uri())
            .filter(|view| bound(client, view, source))
        else {
            return Ok(None);
        };
        let state = view.state();
        let caret = state.selection().main().head();
        Ok(match self {
            Self::Overlay { token, command } => {
                if !host.overlay_allowed(source, token) {
                    return Ok(None);
                }
                command
                    .prepare(client, source, view, host.signature(source))?
                    .map(|r| Prepared::Overlay(token, Box::new(r)))
            }
            Self::Format => {
                let unit = state
                    .facet(&codemirror_language::utf16::INDENT_UNIT)
                    .map_err(crate::EditError::from)?;
                let options = FormattingOptions {
                    tab_size: unit
                        .width(state.tab_size())
                        .try_into()
                        .map_err(|_| LspError::InvalidFormat("FormattingOptions.tabSize"))?,
                    insert_spaces: !unit.uses_tabs(),
                };
                Some(Prepared::Formatting(client.with_workspace(|ws| {
                    formatting_request_utf16(ws, source, options)
                })?))
            }
            Self::Navigate(kind) => client
                .with_workspace(|ws| navigation_request_utf16(ws, source, caret, kind))?
                .map(Prepared::Navigation),
            Self::References => client
                .with_workspace(|ws| references_request_utf16(ws, source, caret))?
                .map(Prepared::References),
            Self::Rename(name) => client
                .with_workspace(|ws| rename_request_utf16(ws, source, state, caret, &name))?
                .map(Prepared::Rename),
        })
    }
}

impl Prepared {
    pub(super) fn wire(&self) -> (&'static str, String) {
        match self {
            Self::Overlay(_, r) => r.wire(),
            Self::Completion(_, _, r) => (r.method(), r.params_json()),
            Self::Formatting(r) => (r.method(), r.params().to_string()),
            Self::Navigation(r) => (r.method(), r.params().to_string()),
            Self::References(r) => (r.method(), r.params().to_string()),
            Self::Rename(r) => (r.method(), r.params().to_json()),
        }
    }

    pub(super) fn deliver(
        self,
        session: &super::Utf16Session,
        rpc_id: crate::lsp::rpc::RequestId,
        source: &Utf16DocumentId,
        result: &str,
        host: &mut impl Utf16SessionHost,
    ) -> Result<super::SessionDelivery, SessionError> {
        let client = session.client();
        let done = |applied| super::SessionDelivery::Command {
            id: rpc_id,
            applied,
        };
        if !host
            .view(source.uri())
            .is_some_and(|v| bound(client, v, source))
        {
            return Ok(done(false));
        }
        match self {
            Self::Navigation(request) if result != "null" => {
                session.navigation(rpc_id, source, request, result, host)
            }
            Self::References(request) if result != "null" => {
                session.previews(rpc_id, source, request, result, host)
            }
            other => other.deliver_editor(client, source, result, host).map(done),
        }
    }

    fn deliver_editor(
        self,
        client: &Utf16LspClient,
        source: &Utf16DocumentId,
        result: &str,
        host: &mut impl Utf16SessionHost,
    ) -> Result<bool, SessionError> {
        match self {
            Self::Completion(token, mut query, r) => {
                if query.aborted() || !host.overlay_allowed(source, token) {
                    return Ok(false);
                }
                let reply = crate::lsp::features::Utf16ServerCompletionList::from_json(result)?;
                let list = client.with_workspace(|ws| r.resolve(ws, reply))?;
                Ok(query.finish(list))
            }
            Self::Overlay(token, r) => {
                if !host.overlay_allowed(source, token) {
                    return Ok(false);
                }
                let plan = match r.resolve(client, result, host.signature(source)) {
                    Ok(plan) => plan,
                    Err(super::SessionError::Feature(
                        crate::lsp::features::FeatureError::StaleResponse { .. },
                    )) => return Ok(false),
                    Err(e) => return Err(e),
                };
                Ok(host.present_overlay(source, token, plan))
            }
            _ if result == "null" => Ok(false),
            Self::Formatting(request) => {
                let Some(mut views) = host.authorize_updates(&[source.uri()]) else {
                    return Ok(false);
                };
                let [view] = views.as_mut_slice() else {
                    return Ok(false);
                };
                if !bound(client, view, source) {
                    return Ok(false);
                }
                let edits = Utf16TextEdit::list_from_json(result)?;
                let plan = client
                    .with_workspace(|ws| request.resolve(ws, view.state(), edits.as_deref()))?;
                publish(view, plan)
            }
            Self::Navigation(_) | Self::References(_) => unreachable!("workspace delivery"),
            Self::Rename(request) => {
                let Some(mut edit) = Utf16WorkspaceEdit::from_json(result)? else {
                    return Ok(false);
                };
                // Stock `changes` only edits open files with nonempty edit lists.
                // Versioned documentChanges retain the stricter workspace checks.
                let uris: Vec<_> = match &mut edit {
                    Utf16WorkspaceEdit::Changes(files) => {
                        client.with_workspace(|ws| {
                            files.retain(|uri, edits| {
                                !edits.is_empty() && ws.file_by_uri(uri).is_some()
                            })
                        });
                        files.keys().map(String::as_str).collect()
                    }
                    Utf16WorkspaceEdit::DocumentChanges(files) => {
                        files.iter().map(|file| file.uri.as_str()).collect()
                    }
                };
                if uris.is_empty() {
                    return Ok(false);
                }
                let Some(views) = host.workspace_updates(&uris, client) else {
                    return Ok(false);
                };
                if uris.len() != views.len() {
                    return Ok(false);
                }
                let mut editors = Vec::with_capacity(views.len());
                for (view, uri) in views.iter().zip(uris) {
                    let Some(id) = client.document_id(view) else {
                        return Ok(false);
                    };
                    if id.uri() != uri || view.state().read_only() {
                        return Ok(false);
                    }
                    editors.push((id, view.state()));
                }
                let plan = client
                    .with_workspace(|ws| {
                        request.resolve(ws, Some(&edit), |id| {
                            editors
                                .iter()
                                .find(|(bound, _)| bound.same_lifetime(id))
                                .map(|(_, state)| *state)
                        })
                    })?
                    .expect("non-null rename");
                // Resolve filters and evaluate every transaction before publishing the first view.
                let mut steps = Vec::with_capacity(views.len());
                for (doc, view) in plan.documents().iter().zip(&views) {
                    let mut proposed = TransactionPlan::new(doc.changes().clone());
                    proposed
                        .annotations
                        .push(crate::Transaction::user_event_annotation().of("rename".into()));
                    let candidate = view.state().prepare_transaction(&[proposed.as_spec()])?;
                    if &candidate.plan().changes != doc.changes() {
                        return Ok(false);
                    }
                    steps.push(TransactionStep::apply(candidate)?);
                }
                for (view, step) in views.into_iter().zip(steps) {
                    view.update([step])?;
                }
                Ok(true)
            }
        }
    }
}

pub(super) fn publish(
    view: &mut EditorView,
    plan: Option<TransactionPlan>,
) -> Result<bool, SessionError> {
    let Some(plan) = plan else { return Ok(false) };
    view.dispatch(&[plan.as_spec()])?;
    Ok(true)
}

pub(super) fn authorized_view<'a>(
    client: &Utf16LspClient,
    id: &Utf16DocumentId,
    host: &'a mut impl Utf16SessionHost,
) -> Option<&'a mut EditorView> {
    let mut views = host.authorize_updates(&[id.uri()])?;
    if views.len() != 1 {
        return None;
    }
    views.pop().filter(|view| bound(client, view, id))
}

pub(super) fn bound(client: &Utf16LspClient, view: &EditorView, id: &Utf16DocumentId) -> bool {
    client
        .document_id(view)
        .is_some_and(|current| current.same_lifetime(id))
}
