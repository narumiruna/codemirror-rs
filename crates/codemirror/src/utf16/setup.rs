//! Stock setup extension groups for a host-driven lossless editor.

use std::sync::LazyLock;

use crate::{
    Precedence,
    autocomplete::completion_keymap,
    commands::bindings::{default_keymap, history_keymap},
    language::{DEFAULT_HIGHLIGHT_STYLE, HighlightLayer},
    lint::lint_keymap,
    search::search_keymap,
    setup::{SetupCommand, close_bracket_bindings, fold_bindings, map_binding},
};

use super::{
    Extension, Facet, StateConfig,
    close_brackets::close_brackets,
    history::installed_history,
    language::{bracket_matching, fold_gutter, indent_on_input},
    search::selection_match_extension,
    theme_one_dark::highlight_layer,
    view::{
        active_lines::{highlight_active_line, highlight_active_line_gutter},
        drop_cursor::drop_cursor,
        events::history_before_input,
        keymap::keymap_input,
        line_numbers::line_numbers,
        selection_layers::{
            DrawSelectionOptions, crosshair_cursor_extension, draw_selection, rectangular_selection,
        },
        special_chars::highlight_special_chars,
    },
};

pub(super) static BASIC_SETUP: LazyLock<Facet<(), bool>> =
    LazyLock::new(|| Facet::new(|inputs| !inputs.is_empty()));

/// Compose the available lossless parts of `codemirror` 6.0.2 `basicSetup`,
/// in recipe order. Install this group at state creation to keep initial
/// multiple selections. Installing the same group more than once does not
/// duplicate registrations. No parser is installed.
///
/// The host supplies layout, draws projections, and routes ordinary typing
/// through [`super::view::EditorView::apply_input`] and history input through
/// [`super::view::EditorView::run_host_event`]. Route keys through
/// [`super::command_keys::CommandKeyDispatcher`]. As in the pin, completion
/// bindings have a highest-precedence group and a copy after folds, before
/// lint. Supply a ready session to use them. For commit keys, call
/// [`super::command_keys::commit_completion_character`] before routing the key.
/// Supply measured line blocks for
/// Fold, Unfold, and Fold All.
/// Unfold All only needs the stored fold ranges. Search installs its query
/// and panel registration on demand. Opening Diagnostics installs its batch
/// state and panel registration as needed. It does not run a linter.
/// The host renders controls and handles focus and dialogs. It supplies
/// rectangle hits and crosshair input for Alt-drag. This group does not
/// install autocompletion sources or scheduling.
pub fn basic_setup() -> Extension {
    static BASIC: LazyLock<Extension> = LazyLock::new(|| {
        let completion_keys = || {
            keymap_input(
                completion_keymap()
                    .into_iter()
                    .map(|key| map_binding(key, SetupCommand::Completion))
                    .collect(),
            )
        };
        Extension::group([
            line_numbers(Default::default()),
            highlight_active_line_gutter(),
            highlight_special_chars(),
            Extension::group([
                installed_history(Default::default()),
                history_before_input(),
            ]),
            fold_gutter(Default::default()),
            draw_selection(DrawSelectionOptions::default()),
            drop_cursor(),
            StateConfig::new(&[], true).into(),
            indent_on_input(),
            highlight_layer(HighlightLayer::Fallback(DEFAULT_HIGHLIGHT_STYLE)),
            bracket_matching(Default::default()),
            close_brackets(),
            completion_keys().with_precedence(Precedence::Highest),
            rectangular_selection(Default::default()),
            crosshair_cursor_extension(Default::default()),
            highlight_active_line(),
            selection_match_extension(Default::default()),
            BASIC_SETUP.of(()),
            keymap_input(close_bracket_bindings().collect()),
            keymap_input(default_keymap()),
            keymap_input(
                search_keymap()
                    .into_iter()
                    .map(|key| map_binding(key, SetupCommand::Search))
                    .collect(),
            ),
            keymap_input(history_keymap()),
            keymap_input(fold_bindings().collect()),
            completion_keys(),
            keymap_input(
                lint_keymap()
                    .into_iter()
                    .map(|key| map_binding(key, SetupCommand::Lint))
                    .collect(),
            ),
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
            Extension::group([
                installed_history(Default::default()),
                history_before_input(),
            ]),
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
