use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        java::{JavaTop, JavaUnitMode, NAME, install_java_utf16, parse_raw_utf16_ranges},
        lezer::{NodePropSource, NodeType, ParseError, PrefixBudget, PrefixClock, SyntaxTree},
        unit_language,
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
    utf16,
};

use super::lr::LrLanguage;

/// An installable Java language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct JavaLanguage(LrLanguage, utf16::Extension);

/// The stock permissive Java language with the `Program` top rule.
pub fn java_language() -> &'static JavaLanguage {
    static LANGUAGE: LazyLock<JavaLanguage> = LazyLock::new(|| {
        JavaLanguage::new(LrLanguage::new(
            LrGrammar::Java(JavaTop::Program),
            NAME,
            false,
        ))
    });
    &LANGUAGE
}

impl JavaLanguage {
    fn new(language: LrLanguage) -> Self {
        // Clones share a metadata provider; distinct handles keep their own.
        Self(language, unit_language::metadata_provider())
    }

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
        Self::new(self.0.configure_grammar(LrGrammar::Java(top), strict, name))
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
        Self::new(self.0.with_node_props(sources))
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

    /// Track Java syntax and typed metadata in a lossless editor. Only the
    /// winning unit language parses. Each document edit reparses the exact
    /// units with LF for stored breaks. A parser error rejects the state change.
    /// The shared unit bracket, fold, highlight, indentation, and parent
    /// selection queries use this tree. The optional indent-on-input extension
    /// can use the stock Java trigger. This attachment installs no input handlers.
    ///
    /// When switching from another registered unit language, strict Java
    /// checks the edited document. Installing Java in a state without a
    /// registered unit language also checks the starting document, which can
    /// reject the transaction even if the edited document is valid.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_java_utf16(self.clone(), self.1.clone(), JavaUnitMode::Direct)
    }

    /// Install caller-driven lossless parsing for the selected top rule.
    /// Use [`JavaUnitViewport`](crate::language::java::JavaUnitViewport) to
    /// stage syntax and apply a publication transaction. Folds, indentation,
    /// delimiter gaps, quote queries, and root metadata use only the published
    /// tree. A document change clears the tree. Strict parse errors do not
    /// reject edits.
    /// This attachment installs no input handlers, keys, or parse scheduler.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_java_utf16(self.clone(), self.1.clone(), JavaUnitMode::ManualViewport)
    }

    /// Install whole-document viewport parsing with state-published prefixes.
    /// The initial pass targets at most 3,000 UTF-16 units in 3,001 live rounds.
    /// Each edited candidate starts a cold pass with `edit_rounds` live rounds.
    /// A strict syntax error reached during this live pass rejects creation
    /// or the edit. Staging failures, work limits, and errors found later by
    /// the worker do not. One round can scan a whole token; input setup and
    /// staging are outside the live-round quota.
    /// Use [`JavaUnitViewport`](crate::language::java::JavaUnitViewport) or
    /// [`JavaUnitClockScheduler`](crate::language::java::JavaUnitClockScheduler)
    /// to extend coverage. State passes do not use browser timing or mapped
    /// tree fragments. This attachment installs no input handlers or keys.
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> utf16::Extension {
        self.viewport_with_budget(PrefixBudget::Rounds(edit_rounds.get()))
    }

    /// Run the stock creation and edit budget with the supplied monotonic clock.
    /// Workers on the same state share private work and mapped physical fragments.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> utf16::Extension {
        self.viewport_with_budget(PrefixBudget::Timed(PrefixClock::new(now_ms)))
    }

    pub(crate) fn viewport_with_budget(&self, budget: PrefixBudget) -> utf16::Extension {
        crate::language::java::JavaUnitClockScheduler::view_worker().with_syntax(
            install_java_utf16(
                self.clone(),
                self.1.clone(),
                JavaUnitMode::StockViewport(budget),
            ),
        )
    }

    pub(crate) fn is_strict(&self) -> bool {
        self.0.is_strict()
    }

    /// Parse selected UTF-16 ranges in an owned job. Cutoffs and tree positions
    /// count from the first range. Errors count from the start of the source.
    pub fn parse_job_utf16_ranges(
        &self,
        source: Vec<u16>,
        ranges: &[Range<usize>],
    ) -> Result<crate::language::java::JavaUnitParseJob, ParseError> {
        crate::language::java::JavaUnitParseJob::configured_ranges(
            source,
            ranges,
            self.top(),
            self.0.mount_rows(),
            self.is_strict(),
        )
    }

    /// Start a bounded parse job with the configured rows and strictness.
    /// Without an editor state, use the default line policy.
    pub fn parse_job(&self, text: Text) -> crate::language::java::JavaParseJob {
        self.0.java_parse_job(text)
    }

    /// Start an owned job with this handle's root, node rows, and strictness.
    /// Input and all positions use exact UTF-16 units. No line breaks change.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> crate::language::java::JavaUnitParseJob {
        self.0.java_unit_parse_job(source)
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

    /// Install metadata for the stock Java facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock Java facet at a UTF-16 position, including inside
    /// surrogate pairs. A standalone attachment needs a published root.
    /// Association affects mount boundaries.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if Java is active, even if the root
    /// facet changed. Otherwise return mounted ranges with the stock Java
    /// facet, excluding Markdown gaps.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Java, self.data_facet())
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

    /// Parse exact UTF-16 units with this handle's top rule, strictness, and
    /// node properties. Ranges and error offsets count code units. The parser
    /// does not change line endings or reuse parse state. To parse structured
    /// text, pass its `to_units()` output (one LF per stored break).
    /// Permissive mode can recover within native limits; either mode can return
    /// [`ParseError::LimitExceeded`].
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.0.parse_java_units(source)
    }

    /// Parse selected ranges of original UTF-16 units with this handle's top
    /// rule, node properties, and strictness. This does not schedule a
    /// viewport job or reuse parse state. See [`parse_raw_utf16_ranges`]
    /// for ranges, offsets, and limits.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16_ranges(self.top(), source, ranges, self.0.is_strict())
            .map(|tree| self.0.configure_tree(tree))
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
