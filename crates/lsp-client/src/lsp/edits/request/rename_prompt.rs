use std::fmt;

use serde_json::Value;

use crate::{
    EditorState, Transaction,
    view::panels::{
        DialogConfig, DialogContent, DialogFocus, DialogId, DialogInput, DialogOutcome, PanelEvent,
        PanelPlacement, get_dialog, get_panel, show_dialog,
    },
};

use super::{
    DocumentChanges, DocumentWorkspace, EditRequest, FeatureError, WorkspaceMapping,
    prepare_rename, stale,
};

const CLASS: &str = "cm-lsp-rename-panel";
const FIELD: &str = "name";

/// What the host should do when it invokes the rename command.
#[derive(Debug)]
pub enum RenamePromptAction {
    /// Dispatch the transaction and keep the prompt for its dialog outcome.
    /// On mount, focus the `name` input and select its entire value.
    Open {
        prompt: RenamePrompt,
        transaction: Transaction,
    },
    /// Replace the existing dialog's `name` input and select its entire value.
    /// Keep its original prompt. This action does not dispatch a transaction.
    Refresh { id: DialogId, value: String },
}

/// Plan the rename prompt at the primary selection head. Return `None` if
/// there is no word, the URI is not attached, or known capabilities do not
/// advertise rename. The word follows the editor's language data. The host
/// supplies the attached editor state and owns key handling and dialog focus.
/// Opening or refreshing the prompt does not sync, send requests, or edit files.
pub fn rename_symbol(
    state: &EditorState,
    workspace: &DocumentWorkspace,
    uri: &str,
    capabilities: Option<&Value>,
) -> Result<Option<RenamePromptAction>, FeatureError> {
    let Some(file) = workspace.file(uri) else {
        return Ok(None);
    };
    if capabilities.is_some_and(|caps| {
        !matches!(
            caps.get("renameProvider"),
            Some(Value::Bool(true) | Value::Object(_))
        )
    }) {
        return Ok(None);
    }
    if state.text() != file.draft() {
        return Err(stale(uri, file.version(), workspace));
    }
    let Some(word) = state.word_range_at(state.selection().main().head()) else {
        return Ok(None);
    };
    let value = state.text().as_str()[word].to_owned();
    if let Some(dialog) = get_dialog(state, CLASS) {
        return Ok(Some(RenamePromptAction::Refresh {
            id: dialog.id(),
            value,
        }));
    }
    let dialog = show_dialog(
        state,
        DialogConfig {
            placement: PanelPlacement::Bottom,
            classes: vec![CLASS.into()],
            focus: DialogFocus::First,
            content: DialogContent::Prompt {
                label: state.phrase("New name", &[]),
                input: Some(DialogInput {
                    name: FIELD.into(),
                    value,
                    ..DialogInput::default()
                }),
                submit_label: state.phrase("rename", &[]),
            },
        },
    );
    Ok(Some(RenamePromptAction::Open {
        prompt: RenamePrompt {
            id: dialog.id,
            uri: uri.into(),
            version: file.version(),
            mapping: workspace.workspace_mapping(),
        },
        transaction: dialog.transaction,
    }))
}

/// An opening of the rename prompt tied to its originating attachment.
pub struct RenamePrompt {
    id: DialogId,
    uri: String,
    version: i32,
    mapping: WorkspaceMapping,
}

impl RenamePrompt {
    pub fn id(&self) -> DialogId {
        self.id
    }

    /// Prepare a request only for the matching accepted panel submission from
    /// the originating editor. Keep the event for queue retries. Discard it
    /// after sending. Return `None` for dismissal, unrelated events, or a
    /// caret no longer on a word. Request at the start of the current word,
    /// not the caret or the position where the prompt opened.
    /// Flush pending document changes before preparation. The host checks
    /// readiness and capability before sending, matches the RPC ID, and
    /// decides whether to apply the separately validated edit plan.
    pub fn prepare_request(
        &self,
        state: &EditorState,
        workspace: &DocumentWorkspace,
        event: &PanelEvent,
    ) -> Result<Option<EditRequest<Vec<DocumentChanges>>>, FeatureError> {
        let PanelEvent::DialogFinished(id, DialogOutcome::Submitted(submission)) = event else {
            return Ok(None);
        };
        if *id != self.id || get_panel(state, self.id.panel_id()).is_some() {
            return Ok(None);
        }
        let Some((_, name)) = submission.fields.iter().find(|(field, _)| field == FIELD) else {
            return Ok(None);
        };
        let uri = &self.uri;
        if !self.mapping.belongs_to(workspace)
            || self.mapping.get_mapping(uri).is_none()
            || workspace.file(uri).map(|file| file.draft()) != Some(state.text())
        {
            return Err(stale(uri, self.version, workspace));
        }
        let Some(word) = state.word_range_at(state.selection().main().head()) else {
            return Ok(None);
        };
        prepare_rename(workspace, uri, word.start, name, Some(word)).map(Some)
    }
}

impl fmt::Debug for RenamePrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenamePrompt")
            .field("id", &self.id)
            .field("uri", &self.uri)
            .finish_non_exhaustive()
    }
}
