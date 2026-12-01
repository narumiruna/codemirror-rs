use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        java::{JavaTop, NAME},
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
};

use super::lr::LrLanguage;

/// An installable Java language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct JavaLanguage(LrLanguage);

/// The stock permissive Java language with the `Program` top rule.
pub fn java_language() -> &'static JavaLanguage {
    static LANGUAGE: LazyLock<JavaLanguage> = LazyLock::new(|| {
        JavaLanguage(LrLanguage::new(
            LrGrammar::Java(JavaTop::Program),
            NAME,
            false,
        ))
    });
    &LANGUAGE
}

impl JavaLanguage {
    /// Create a distinct parser identity, even when all options are omitted.
    /// `None` keeps the current setting, and an empty name keeps the current
    /// name. Set strict to `Some(false)` to restore recovery.
    pub fn configure(
        &self,
        top: Option<JavaTop>,
        strict: Option<bool>,
        name: Option<&str>,
    ) -> Self {
        let top = top.unwrap_or_else(|| self.top());
        Self(self.0.configure_grammar(LrGrammar::Java(top), strict, name))
    }

    /// Create a distinct parser identity with updated node-type properties.
    /// Metadata and presence read the selected root's language data property.
    /// Verified grammar trees use the configured style rules. Local fallback
    /// and unordered trees retain stock highlighting. Java's bidi query reads
    /// configured isolate directions. State-aware folds and indentation, and
    /// configured bracket matching, also read typed rows on verified trees.
    /// State-aware indentation reads configured `CLOSED_BY` roles even when no
    /// indentation callback changes.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self(self.0.with_node_props(sources))
    }

    /// Return the 240 grammar rows in term order, including anonymous repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.0.node_types()
    }

    /// The selected Java top rule.
    pub fn top(&self) -> JavaTop {
        let LrGrammar::Java(top) = self.0.grammar() else {
            unreachable!("a Java handle always selects a Java top rule");
        };
        top
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// The name of the active whole-document Java attachment, if installed.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Java(JavaTop::Program))
    }

    /// Track synchronous syntax and metadata without input handlers or keys.
    /// Parse normalized line breaks and report original UTF-8 byte positions.
    /// A nonempty explicit line separator keeps lone CR as line content.
    /// Strict mode checks the final text without recovery.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Start a bounded parse job with the configured rows and strictness.
    /// Without an editor state, use the default line policy.
    pub fn parse_job(&self, text: Text) -> crate::language::java::JavaParseJob {
        self.0.java_parse_job(text)
    }

    /// Install opt-in viewport parsing instead of synchronous syntax.
    /// A nonempty explicit line separator keeps lone CR as line content.
    /// A strict live error stops the parse job without rejecting editor edits.
    /// Both roots can retain live work across edits in unread text.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// The stock data facet shared by both top rules and all configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Check presence by the effective root facet at an original byte position.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        self.0.is_active_at(state, position, side)
    }

    /// Return active Java ranges in original bytes and source order.
    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        self.0.find_regions(state)
    }

    /// Parse original bytes without normalizing editor line breaks. The nodes
    /// expose stock and configured style rules for the selected top rule.
    /// Permissive parsing uses bounded grammar recovery, not local editor fallback.
    /// A work limit returns [`ParseError::LimitExceeded`]. Neither setting
    /// checks Java compiler rules.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }

    pub(crate) fn parse_for_editor(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, ParseError> {
        self.parse_for_editor_with_lines(text, settings, true)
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
}

impl NativeLanguageSupport {
    /// Return the shared stock handle for Java support.
    pub fn java_language(self) -> Option<&'static JavaLanguage> {
        (self.language() == NativeLanguage::Java).then(java_language)
    }
}
