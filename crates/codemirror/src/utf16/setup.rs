//! Stock setup extension groups for a host-driven lossless editor.

use std::sync::LazyLock;

use crate::{
    commands::bindings::{default_keymap, history_keymap},
    language::{DEFAULT_HIGHLIGHT_STYLE, HighlightLayer},
    setup::basic_setup_bindings,
};

use super::{
    Extension, Facet, StateConfig,
    close_brackets::close_brackets,
    commands::history,
    language::{bracket_matching, fold_gutter, indent_on_input},
    search::selection_match_extension,
    theme_one_dark::highlight_layer,
    view::{
        active_lines::{highlight_active_line, highlight_active_line_gutter},
        drop_cursor::drop_cursor,
        keymap::keymap_input,
        line_numbers::line_numbers,
        selection_layers::{
            DrawSelectionOptions, crosshair_cursor_extension, draw_selection, rectangular_selection,
        },
        special_chars::highlight_special_chars,
    },
};

/// The same editor view type exported by the lossless view module.
pub use super::view::EditorView;

pub(super) static BASIC_SETUP: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|inputs| !inputs.is_empty()));

/// Compose the lossless extensions in `codemirror` 6.0.2 `basicSetup`,
/// in recipe order. Install this group at state creation to keep initial
/// multiple selections. Installing the same group more than once does not
/// duplicate registrations. No parser is installed.
///
/// The host supplies layout, draws projections, and routes ordinary typing
/// through [`super::view::EditorView::apply_input`] and history input through
/// [`super::view::EditorView::run_host_event`]. Route keys through
/// [`super::command_keys::CommandKeyDispatcher`]. As in the pin, completion
/// bindings have a highest-precedence group and a copy after folds, before
/// lint. The dispatcher checks commit characters before routing the key.
/// Hosts that supply a separate session check commit characters themselves.
/// Supply measured line blocks for
/// Fold, Unfold, and Fold All.
/// Unfold All only needs the stored fold ranges. Search installs its query
/// and panel registration on demand. Opening Diagnostics installs its batch
/// state and panel registration as needed. It does not run a linter.
/// The host renders controls and handles focus and dialogs. It supplies
/// rectangle hits and crosshair input for Alt-drag. This group does not
/// install any completion sources. It observes edits to drive installed sources;
/// the host delivers timers and replies through [`crate::autocomplete::utf16::ViewCompletions`].
pub fn basic_setup() -> Extension {
    static BASIC: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            line_numbers(Default::default()),
            highlight_active_line_gutter(),
            highlight_special_chars(),
            history(Default::default()),
            fold_gutter(Default::default()),
            draw_selection(DrawSelectionOptions::default()),
            drop_cursor(),
            StateConfig::new(&[], true).into(),
            indent_on_input(),
            highlight_layer(HighlightLayer::Fallback(DEFAULT_HIGHLIGHT_STYLE)),
            bracket_matching(Default::default()),
            close_brackets(),
            crate::autocomplete::utf16::autocompletion(),
            rectangular_selection(Default::default()),
            crosshair_cursor_extension(Default::default()),
            highlight_active_line(),
            selection_match_extension(Default::default()),
            BASIC_SETUP.of(()),
            keymap_input(basic_setup_bindings().collect()),
        ])
    });
    BASIC.clone()
}

/// Install the stock minimal group: special-character projection, history,
/// selection layers, fallback syntax highlighting, and command bindings.
/// Keep a [`super::command_keys::CommandKeyDispatcher`] per view. Supply
/// the host's measurements and routed events. No parser is installed.
pub fn minimal_setup() -> Extension {
    static MINIMAL: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            highlight_special_chars(),
            history(Default::default()),
            draw_selection(DrawSelectionOptions::default()),
            highlight_layer(HighlightLayer::Fallback(DEFAULT_HIGHLIGHT_STYLE)),
            keymap_input(
                default_keymap()
                    .into_iter()
                    .chain(history_keymap())
                    .collect(),
            ),
        ])
    });
    MINIMAL.clone()
}
