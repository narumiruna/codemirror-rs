use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        go::{GoParseJob, NAME},
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
};

use super::lr::LrLanguage;

/// An installable Go language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct GoLanguage(LrLanguage);

/// The stock permissive Go language.
pub fn go_language() -> &'static GoLanguage {
    static LANGUAGE: LazyLock<GoLanguage> =
        LazyLock::new(|| GoLanguage(LrLanguage::new(LrGrammar::Go, NAME, false)));
    &LANGUAGE
}

impl GoLanguage {
    /// Create a distinct parser identity. Omitted settings and an empty name
    /// keep the current values. Set strict to `Some(false)` to restore recovery.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self(self.0.configure(strict, name))
    }

    /// Create a distinct parser identity with updated typed node rows.
    /// The root facet controls data lookup and presence. Configured styles
    /// apply to verified, ordered grammar rows. Isolation uses the configured
    /// directions on verified nodes. State-aware folds and indentation, and
    /// configured bracket matching, also use typed rows on verified trees.
    /// An opener's `CLOSED_BY` names control default indentation even
    /// without a change to `INDENT`. An explicit `INDENT` rule takes priority.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self(self.0.with_node_props(sources))
    }

    /// Return immutable node-type rows in term order, including repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.0.node_types()
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// Return the active whole-document Go attachment's name, if installed.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Go)
    }

    /// Track Go syntax and metadata without completion sources or input
    /// handlers. An explicit line separator keeps lone CR as content. Strict
    /// mode checks the final text without recovery or checkpoint reuse.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Start a bounded editor-line job with the configured rows and strictness.
    pub fn parse_job(&self, text: Text) -> GoParseJob {
        self.0.go_parse_job(text)
    }

    /// Install caller-driven parsing instead of synchronous syntax.
    /// Use the same line policy as the synchronous attachment. A strict live
    /// parse error stops the job without rejecting edits. Edits in unread text
    /// can keep active semicolon context without retaining a completed tree.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// Return the stock metadata facet shared by all Go configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Check presence by the effective root facet at an original byte offset.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        self.0.is_active_at(state, position, side)
    }

    /// Return the whole document range if Go is attached, or one range per
    /// Markdown mount segment with the stock Go data facet. Ranges use original
    /// UTF-8 bytes and exclude Markdown markup gaps.
    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        self.0.find_regions(state)
    }

    pub(crate) fn parse_for_editor(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, ParseError> {
        self.0.parse_for_editor(text, settings)
    }

    pub(crate) fn parse_for_editor_with_lines(
        &self,
        text: Text,
        settings: StreamSettings,
        lone_cr_breaks: bool,
    ) -> Result<SupportedDocument, ParseError> {
        self.0
            .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
    }

    /// Parse original bytes, without editor line projection or fallback.
    /// Permissive mode can use bounded grammar recovery. Native limits return
    /// [`ParseError::LimitExceeded`]. Neither mode checks Go compiler rules.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }
}

impl NativeLanguageSupport {
    /// Return the shared stock handle for Go support.
    pub fn go_language(self) -> Option<&'static GoLanguage> {
        (self.language() == NativeLanguage::Go).then(go_language)
    }
}
