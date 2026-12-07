use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        lezer::{NodePropSource, NodeType, ParseError, PrefixBudget, PrefixClock, SyntaxTree},
        rust::{NAME, RustParseJob, RustUnitMode, RustUnitParseJob, install_rust_utf16},
        unit_language,
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
    utf16,
};

use super::lr::LrLanguage;

/// An installable Rust language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct RustLanguage(LrLanguage, utf16::Extension);

/// The stock permissive Rust language.
pub fn rust_language() -> &'static RustLanguage {
    static LANGUAGE: LazyLock<RustLanguage> =
        LazyLock::new(|| RustLanguage::new(LrLanguage::new(LrGrammar::Rust, NAME, false)));
    &LANGUAGE
}

impl RustLanguage {
    fn new(language: LrLanguage) -> Self {
        // Clones share a metadata provider; distinct handles keep their own.
        Self(language, unit_language::metadata_provider())
    }

    /// Create a distinct parser identity with the same grammar and metadata.
    /// `None` keeps the current setting. An empty name also keeps the current
    /// name. Set strict to `Some(false)` to restore recovery.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self::new(self.0.configure(strict, name))
    }

    /// Create a distinct parser identity with updated typed node rows.
    /// The root's language data property controls metadata lookup and presence.
    /// Attached fold queries, configured bracket queries, and isolation
    /// marks read these rows. For state-aware indentation without an explicit
    /// `INDENT` rule, the first child's `CLOSED_BY` property selects delimiter
    /// indentation. An empty list enables that strategy without a matching
    /// closer. Configured styles apply on ordered grammar rows.
    /// Lossless fold and indent queries read `UNIT_FOLD` and `UNIT_INDENT`.
    /// State-free folding, indentation, and legacy bracket matching keep
    /// their stock rules.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self::new(self.0.with_node_props(sources))
    }

    /// Return the immutable node-type rows in term order, including repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.0.node_types()
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// The name of the active whole-document Rust attachment, if installed.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Rust)
    }

    /// Track synchronous syntax and metadata without input handlers or keys.
    /// A nonempty explicit separator keeps lone CR as line content. Strict
    /// mode checks the final text without recovery or checkpoint reuse.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Track synchronous Rust syntax and typed metadata in a lossless editor.
    /// Only the winning unit language parses. Edits reparse the exact stored
    /// units with LF for stored breaks. This installs no input handlers.
    ///
    /// Strict Rust checks the edited text when switching from another registered
    /// unit language. A first install in a state without a unit language can
    /// also reject the starting text, even if the edit would make it valid.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_rust_utf16(self.clone(), self.1.clone(), RustUnitMode::Direct)
    }

    /// Install caller-driven lossless parsing instead of synchronous syntax.
    /// Use [`RustUnitViewport`](crate::language::rust::RustUnitViewport) to stage
    /// a tree and publish it through a transaction. Syntax services and root
    /// metadata use only published trees. An edit clears the tree but does
    /// not parse or reject invalid Rust syntax.
    /// This installs no input handlers, keys, or parse scheduler.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_rust_utf16(self.clone(), self.1.clone(), RustUnitMode::ManualViewport)
    }

    /// Install whole-document lossless viewport syntax. Installation targets
    /// at most 3,000 UTF-16 units in 3,001 live rounds. Each edited candidate
    /// maps the last published fragments and runs up to `edit_rounds` live
    /// rounds against the new document. A token can extend
    /// past the covered position. A strict syntax error reached during this
    /// live pass rejects creation or the edit. Staging failures, work limits,
    /// and errors found later by the worker do not.
    ///
    /// This uses native round quotas, not CodeMirror's 20 ms state budget.
    /// Only unchanged physical records that fit the fragment boundaries,
    /// lookahead and live grammar transition can be reused. Drive idle work
    /// with [`crate::language::rust::RustUnitClockScheduler`].
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> utf16::Extension {
        self.viewport_with_budget(PrefixBudget::Rounds(edit_rounds.get()))
    }

    /// Run the stock creation and edit budget with the supplied monotonic clock.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> utf16::Extension {
        self.viewport_with_budget(PrefixBudget::Timed(PrefixClock::new(now_ms)))
    }

    pub(crate) fn viewport_with_budget(&self, budget: PrefixBudget) -> utf16::Extension {
        crate::language::rust::RustUnitClockScheduler::view_worker().with_syntax(
            install_rust_utf16(
                self.clone(),
                self.1.clone(),
                RustUnitMode::StockViewport(budget),
            ),
        )
    }

    pub(crate) fn is_strict(&self) -> bool {
        self.0.is_strict()
    }

    /// Start an owned job with this handle's rows and strictness. Input and
    /// positions use exact UTF-16 units; line endings do not change.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> RustUnitParseJob {
        RustUnitParseJob::configured(source, self.0.rust_job_rows(), self.0.is_strict())
    }

    /// Start an owned job over the same selection as [`Self::parse_utf16_ranges`].
    /// Cutoffs and trees count from the first range. Errors use absolute
    /// positions. This job can resume across stages, but not across edits.
    pub fn parse_job_utf16_ranges(
        &self,
        source: Vec<u16>,
        ranges: &[Range<usize>],
    ) -> Result<RustUnitParseJob, ParseError> {
        RustUnitParseJob::configured_ranges(
            source,
            ranges,
            self.0.rust_job_rows(),
            self.0.is_strict(),
        )
    }

    /// Start an editor-line parse job with the configured rows and strictness.
    pub fn parse_job(&self, text: Text) -> RustParseJob {
        self.0.rust_parse_job(text)
    }

    /// Install opt-in caller-driven parsing instead of synchronous syntax.
    /// The effective editor line policy applies. A strict live parse error
    /// stops the job without rejecting editor edits. Edits in unread text can
    /// retain live work, but not completed trees.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// The stock metadata facet shared by all Rust configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Install metadata in the stock Rust facet of a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock Rust facet at a UTF-16 position, including inside a pair.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if Rust is active, even if its root facet changed.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Rust, self.data_facet())
    }

    /// Check presence by the effective root facet at an original byte position.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        self.0.is_active_at(state, position, side)
    }

    /// Return active Rust ranges in original bytes and source order.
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

    /// Parse original UTF-16 units with the configured node rows and strictness.
    /// Ranges and errors count units. This does not install a state attachment.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.0.parse_rust_units(source, None)
    }

    /// Parse selected ranges of the original UTF-16 units with this handle's
    /// strictness and node types. Ranges must be ordered, nonoverlapping, and
    /// in bounds. Multiple ranges cannot include an empty range. Tokenizers
    /// do not read gaps. Tree positions start at the first range and retain
    /// gaps. Parse errors use absolute source positions. There is no reuse.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0.parse_rust_units(source, Some(ranges))
    }

    /// Parse original bytes without projecting editor line breaks. Strict
    /// mode skips recovery. This does not check Rust compiler rules.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }
}

impl NativeLanguageSupport {
    /// Return the stock Rust handle for Rust support.
    pub fn rust_language(self) -> Option<&'static RustLanguage> {
        (self.language() == NativeLanguage::Rust).then(rust_language)
    }
}
