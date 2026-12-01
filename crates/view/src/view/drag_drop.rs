//! Text drag and drop planning based on CodeMirror view 6.44.0.
//! See `docs/licenses/codemirror-view.txt`.

use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use super::{
    EditorView, filter_clipboard_input, filter_clipboard_output,
    keymap::{KeyModifiers, KeyPlatform},
};
use crate::{
    Assoc, ChangeDesc, EditError, EditorSelection, EditorState, Extension, Facet, MapMode,
    Transaction,
};

type MovePolicy = Arc<dyn Fn(&EditorState, TextDropTarget) -> bool + Send + Sync>;
static DRAG_MOVES_SELECTION: LazyLock<Facet<MovePolicy, Vec<MovePolicy>>> =
    LazyLock::new(Facet::collect);

/// Override the copy or move decision for a text drag from the same view.
/// Only the first policy in extension precedence order runs. Return `true`
/// to remove the source range. Without a policy, Alt on macOS or Control on
/// other platforms copies the text; otherwise the drop moves it.
pub fn drag_moves_selection(
    policy: impl Fn(&EditorState, TextDropTarget) -> bool + Send + Sync + 'static,
) -> Extension {
    DRAG_MOVES_SELECTION.of(Arc::new(policy))
}

/// The destination reported by the host's hit test at the time of the drop.
#[derive(Clone, Copy, Debug)]
pub struct TextDropTarget {
    /// A UTF-8 byte offset in the current document.
    pub position: usize,
    pub platform: KeyPlatform,
    pub modifiers: KeyModifiers,
}

/// Host-provided text. The host identifies the source view and reads files.
#[derive(Clone, Copy, Debug)]
pub enum TextDropPayload<'a> {
    /// Plain text from an active drag started by this view.
    LocalText(&'a str),
    /// Plain text from another view or application. It never removes a source range.
    ExternalText(&'a str),
    /// Decoded file contents in drop order. `None` means the file could not be read.
    Files(&'a [Option<&'a str>]),
}

/// The result of preparing a drop. Only `Ignored` leaves the event unhandled.
#[derive(Debug)]
pub enum TextDrop {
    Ignored,
    Handled,
    Apply(Transaction),
}

#[derive(Default)]
pub(super) struct TextDrag(Option<Range<usize>>);

impl TextDrag {
    pub(super) fn map(&mut self, changes: &ChangeDesc) {
        if let Some(range) = &mut self.0 {
            // Keep crossed edges after a covering replacement so a later
            // move rejects the range instead of deleting the replacement.
            let start = if range.start == range.end {
                Assoc::Before
            } else {
                Assoc::After
            };
            range.start = changes
                .map_pos(range.start, start, MapMode::Simple)
                .expect("drag source start was in the old document");
            range.end = changes
                .map_pos(range.end, Assoc::Before, MapMode::Simple)
                .expect("drag source end was in the old document");
        }
    }
}

impl<M: Clone> EditorView<M> {
    /// Start a plain-text drag and return the filtered transfer text. The
    /// source is the main selection, even with multiple selections. A host
    /// can supply the range of a draggable widget; it replaces the source
    /// when it does not overlap the main selection. Read-only views can export text.
    ///
    /// The view maps the source through accepted edits. End the drag when
    /// the host reports cancellation or completion, including across views.
    pub fn start_text_drag(
        &mut self,
        draggable_widget: Option<Range<usize>>,
    ) -> Result<String, EditError> {
        let state = self.state();
        let main = state.selection().main().range();
        let range = if let Some(widget) = draggable_widget {
            if !state.text().is_valid_range(widget.clone()) {
                return Err(EditError::InvalidRange);
            }
            if widget.start >= main.end || widget.end <= main.start {
                widget
            } else {
                main
            }
        } else {
            main
        };
        let text = state
            .slice_doc(range.clone())
            .ok_or(EditError::InvalidRange)?;
        let text = filter_clipboard_output(state, text)?;
        self.text_drag.0 = Some(range);
        Ok(text)
    }

    /// Forget this view's source range. Call this on drag end or cancellation.
    pub fn end_text_drag(&mut self) {
        self.text_drag.0 = None;
    }

    /// Prepare a drop in the current state. The transaction selects the
    /// inserted text, uses `move.drop` or `input.drop`, and does not request a
    /// scroll. The host owns focus and dispatch. Dispatch against the state
    /// used to prepare the drop. Use [`Self::update_checked`] to check host
    /// edit rules after transaction filters run.
    ///
    /// Read-only views and nonempty offers that filter to empty return
    /// `Handled`. An empty plain-text offer is ignored without running filters.
    /// A file offer skips unreadable files and files with two consecutive
    /// control characters in U+0000–U+0008 or U+000E–U+001F. It joins the
    /// remaining files with the state's line separator before filtering.
    ///
    /// An `Apply` result ends the local drag even if the host does not dispatch
    /// its transaction. Other results leave the source until drag end. An
    /// invalid destination or a crossed mapped source for a move returns
    /// [`EditError::InvalidRange`].
    pub fn prepare_text_drop(
        &mut self,
        target: TextDropTarget,
        payload: TextDropPayload<'_>,
    ) -> Result<TextDrop, EditError> {
        let state = self.state();
        if state.read_only() {
            return Ok(TextDrop::Handled);
        }
        let (text, local) = match payload {
            TextDropPayload::LocalText("")
            | TextDropPayload::ExternalText("")
            | TextDropPayload::Files([]) => {
                return Ok(TextDrop::Ignored);
            }
            TextDropPayload::LocalText(text) => (text.to_owned(), true),
            TextDropPayload::ExternalText(text) => (text.to_owned(), false),
            TextDropPayload::Files(files) => (
                files
                    .iter()
                    .filter_map(|text| *text)
                    .filter(|text| {
                        !text
                            .as_bytes()
                            .windows(2)
                            .any(|pair| pair.iter().all(|b| matches!(b, 0x00..=0x08 | 0x0e..=0x1f)))
                    })
                    .collect::<Vec<_>>()
                    .join(&state.line_break()),
                false,
            ),
        };
        let text = filter_clipboard_input(state, text)?;
        if text.is_empty() {
            return Ok(TextDrop::Handled);
        }
        let pos = target.position;
        if !state.text().is_char_boundary(pos) {
            return Err(EditError::InvalidRange);
        }
        let mut delete = None;
        if let Some(range) = self.text_drag.0.as_ref().filter(|_| local) {
            let policies = state.context().facet(&DRAG_MOVES_SELECTION)?;
            let moves = policies.first().map_or_else(
                || match target.platform {
                    KeyPlatform::Mac => !target.modifiers.alt,
                    _ => !target.modifiers.control,
                },
                |policy| policy(state, target),
            );
            if moves {
                delete = Some((range.clone(), ""));
            }
        }
        let event = if delete.is_some() {
            "move.drop"
        } else {
            "input.drop"
        };
        // Process deletion first, including when the original drop position is
        // inside the deleted range. Change specs rebase the insertion over it.
        let changes = state.changes(delete.into_iter().chain([(pos..pos, text.as_str())]))?;
        let desc = changes.desc(state.text().len())?;
        let map = |side| {
            desc.map_pos(pos, side, MapMode::Simple)
                .expect("drop position was in the old document")
        };
        let transaction = Transaction::new(changes)
            .with_selection(EditorSelection::single(
                map(Assoc::Before),
                map(Assoc::After),
            ))
            .with_user_event(event);
        self.end_text_drag();
        Ok(TextDrop::Apply(transaction))
    }
}
