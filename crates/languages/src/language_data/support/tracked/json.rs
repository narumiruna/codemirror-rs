use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        json::{
            JsonParseJob, JsonUnitMode, JsonUnitParseJob, install_json_utf16, parse_unit_fragments,
        },
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree, parse_byte_ranges},
        unit_language,
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
    utf16,
};

use super::lr::LrLanguage;

/// An installable JSON language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct JsonLanguage(LrLanguage, crate::utf16::Extension);

/// The stock permissive JSON language.
pub fn json_language() -> &'static JsonLanguage {
    static LANGUAGE: LazyLock<JsonLanguage> =
        LazyLock::new(|| JsonLanguage::new(LrLanguage::new(LrGrammar::Json, "json", false)));
    &LANGUAGE
}

impl JsonLanguage {
    fn new(language: LrLanguage) -> Self {
        Self(language, unit_language::metadata_provider())
    }

    /// Create a distinct parser identity with the same grammar and metadata.
    /// `None` or an empty name keeps the current name. Set strict to
    /// `Some(false)` to restore recovery.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self::new(self.0.configure(strict, name))
    }

    /// Apply property sources in order to each grammar term. Keep the current
    /// name, strictness, and handle facet, and create a new parser identity.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self::new(self.0.with_node_props(sources))
    }

    /// Return the immutable node-type rows in term order, including repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.0.node_types()
    }

    pub(crate) fn is_strict(&self) -> bool {
        self.0.is_strict()
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// The name of the active whole-document JSON attachment, if any.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Json)
    }

    /// Track synchronous editor syntax and metadata. A nonempty explicit
    /// separator keeps lone CR as line content. Strict parse failure rejects
    /// the state change. No lint source, optional input, or bindings are installed.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Parse and retain JSON syntax in a lossless editor when JSON is the
    /// first Go or JSON attachment in extension precedence order. Each
    /// distinct handle reads metadata from the active parser's effective
    /// root facet. Active JSON supplies quote syntax to other extensions.
    /// Synchronous edits can share a long, unchanged Object or Array from a
    /// prior strict LR parse. A parser error rejects the state change.
    /// For bounded host work, use `parse_job_utf16`.
    pub fn utf16_extension(&self) -> crate::utf16::Extension {
        install_json_utf16(self.clone(), self.1.clone(), JsonUnitMode::Direct)
    }

    /// Attach a cold lossless JSON viewport with the same precedence rules as
    /// [`Self::utf16_extension`]. Root metadata and syntax services read only
    /// trees published by [`crate::language::json::JsonUnitViewport`] or
    /// [`crate::language::json::JsonUnitScheduler`] for caller-driven idle work.
    /// Strict errors stop the job, not the edit.
    pub fn viewport_extension_utf16(&self) -> crate::utf16::Extension {
        install_json_utf16(self.clone(), self.1.clone(), JsonUnitMode::ColdViewport)
    }

    /// Attach a lossless viewport and publish a prefix in the initial state
    /// and in the result of each document edit, without a publication effect.
    /// Initialization targets the first 3,000 UTF-16 units using at most
    /// 3,001 live rounds. Edits run at most `edit_rounds` from the start of the
    /// new document, and publish what they reach. In strict mode, a syntax
    /// error reached during these live rounds rejects creation or the edit.
    /// A failed cutoff close or exhausted work limit supplies no prefix.
    /// Errors found later by the idle worker do not undo accepted edits.
    ///
    /// These are round quotas, not the stock JavaScript 20 ms slices. A
    /// round can scan a whole token; input setup and tree staging are not
    /// part of the quota. Edits map the reported viewport and published
    /// coverage. The installed worker handles later host wakes. A new job
    /// can reuse verified Tree objects, including their packed children,
    /// from several published prefixes. Coverage stays at the requested
    /// cutoff even when a reused subtree extends past it.
    pub fn stock_viewport_extension_utf16(
        &self,
        edit_rounds: NonZeroUsize,
    ) -> crate::utf16::Extension {
        self.budget_extension_utf16(crate::language::lezer::PrefixBudget::Rounds(
            edit_rounds.get(),
        ))
    }

    pub(crate) fn unit_job(&self, units: Vec<u16>) -> JsonUnitParseJob {
        self.0.json_unit_parse_job(units)
    }

    /// Apply the pinned 20 ms initialization and edit slices with a host
    /// clock. Supply nondecreasing milliseconds. Ensure callers share the live
    /// parse, but state services see only the published tree. The installed worker uses
    /// its idle clock and input-pending signals for later work.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> crate::utf16::Extension {
        self.budget_extension_utf16(crate::language::lezer::PrefixBudget::Timed(
            crate::language::lezer::PrefixClock::new(now_ms),
        ))
    }

    pub(crate) fn budget_extension_utf16(
        &self,
        budget: crate::language::lezer::PrefixBudget,
    ) -> utf16::Extension {
        // The binding belongs to the stock worker, not to the configured parser.
        crate::language::json::JsonUnitClockScheduler::view_worker().with_syntax(
            install_json_utf16(
                self.clone(),
                self.1.clone(),
                JsonUnitMode::StockViewport(budget),
            ),
        )
    }

    /// Install the opt-in viewport parser for a native editor view. An explicit
    /// separator keeps lone CR as content. Indentation, folding, bracket
    /// matching, and quote decisions can use published coverage, not a staged
    /// parse. A strict job stops on a live syntax error without
    /// rejecting a document edit.
    pub fn viewport_extension(&self) -> Option<Extension> {
        Some(self.0.viewport_extension())
    }

    /// The stock metadata identity shared by all JSON configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    /// Install metadata for the stock JSON facet at the extension's precedence.
    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Install metadata for the stock JSON facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> crate::utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock JSON facet at a UTF-16 position, including inside
    /// surrogate pairs. Association affects configured HTML script bodies,
    /// direct front matter mounts, and configured Markdown fence overlays.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if JSON is active, even with a
    /// different root facet or before viewport publication. Otherwise return
    /// configured HTML script or direct front matter mounts with the stock
    /// facet, or the included ranges of configured Markdown JSON overlays.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Json, self.data_facet())
    }

    /// Check for the stock JSON facet at an original byte position, including
    /// direct Markdown mounts and typed JSON mounts in root HTML or in the
    /// HTML projected from Jinja, Liquid, or PHP. Presence does not grant edit access.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        self.0.is_active_at(state, position, side)
    }

    /// Return the whole range for an active JSON attachment. Otherwise return
    /// mounted ranges with the stock JSON facet in source order. A projected
    /// mount returns one range per source segment, excluding template gaps.
    /// Stock HTML JSON MIME routes use the JavaScript facet.
    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        self.0.find_regions(state)
    }

    /// Find JSON regions using CodeMirror's enclosing ranges for projected
    /// HTML mounts. Results are in original bytes and can include template
    /// gaps. Use [`Self::find_regions`] to obtain only the included segments.
    /// Neither query grants edit access.
    pub fn find_pinned_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        self.0.find_pinned_json_regions(state)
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

    /// Start a cold, bounded parse with this handle's node rows and strict policy.
    /// Staged prefixes can contain errors from closing incomplete nodes.
    pub fn parse_job(&self, text: Text) -> Option<JsonParseJob> {
        self.0.json_parse_job(text)
    }

    /// Parse original bytes without projecting editor line breaks.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }

    /// Parse disjoint parts of the original bytes with this handle's grammar
    /// rows and strictness. Ranges keep the gaps. See
    /// [`crate::language::json::parse_raw_ranges`] for coordinates and checks.
    pub fn parse_ranges(
        &self,
        source: &str,
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_byte_ranges(source, ranges, |units, ranges| {
            self.parse_utf16_ranges(units, ranges)
        })
    }

    /// Start a bounded job with this handle's node rows and strictness.
    /// Cutoffs, tree ranges, and error offsets use exact UTF-16 coordinates.
    pub fn parse_job_utf16(&self, text: &crate::utf16::Text) -> JsonUnitParseJob {
        self.unit_job(text.to_units())
    }

    /// Start a bounded job for disjoint ranges of the original UTF-16 input.
    /// Cutoffs and tree ranges count from the first selected range's start.
    /// The input is not normalized. This job does not retain checkpoints.
    pub fn parse_job_utf16_ranges(
        &self,
        source: Vec<u16>,
        ranges: &[Range<usize>],
    ) -> Result<JsonUnitParseJob, ParseError> {
        self.0.json_unit_ranged_job(source, ranges)
    }

    /// Parse a lossless document with this handle's node rows and strictness.
    /// Breaks become LF. Ranges and error offsets use UTF-16 units.
    pub fn parse_utf16(&self, text: &crate::utf16::Text) -> Result<SyntaxTree, ParseError> {
        self.parse_units(&text.to_units())
    }

    pub(crate) fn parse_units(&self, units: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.0.parse_json_units(units, None)
    }

    pub(crate) fn parse_attachment_utf16(
        &self,
        text: &crate::utf16::Text,
        fragments: &[codemirror_syntax::TreeFragment<'_>],
        revision: Option<(&SyntaxTree, &crate::utf16::Text, &crate::utf16::ChangeDesc)>,
    ) -> Result<SyntaxTree, ParseError> {
        parse_unit_fragments(text.to_units(), self.is_strict(), fragments, revision)
            .map(|tree| self.0.configure_tree(tree))
    }

    /// Parse selected ranges with this handle's grammar rows and strictness.
    /// The input is not normalized. Tree ranges include gaps and start at
    /// the first range; errors retain absolute UTF-16 offsets.
    /// See [`crate::language::json::parse_raw_utf16_ranges`] for range rules.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        self.0.parse_json_units(source, Some(ranges))
    }
}

impl NativeLanguageSupport {
    /// Return the stock JSON handle for a loaded JSON catalog entry.
    pub fn json_language(self) -> Option<&'static JsonLanguage> {
        (self.language() == NativeLanguage::Json).then(json_language)
    }
}
