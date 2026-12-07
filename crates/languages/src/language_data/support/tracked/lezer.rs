use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        editor_line_policy::EditorLinePolicy,
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
        lezer_grammar::{
            LezerParseJob, LezerUnitMode, LezerUnitParseJob, NAME, install_lezer_utf16,
            parse_unit_attachment, parse_unit_ranges,
        },
        unit_language,
    },
    language_data::{LrDataFacet, NativeLanguage, SupportedDocument, support::LrGrammar},
    utf16,
};

use super::lr::LrLanguage;

/// An installable Lezer grammar language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct LezerLanguage(LrLanguage, utf16::Extension);

/// The stock permissive Lezer grammar language.
pub fn lezer_language() -> &'static LezerLanguage {
    static LANGUAGE: LazyLock<LezerLanguage> =
        LazyLock::new(|| LezerLanguage::new(LrLanguage::new(LrGrammar::Lezer, NAME, false)));
    &LANGUAGE
}

impl LezerLanguage {
    fn new(language: LrLanguage) -> Self {
        Self(language, unit_language::metadata_provider())
    }

    /// Create a distinct parser identity with the same grammar and metadata.
    /// `None` keeps the previous setting, as does an empty name. Set strict
    /// to `Some(false)` to restore recovery.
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

    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// The name of the active whole-document Lezer grammar attachment, if any.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Lezer)
    }

    /// Track editor syntax and metadata without installing optional input or
    /// key bindings. A nonempty explicit separator keeps lone CR as line
    /// content. In strict mode a parse failure rejects the state change.
    /// A strict edit parses from the start rather than reusing checkpoints.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Track syntax, typed metadata, folds, and indentation in a lossless
    /// editor. Edits use exact units with LF for stored breaks. Permissive
    /// parses can skip verified unchanged bodies and parenthesized expressions.
    /// Strict edits parse before sharing unchanged declaration records.
    /// Parser errors reject the state change.
    /// Use [`crate::language::utf16::get_indentation`] for indentation and
    /// [`crate::language::utf16::foldable`] for folds.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_lezer_utf16(self.clone(), self.1.clone(), LezerUnitMode::Direct)
    }

    /// Install a whole-document viewport attachment for a lossless editor.
    /// Use [`crate::language::lezer_grammar::LezerUnitViewport`] to stage and
    /// publish syntax explicitly. State creation and edits do not parse; a
    /// strict live error is reported by the worker. Use
    /// [`crate::language::lezer_grammar::LezerUnitScheduler`] for a caller-driven
    /// idle policy. This attachment does not install mounted languages.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_lezer_utf16(self.clone(), self.1.clone(), LezerUnitMode::ColdViewport)
    }

    /// Attach a lossless viewport that publishes syntax in the initial state
    /// and after accepted document edits, without a publication effect.
    /// Initialization targets the first 3,000 UTF-16 units in at most 3,001
    /// live rounds. Edits use at most `edit_rounds` and publish the reached
    /// prefix. Both edits and fresh workers can start from a bounded frontier
    /// saved with the last publication if all observed units still match.
    /// After a partial publication the edit targets the mapped coverage or
    /// the mapped viewport end, whichever is greater. Until the worker reports
    /// geometry, the initial interval supplies that end. After EOF the edit
    /// targets EOF.
    /// A strict error found by the live edit pass rejects the state change.
    /// Later worker errors, staging failures, and work limits do not.
    ///
    /// Round quotas are not the stock browser's 20 ms slices. A round can
    /// scan a whole token. Input setup and staging use separate work. Use
    /// [`crate::language::lezer_grammar::LezerUnitScheduler`] with host viewport
    /// geometry for further coverage. An ineligible frontier starts cold;
    /// a staged tree itself is never a parser checkpoint.
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> utf16::Extension {
        crate::language::lezer_grammar::LezerUnitClockScheduler::view_worker().with_syntax(
            install_lezer_utf16(
                self.clone(),
                self.1.clone(),
                LezerUnitMode::StockViewport(crate::language::lezer::PrefixBudget::Rounds(
                    edit_rounds.get(),
                )),
            ),
        )
    }

    /// Use the host's nondecreasing millisecond clock for the stock 20 ms
    /// initialization and edit budget. Later work runs on the installed idle worker.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> utf16::Extension {
        crate::language::lezer_grammar::LezerUnitClockScheduler::view_worker().with_syntax(
            install_lezer_utf16(
                self.clone(),
                self.1.clone(),
                LezerUnitMode::StockViewport(crate::language::lezer::PrefixBudget::Timed(
                    crate::language::lezer::PrefixClock::new(now_ms),
                )),
            ),
        )
    }

    /// Install the opt-in viewport parser in place of synchronous syntax.
    /// Use the effective line policy. Indentation queries, folds, bracket and
    /// quote input, Enter between delimiters, and opt-in isolation read
    /// published syntax only. An unread-tail edit can keep verified parse work.
    /// A completed permissive job can also resume from one bounded private
    /// prefix when the edit leaves its observed input unchanged. Published
    /// syntax records are rebuilt. A strict parse failure stops the job.
    pub fn viewport_extension(&self) -> Option<Extension> {
        Some(self.0.viewport_extension())
    }

    /// Start a bounded job with this handle's strictness and node rows.
    /// A strict prefix tree can contain zero-width errors from staged closure.
    pub fn parse_job(&self, text: Text) -> Option<LezerParseJob> {
        self.0.lezer_parse_job(text)
    }

    /// Start a bounded job over exact UTF-16 units with this handle's rows
    /// and strictness. The job owns the units without normalizing breaks.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> LezerUnitParseJob {
        self.0.lezer_unit_parse_job(source)
    }

    pub(crate) fn is_strict(&self) -> bool {
        self.0.is_strict()
    }

    pub(crate) fn mount_rows(&self) -> Option<crate::language::lezer::NodeTypes> {
        (!self.is_strict()).then(|| self.0.mount_rows())
    }

    pub(crate) fn ranged_job(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<LezerUnitParseJob, ParseError> {
        LezerUnitParseJob::ranged(source, ranges, self.0.mount_rows(), self.0.is_strict())
    }

    pub(crate) fn viewport_job_utf16(&self, source: Vec<u16>) -> LezerUnitParseJob {
        let job = self.parse_job_utf16(source);
        if self.0.is_strict() {
            job
        } else {
            job.with_completed_prefix()
        }
    }

    /// The stock metadata identity shared by all Lezer grammar configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    /// Install metadata for the stock Lezer facet at the extension's precedence.
    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Install metadata for the stock facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock Lezer grammar facet at a UTF-16 position, including
    /// inside surrogate pairs. Association affects mounted language boundaries.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if Lezer grammar is active, even with a
    /// different root facet or before viewport publication. Otherwise return
    /// direct front matter or Markdown code mount ranges with the stock facet.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::LezerGrammar, self.data_facet())
    }

    /// Check presence at an original byte position in the active attachment
    /// or a direct Markdown mount. Presence does not grant edit access.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        self.0.is_active_at(state, position, side)
    }

    /// Return active Lezer grammar ranges in source order, without including gaps.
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

    pub(crate) fn parse_for_editor_with_policy(
        &self,
        text: Text,
        settings: StreamSettings,
        line_policy: EditorLinePolicy,
    ) -> Result<SupportedDocument, ParseError> {
        self.0
            .parse_for_editor_with_policy(text, settings, line_policy)
    }

    /// Parse original bytes without projecting editor line breaks.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }

    /// Parse an exact UTF-16 document with this handle's strictness and
    /// node rows. Stored breaks become LF; content units stay unchanged.
    /// Tree ranges and error offsets use UTF-16 units.
    pub fn parse_utf16(&self, text: &crate::utf16::Text) -> Result<SyntaxTree, ParseError> {
        self.0.parse_lezer_units(&text.to_units())
    }

    pub(crate) fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_unit_ranges(source, ranges, self.0.is_strict())
            .map(|tree| self.0.configure_tree(tree))
    }

    pub(crate) fn parse_utf16_attachment(
        &self,
        text: &utf16::Text,
        previous: Option<(&SyntaxTree, &utf16::Text, &utf16::ChangeDesc)>,
    ) -> Result<SyntaxTree, ParseError> {
        parse_unit_attachment(text, self.0.is_strict(), previous)
            .map(|tree| self.0.configure_tree(tree))
    }
}
