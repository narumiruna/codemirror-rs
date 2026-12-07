use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        go::{GoParseJob, GoUnitMode, GoUnitParseJob, NAME, install_go_utf16},
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
        unit_language,
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
    utf16,
};

use super::lr::LrLanguage;

/// An installable Go language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct GoLanguage(LrLanguage, utf16::Extension);

/// The stock permissive Go language.
pub fn go_language() -> &'static GoLanguage {
    static LANGUAGE: LazyLock<GoLanguage> =
        LazyLock::new(|| GoLanguage::new(LrLanguage::new(LrGrammar::Go, NAME, false)));
    &LANGUAGE
}

impl GoLanguage {
    fn new(language: LrLanguage) -> Self {
        // Clones share a data provider; distinct handles keep their own.
        Self(language, unit_language::metadata_provider())
    }

    /// Create a distinct parser identity. Omitted settings and an empty name
    /// keep the current values. Set strict to `Some(false)` to restore recovery.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self::new(self.0.configure(strict, name))
    }

    /// Create a distinct parser identity with updated typed node rows.
    /// The root facet controls data lookup and presence. Configured styles
    /// apply to verified, ordered grammar rows. Isolation uses the configured
    /// directions on verified nodes. State-aware folds and indentation, and
    /// configured bracket matching, also use typed rows on verified trees.
    /// An opener's `CLOSED_BY` names control default delimiter indentation.
    /// Explicit [`crate::language::lezer::INDENT`] rules apply to byte states.
    /// Lossless states use [`crate::language::lezer::UNIT_INDENT`] instead.
    /// Set that property to `None` to restore the delimiter or ancestor rule.
    /// Byte callbacks do not run in unit states.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self::new(self.0.with_node_props(sources))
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

    /// Attach Go syntax, typed metadata, folds, and indentation to a lossless
    /// editor. The first unit language in extension precedence order supplies
    /// the parser. Each distinct handle reads metadata from that parser's
    /// effective root facet. When Go is active, each document change reparses
    /// the exact units with LF for stored breaks. A parser error rejects the
    /// state change. Use [`crate::language::utf16::foldable`] for folds and
    /// [`crate::language::utf16::get_indentation`] for columns. These queries
    /// use the current tree. This does not install input handlers or completion
    /// sources.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_go_utf16(self.clone(), self.1.clone(), GoUnitMode::Direct)
    }

    /// Install a caller-driven viewport in a lossless editor. Use
    /// [`GoUnitViewport`](crate::language::go::GoUnitViewport) to stage syntax
    /// and adopt its publication. Edits clear published syntax without
    /// parsing. A strict live parse error stops the worker for that revision
    /// but does not reject edits. This installs no completion sources or
    /// input handlers.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_go_utf16(self.clone(), self.1.clone(), GoUnitMode::ColdViewport)
    }

    /// Install whole-document viewport parsing with bounded state prefixes.
    /// Installation targets at most 3,000 UTF-16 units in 3,001 live rounds.
    /// Each edited candidate maps published fragments and runs up to `edit_rounds` live rounds.
    /// The accepted state exposes its prefix, if any, without a syntax effect.
    /// A strict syntax error reached during this live pass rejects the state
    /// change. Errors found later by the worker, staging failures, and work
    /// limits do not. One round can scan a whole token; the quota does not
    /// limit input setup, staging, or elapsed time.
    /// Use [`GoUnitScheduler`](crate::language::go::GoUnitScheduler) with host
    /// geometry to extend coverage. The edit quota counts rounds, not milliseconds. It adds no completion or input handlers.
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> utf16::Extension {
        crate::language::go::GoUnitClockScheduler::view_worker().with_syntax(install_go_utf16(
            self.clone(),
            self.1.clone(),
            GoUnitMode::StockViewport(crate::language::lezer::PrefixBudget::Rounds(
                edit_rounds.get(),
            )),
        ))
    }

    /// Use the host clock for the stock 20 ms initialization and edit slices.
    /// Supply nondecreasing milliseconds. Idle work uses the view worker clock.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> utf16::Extension {
        self.viewport_with_budget(crate::language::lezer::PrefixBudget::Timed(
            crate::language::lezer::PrefixClock::new(now_ms),
        ))
    }

    pub(crate) fn viewport_with_budget(
        &self,
        budget: crate::language::lezer::PrefixBudget,
    ) -> utf16::Extension {
        crate::language::go::GoUnitClockScheduler::view_worker().with_syntax(install_go_utf16(
            self.clone(),
            self.1.clone(),
            GoUnitMode::StockViewport(budget),
        ))
    }

    pub(crate) fn mounted_job(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        fragments: &[crate::language::BodyFragment<'_>],
    ) -> Result<crate::language::lezer::LrUnitParseJob, ParseError> {
        self.0.go_mounted_job(source, ranges, fragments)
    }

    pub(crate) fn is_strict(&self) -> bool {
        self.0.is_strict()
    }

    /// Start a bounded editor-line job with the configured rows and strictness.
    pub fn parse_job(&self, text: Text) -> GoParseJob {
        self.0.go_parse_job(text)
    }

    /// Start an owned parse job with the configured rows and strictness.
    /// Like [`Self::parse_utf16`], this uses the original code units without
    /// projecting line breaks or falling back to a different parser.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> GoUnitParseJob {
        self.0.go_unit_parse_job(source)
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

    /// Install metadata for the stock Go facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock Go facet at a UTF-16 position, including inside
    /// surrogate pairs. Association affects mount boundaries.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if Go is active, even with a
    /// different root facet or before viewport publication. Otherwise return
    /// mounted ranges with the stock facet, excluding Markdown gaps.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Go, self.data_facet())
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

    /// Parse exact UTF-16 code units with this handle's strictness and node
    /// types. Ranges and error offsets count code units, including unpaired
    /// surrogates. This does not project line breaks or reuse parse state.
    /// Permissive mode uses bounded recovery. Native limits can return
    /// [`ParseError::LimitExceeded`].
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.0.parse_go_units(source, None)
    }

    /// Parse selected ranges of the original UTF-16 units with this handle's
    /// strictness and node types. Ranges must be ordered, nonoverlapping, and
    /// in bounds. Multiple ranges cannot include an empty range. The parser
    /// does not read the gaps. Tree positions start at the first range and
    /// retain gaps; parse errors use absolute source positions. This is a
    /// synchronous parse, with no viewport scheduling or reuse.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0.parse_go_units(source, Some(ranges))
    }
}

impl NativeLanguageSupport {
    /// Return the shared stock handle for Go support.
    pub fn go_language(self) -> Option<&'static GoLanguage> {
        (self.language() == NativeLanguage::Go).then(go_language)
    }
}
