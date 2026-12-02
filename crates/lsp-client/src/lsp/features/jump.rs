//! Selection-and-scroll commands from CodeMirror LSP 6.3.1.
//! See `docs/licenses/codemirror-lsp-client.txt`.

use serde_json::Value;

use crate::{EditorSelection, EditorState, Transaction};

use super::{
    DefinitionTarget, DocumentWorkspace, FeatureError, FeatureRequest, NavigationKind,
    PositionLines, Range, RequestDocument, byte_range, check_navigation_source,
    decode_navigation_targets, mapped_range, navigation_request, stale,
};

type NavigationRequest = FeatureRequest<Vec<DefinitionTarget>>;

/// Prepare a jump to the definition at the primary selection head. The host
/// supplies the editor state for `uri` and flushes pending sync before preparing
/// the request. Return `None` when the document is not attached or an available
/// capabilities object does not advertise the feature. If capabilities are not
/// yet known, the host must still wait for initialization before sending.
/// Resolve the matching response with [`NavigationRequest::resolve_jump`] or,
/// for host-authorized external targets, [`NavigationRequest::resolve_jump_for_display`].
pub fn jump_to_definition(
    state: &EditorState,
    workspace: &DocumentWorkspace,
    uri: &str,
    capabilities: Option<&Value>,
) -> Result<Option<NavigationRequest>, FeatureError> {
    prepare(
        state,
        workspace,
        uri,
        capabilities,
        NavigationKind::Definition,
    )
}

/// Like [`jump_to_definition`], but request the declaration.
pub fn jump_to_declaration(
    state: &EditorState,
    workspace: &DocumentWorkspace,
    uri: &str,
    capabilities: Option<&Value>,
) -> Result<Option<NavigationRequest>, FeatureError> {
    prepare(
        state,
        workspace,
        uri,
        capabilities,
        NavigationKind::Declaration,
    )
}

/// Like [`jump_to_definition`], but request the type definition.
pub fn jump_to_type_definition(
    state: &EditorState,
    workspace: &DocumentWorkspace,
    uri: &str,
    capabilities: Option<&Value>,
) -> Result<Option<NavigationRequest>, FeatureError> {
    prepare(
        state,
        workspace,
        uri,
        capabilities,
        NavigationKind::TypeDefinition,
    )
}

/// Like [`jump_to_definition`], but request the implementation.
pub fn jump_to_implementation(
    state: &EditorState,
    workspace: &DocumentWorkspace,
    uri: &str,
    capabilities: Option<&Value>,
) -> Result<Option<NavigationRequest>, FeatureError> {
    prepare(
        state,
        workspace,
        uri,
        capabilities,
        NavigationKind::Implementation,
    )
}

fn prepare(
    state: &EditorState,
    workspace: &DocumentWorkspace,
    uri: &str,
    capabilities: Option<&Value>,
    kind: NavigationKind,
) -> Result<Option<NavigationRequest>, FeatureError> {
    let (_, capability) = kind.protocol();
    let Some(file) = workspace.file(uri) else {
        return Ok(None);
    };
    if capabilities.is_some_and(|caps| {
        !matches!(
            caps.get(capability),
            Some(Value::Bool(true) | Value::Object(_))
        )
    }) {
        return Ok(None);
    }
    if state.text() != file.draft() {
        return Err(stale(workspace, uri, file.version()));
    }
    navigation_request(workspace, uri, state.selection().main().head(), kind).map(Some)
}

impl NavigationRequest {
    /// Validate the whole response against the request snapshots. Only the
    /// first result needs a current target mapping; edits to later targets do
    /// not block the jump. Return `None` for null or empty results, or when
    /// the first target was not open at request time. Do not fall back to a
    /// later location. No URI is opened.
    pub fn resolve_jump(
        &self,
        workspace: &DocumentWorkspace,
        result: &Value,
    ) -> Result<Option<NavigationJump>, FeatureError> {
        self.resolve_jump_inner(workspace, result, false)
    }

    /// Like [`Self::resolve_jump`], but keep the first target even if it was
    /// not open at request time. Use this when the host can authorize and
    /// display other editors. Inspect [`NavigationJump::target_uri`], then
    /// pass the current state of the authorized editor to
    /// [`NavigationJump::transaction`]. If display is declined, do not jump.
    pub fn resolve_jump_for_display(
        &self,
        workspace: &DocumentWorkspace,
        result: &Value,
    ) -> Result<Option<NavigationJump>, FeatureError> {
        self.resolve_jump_inner(workspace, result, true)
    }

    fn resolve_jump_inner(
        &self,
        workspace: &DocumentWorkspace,
        result: &Value,
        allow_unopened: bool,
    ) -> Result<Option<NavigationJump>, FeatureError> {
        if result.is_null() {
            return Ok(None);
        }
        let targets = decode_navigation_targets(&self.document, workspace, result, false)?;
        Ok(targets
            .into_iter()
            .next()
            .filter(|target| allow_unopened || target.byte_range.is_some())
            .map(|target| NavigationJump {
                request: self.document.clone(),
                uri: target.uri,
                range: target.range,
            }))
    }
}

/// The first jump target. The host decides whether to display the document.
/// This plan has no file, transport, or UI side effects.
#[derive(Debug)]
pub struct NavigationJump {
    request: RequestDocument,
    uri: String,
    range: Range,
}

impl NavigationJump {
    /// The target URI, still opaque server data. Use it only to look up an
    /// authorized editor; it is not a path to open.
    pub fn target_uri(&self) -> &str {
        &self.uri
    }

    /// Build a selection-and-scroll transaction for a host-authorized editor.
    /// `editor_uri` must identify the supplied editor. A different URI declines
    /// the jump. Require a current source in the original session and reject
    /// a touched source word.
    ///
    /// If the target was open at request time, require its live draft. Remap
    /// against that draft and reject a closed or replaced target attachment or
    /// a touched target range.
    ///
    /// Otherwise, validate the range against the supplied current editor state
    /// without remapping. The editor does not have to be attached, but if the
    /// workspace now tracks the URI, a state that differs from its draft
    /// declines the jump. Apply the transaction immediately to that editor.
    pub fn transaction(
        &self,
        workspace: &DocumentWorkspace,
        editor_uri: &str,
        state: &EditorState,
    ) -> Result<Option<Transaction>, FeatureError> {
        if editor_uri != self.uri {
            return Ok(None);
        }
        check_navigation_source(&self.request, workspace)?;
        let file = workspace.file(editor_uri);
        let offset = if let Some(target) = self.request.targets.get(editor_uri) {
            let stale_target = || stale(workspace, editor_uri, target.version);
            if file.ok_or_else(stale_target)?.draft() != state.text() {
                return Err(stale_target());
            }
            let changes = self
                .request
                .mapping
                .get_mapping(editor_uri)
                .ok_or_else(stale_target)?;
            let range = byte_range(&target.index(), self.range)?;
            mapped_range(&changes, range)
                .ok_or_else(stale_target)?
                .start
        } else {
            if file.is_some_and(|file| file.draft() != state.text()) {
                return Ok(None);
            }
            let lines = if state.text().has_explicit_lines() {
                PositionLines::AttachedText
            } else {
                PositionLines::Protocol
            };
            byte_range(&lines.index(state.text()), self.range)?.start
        };
        Ok(Some(
            Transaction::default()
                .with_selection(EditorSelection::single(offset, offset))
                .with_scroll_into_view()
                .with_user_event("select.definition"),
        ))
    }
}
