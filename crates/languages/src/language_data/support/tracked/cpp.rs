use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        cpp::{CppUnitMode, CppUnitParseJob, NAME, install_cpp_utf16},
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
        unit_language,
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
    utf16,
};

use super::lr::LrLanguage;

/// An installable C and C++ language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct CppLanguage(LrLanguage, utf16::Extension);

/// The stock permissive C and C++ language.
pub fn cpp_language() -> &'static CppLanguage {
    static LANGUAGE: LazyLock<CppLanguage> =
        LazyLock::new(|| CppLanguage::new(LrLanguage::new(LrGrammar::Cpp, NAME, false)));
    &LANGUAGE
}

impl CppLanguage {
    fn new(language: LrLanguage) -> Self {
        // Clones share one metadata provider. Distinct handles have their own.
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
    /// Whole-document fold queries, bracket matching, and isolation marks
    /// read these rows. Whole-document state-aware indentation reads configured
    /// strategies and closing delimiter roles on verified grammar rows.
    /// Highlighting uses configured style rules on ordered
    /// grammar rows and keeps the stock rules on local fallback or overlapping
    /// trees. State-free byte folding and indentation keep their stock rules.
    /// Lossless folding and indentation use `UNIT_FOLD` and `UNIT_INDENT`.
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

    /// The name of the active whole-document C or C++ attachment, if installed.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Cpp)
    }

    /// Track synchronous syntax and metadata without input handlers or keys.
    /// Parse the effective editor lines. A nonempty explicit separator keeps
    /// lone CR as content. Strict mode checks the final text without recovery.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Track synchronous C and C++ syntax and metadata in a lossless editor.
    /// Only the active unit language parses. Edits parse exact stored units,
    /// with one LF per stored break. This installs no input handlers or keys.
    ///
    /// Strict mode checks the accepted text when switching from another unit
    /// language. A first install without a unit language can also reject the
    /// starting text, even if the edit would make it valid.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_cpp_utf16(self.clone(), self.1.clone(), CppUnitMode::Direct)
    }

    /// Install caller-driven lossless parsing instead of synchronous syntax.
    /// Use [`CppUnitViewport`](crate::language::cpp::CppUnitViewport) to stage
    /// and publish a tree. Syntax services and root metadata use only
    /// published trees. A document edit clears the
    /// tree but does not parse or reject invalid syntax. This installs no
    /// input handlers, keys, or browser parse scheduler.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_cpp_utf16(self.clone(), self.1.clone(), CppUnitMode::ColdViewport)
    }

    /// Install lossless viewport parsing with bounded state prefixes.
    /// Installation targets at most 3,000 UTF-16 units in 3,001 live rounds.
    /// Each edited candidate starts a cold pass toward EOF with `edit_rounds`
    /// live rounds. The accepted state exposes its prefix, if any, without a
    /// syntax effect. A strict syntax error reached during this live pass
    /// rejects the state change. Errors found later by the worker, staging
    /// failures, and work limits do not. One round can scan a whole token.
    /// Input setup and staging do not count toward the live-round quota,
    /// which is not a time limit.
    /// Use [`CppUnitScheduler`](crate::language::cpp::CppUnitScheduler) with
    /// host geometry for idle work. This mode does not use browser timing or
    /// mapped tree fragments and installs no input handlers or keys.
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> utf16::Extension {
        crate::language::cpp::CppUnitClockScheduler::view_worker().with_syntax(install_cpp_utf16(
            self.clone(),
            self.1.clone(),
            CppUnitMode::StockViewport { edit_rounds },
        ))
    }

    /// Start an owned job with the configured rows and strictness. The input
    /// and positions use exact UTF-16 units. Line breaks do not change.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> CppUnitParseJob {
        self.0.cpp_unit_parse_job(source)
    }

    /// Start a job on disjoint UTF-16 ranges. Cutoffs and tree positions are
    /// relative to the first range. Errors use absolute document offsets.
    pub fn parse_job_utf16_ranges(
        &self,
        source: Vec<u16>,
        ranges: &[Range<usize>],
    ) -> Result<CppUnitParseJob, ParseError> {
        CppUnitParseJob::configured_ranges(source, ranges, self.0.mount_rows(), self.0.is_strict())
    }

    pub(crate) fn is_strict(&self) -> bool {
        self.0.is_strict()
    }

    /// Start a bounded editor-line parse job with the configured rows and policy.
    pub fn parse_job(&self, text: Text) -> crate::language::cpp::CppParseJob {
        self.0.cpp_parse_job(text)
    }

    /// Install opt-in viewport parsing instead of synchronous syntax.
    /// Use the same editor line policy as synchronous attachment. A strict
    /// live error stops the job without rejecting editor edits. Edits in
    /// unread text can retain live work, but not completed trees.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// The stock metadata facet shared by all C and C++ configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Install metadata in the stock C and C++ facet of a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Check for the stock facet at a UTF-16 position, including inside a pair.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if C or C++ is active, even if the root facet changed.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Cpp, self.data_facet())
    }

    /// Check presence by the effective root facet at an original byte position.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        self.0.is_active_at(state, position, side)
    }

    /// Return active C and C++ ranges in original bytes and source order.
    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        self.0.find_regions(state)
    }

    /// Parse original bytes without projecting editor line breaks. Strict mode
    /// skips recovery. Permissive mode can use bounded grammar recovery, not
    /// local editor fallback. A native limit returns [`ParseError::LimitExceeded`].
    /// Neither mode checks compiler rules.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }

    /// Parse exact units with the configured rows and strictness. The ranges
    /// count UTF-16 units. This does not install editor syntax or services.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.0.parse_cpp_units(source, None)
    }

    /// Parse ordered, nonoverlapping ranges of the exact UTF-16 source with
    /// the configured rows and strictness. Multiple ranges cannot include an
    /// empty range. The parser does not read gaps. Tree positions start at
    /// the first range and retain gaps. Errors use absolute source positions.
    /// This uses bounded grammar parsing without local fallback or reuse.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0.parse_cpp_units(source, Some(ranges))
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
}

impl NativeLanguageSupport {
    /// Return the shared stock handle for C and C++ support.
    pub fn cpp_language(self) -> Option<&'static CppLanguage> {
        (self.language() == NativeLanguage::Cpp).then(cpp_language)
    }
}
