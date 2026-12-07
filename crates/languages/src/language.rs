//! Built-in languages and native language services.
//!
//! The generic services are also available from [`codemirror_language`].

pub mod angular;
pub mod brackets {
    pub(crate) use super::stock_brackets::node_delimiter;
    pub use codemirror_language::brackets::*;
}
pub mod cpp;
pub mod css;
pub(crate) mod editor_line_policy;
pub mod fold;
pub mod go;
mod hosted_parse;
pub mod html;
mod indent_service;
pub use codemirror_language::utf16;
mod body_fragments;
pub mod java;
pub mod javascript;
pub mod jinja;
pub mod json;
pub mod less;
pub mod lezer;
pub mod lezer_grammar;
pub mod liquid;
pub mod markdown;
mod parent_selection;
pub mod php;
pub mod python;
pub mod rust;
pub mod sass;
pub mod sql;
pub(crate) mod stock_brackets;
#[doc(hidden)]
pub mod stock_folds;
mod stylesheet_indent;
mod template_completion_utf16;
pub use body_fragments::BodyFragment;
mod template_html_overlay;
mod template_job;
mod template_mixed;
pub use template_html_overlay::{TemplateBaseOverlay, UnitMountParser};
pub use template_job::TemplateUnitParseJob;
pub use template_mixed::{
    TemplateIdleClock, TemplateLayer, TemplateMixedError, TemplateMixedParser,
    TemplateMixedUnitJob, TemplateMixedUnitWorker, TemplateViewDelivery, TemplateViewTicket,
    TemplateViewWorker, template_view_worker_utf16, template_viewport_extension_utf16,
};
#[cfg(test)]
#[path = "../tests/support/physical_chain.rs"]
mod physical_chain;
mod template_units;
pub(crate) mod unit_language;
pub mod vue;
pub mod wast;
pub mod xml;
pub mod yaml;

pub(crate) use codemirror_language::bidi;
pub use codemirror_language::{
    BidiIsolateOptions, Color, CustomTagModifier, DEFAULT_HIGHLIGHT_STYLE, HighlightContext,
    HighlightLayer, HighlightPaintRoot, HighlightProperties, HighlightResets, HighlightRule,
    HighlightSelector, HighlightSpan, HighlightStyle, HighlightTag, HighlightTheme, IndentContext,
    IndentOptions, LanguageData, LanguageId, LanguageRootId, ParseJob, ParseRequest, ParseService,
    ParseSkip, ParseSnapshot, ParseStep, StreamDocument, StreamLanguage, StreamSettings,
    StreamUpdateError, StreamViewport, StreamViewportOutput, TagModifier, TextDecoration,
    TokenTable, bidi_isolates, configured_bidi_isolates, highlighting_for,
    highlighting_for_context, highlighting_for_language, incremental_lr, language_data_provider,
    parse_service, static_highlight_style, viewport_lr, whole_document,
};
#[doc(hidden)]
pub use codemirror_state::line_projection;
pub(crate) use indent_service::has_indent_services;
pub use indent_service::{
    INDENT_UNIT, IndentDecision, IndentStyle, MarkdownCodeIndent, MarkdownWastIndent,
    get_indent_unit, get_indentation, indent_range, indent_service, indent_string,
};
pub use parent_selection::select_native_parent_syntax;

use crate::{
    ALLOW_MULTIPLE_SELECTIONS, EditError, EditorState, Text, Transaction,
    language_data::NativeLanguage,
};

/// Resolve layers using a bundled language and its parser options. `None`
/// matches only unscoped styles. See [`highlighting_for_language`].
#[must_use]
pub fn highlighting_for_native(
    layers: &[HighlightLayer<'_>],
    tags: &[HighlightTag],
    language: Option<NativeLanguage>,
    theme: HighlightTheme,
) -> HighlightProperties {
    highlighting_for_language(
        layers,
        tags,
        language.map(NativeLanguage::highlight_id),
        theme,
    )
}

pub(crate) fn tag_input_preview(
    state: &EditorState,
    text: Text,
    input: &Transaction,
) -> Result<EditorState, EditError> {
    // Plan against the post-input selection without running the editor's hooks.
    let selection = input.selection().expect("replace_selection sets selection");
    EditorState::create_from_text(
        text,
        Some(selection.clone()),
        ALLOW_MULTIPLE_SELECTIONS.of(state.allows_multiple_selections()),
    )
}

pub(crate) fn root_highlight_context(
    language: NativeLanguage,
    row: &lezer::NodeType,
) -> Option<HighlightContext> {
    row.is_top().then(|| {
        HighlightContext::new(language.highlight_id())
            .with_root(row.id(), row.data_facet().map(lezer::LanguageFacet::id))
    })
}
