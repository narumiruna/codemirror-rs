//! Headless completion, snippets, and bracket pairs from `@codemirror/autocomplete` 6.20.4.
//! See `docs/licenses/codemirror-autocomplete.txt` for the upstream MIT notice.
//!
//! Positions use UTF-8 byte offsets except in the `utf16` modules. The caller
//! drives timers, dispatches commands, and draws the completion list.

mod any_word_utf16;
mod apply_utf16;
mod bindings;
pub mod brackets;
mod collation;
mod config_utf16;
mod display_utf16;
mod hosted_utf16;
mod list_prefix;
mod matcher;
mod ranking;
pub mod session;
mod session_utf16;
pub mod snippet;
mod snippet_state;
mod source_session_utf16;
mod source_utf16;

pub use bindings::{AutocompleteCommand, close_brackets_keymap, completion_keymap, snippet_keymap};
pub use matcher::{CompletionMatch, CompletionMatcher, MatchMode};
pub use ranking::{
    Completion, CompletionResult, CompletionSection, RankedCompletion, SectionRank,
    insert_completion_text, rank_completions, rank_completions_by,
};
pub use snippet::{Snippet, SnippetSession};
pub use snippet_state::{
    active_snippet, clear_snippet, has_next_snippet_field, has_previous_snippet_field,
    next_snippet_field, previous_snippet_field, select_snippet_field_at,
    snippet_range_in_active_field, snippet_state_extension, start_snippet,
};

/// Headless sources, matching, ranking, and completion picks in exact UTF-16 units.
pub mod utf16 {
    /// Install tooltip and selected-row paint for a host-managed completion session.
    pub fn completion_paint_extension() -> codemirror_state::utf16::Extension {
        use codemirror_view::view::stock_paint::BasePaint;

        codemirror_state::utf16::Extension::group([
            BasePaint::Tooltip.extension_utf16(),
            BasePaint::Completion.extension_utf16(),
        ])
    }

    pub use super::any_word_utf16::complete_any_word;
    pub use super::apply_utf16::{
        CompletionApply, PickedCompletion, apply_completion, apply_picked_completion,
        apply_shared_completion, insert_completion_text, picked_completion,
    };
    pub use super::config_utf16::{CompletionBehavior, compare_completion_ties};
    pub use super::display_utf16::{CompletionDisplay, DisplaySettings, display_settings};
    pub use super::hosted_utf16::{
        CompletionFocus, CompletionInteraction, ViewCompletions, autocompletion,
        autocompletion_with, completion_active_effect, completion_active_request,
    };
    pub use super::matcher::{FuzzyMatcher, MatchMode, StrictMatcher};
    pub use super::ranking::{
        SectionRank,
        utf16::{
            Completion, CompletionResult, CompletionSection, RankedCompletion, compare_completions,
            rank_completions_by, rank_completions_in_state_by,
            rank_completions_in_state_with_matches_by,
        },
    };
    pub use super::session::{CompletionStatus, CompletionStep, DEFAULT_INTERACTION_DELAY};
    pub use super::session_utf16::{
        CompletionAction, CompletionRow, CompletionSession, PublishedOptions, ReadyCompletionResult,
    };
    pub use super::source_session_utf16::selectors::{
        completion_status, current_completions, selected_completion, selected_completion_index,
    };
    pub use super::source_session_utf16::{
        CompletionProvider, CompletionSourceConfig, CompletionSourceSession,
        activate_on_completion, override_completion_sources, override_deferred_completion_source,
        set_selected_completion,
    };
    pub use super::source_utf16::{
        CompletionGetMatch, CompletionRequest, CompletionResultMap, CompletionResultUpdate,
        CompletionResultWithHooks, CompletionSource, CompletionSourceResult,
        CompletionSourceWithHooks, CompletionUpdateContext, CompletionValidity,
        DeferredCompletionSource, ListSource, ListSourceResult, completion_source,
        completion_source_with_hooks, completion_sources_at, deferred_completion_source,
    };
}

/// Install the stock completion-list and tooltip paint at lowest precedence.
/// Install this alongside a host-managed [`session::CompletionSession`].
/// It does not create a session, run sources, or show a tooltip.
pub fn completion_paint_extension() -> crate::Extension {
    use codemirror_view::view::stock_paint::BasePaint;

    crate::Extension::group([
        BasePaint::Tooltip.extension(),
        BasePaint::Completion.extension(),
    ])
}
