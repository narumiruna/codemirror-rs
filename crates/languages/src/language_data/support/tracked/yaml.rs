use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
        unit_language,
        yaml::{
            YamlParseJob, YamlUnitMode, YamlUnitParseJob,
            frontmatter_language::YamlFrontmatterDocument, install_yaml_utf16,
            parse_raw_utf16_ranges,
        },
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
    utf16,
};

use super::lr::LrLanguage;

/// An installable YAML language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct YamlLanguage(LrLanguage, utf16::Extension);

/// The stock permissive YAML language.
pub fn yaml_language() -> &'static YamlLanguage {
    static LANGUAGE: LazyLock<YamlLanguage> =
        LazyLock::new(|| YamlLanguage::new(LrLanguage::new(LrGrammar::Yaml, "yaml", false)));
    &LANGUAGE
}

impl YamlLanguage {
    fn new(language: LrLanguage) -> Self {
        Self(language, unit_language::metadata_provider())
    }

    /// Create a distinct parser identity with the same grammar and metadata.
    /// `None` keeps the current setting. An empty name also keeps the current
    /// name. Set strict to `Some(false)` to restore recovery.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self::new(self.0.configure(strict, name))
    }

    /// Create a parser identity with updated typed grammar rows. The selected
    /// properties drive root data, isolation, styles, folds, indentation, and
    /// brackets on verified syntax. Stock queries remain for fallback trees.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self::new(self.0.with_node_props(sources))
    }

    /// Read immutable grammar rows in term order, including anonymous repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.0.node_types()
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// The name of the active whole-document YAML attachment, if installed.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Yaml)
    }

    /// Track synchronous syntax and metadata without input handlers or keys.
    /// In strict mode a parse failure rejects the state change. Strict edits
    /// parse the final text from the start.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Attach synchronous YAML syntax and typed metadata to a lossless state.
    /// Only the winning unit language parses. Edits reparse exact units with
    /// LF for stored breaks, independent of the output separator. A parse
    /// error rejects the state change. The active syntax supplies folds,
    /// indentation, bracket matching, and quote context. Configure folds and
    /// indentation with [`crate::language::lezer::UNIT_FOLD`] and
    /// [`crate::language::lezer::UNIT_INDENT`]. This adds no mounts or viewport work.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_yaml_utf16(self.clone(), self.1.clone(), YamlUnitMode::Direct)
    }

    /// Install caller-driven parsing in a lossless editor. Use
    /// [`YamlUnitViewport`](crate::language::yaml::YamlUnitViewport) to stage
    /// syntax and publish it in a transaction. Edits clear published syntax
    /// without parsing. Parse errors do not reject editor transactions.
    /// Root metadata and syntax services use only published trees.
    /// This adds no mounts or input handlers.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_yaml_utf16(self.clone(), self.1.clone(), YamlUnitMode::ColdViewport)
    }

    /// Install whole-document viewport parsing with bounded state prefixes.
    /// Installation targets at most 3,000 UTF-16 units in 3,001 live rounds.
    /// An edited candidate starts a cold pass with `edit_rounds` live rounds.
    /// The accepted state exposes its prefix, if any, without a syntax effect.
    /// A strict syntax error reached during this live pass rejects the state
    /// change. Errors found later by the worker, staging failures, and work
    /// limits do not. One round can scan a whole token; the quota does not
    /// limit input setup, staging, or elapsed time.
    /// Use [`crate::language::yaml::YamlUnitScheduler`] with host geometry to
    /// extend coverage. This adds no mounts or input handlers.
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> utf16::Extension {
        self.worker_extension(YamlUnitMode::StockViewport { edit_rounds })
    }

    /// Use the stock 20 ms initial and edit budgets with a host clock. A stopped
    /// parse restarts from mapped fragments. Private trees become visible only
    /// when the state adopts them.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> utf16::Extension {
        self.worker_extension(YamlUnitMode::TimedViewport(
            crate::language::lezer::PrefixBudget::Timed(crate::language::lezer::PrefixClock::new(
                now_ms,
            )),
        ))
    }

    pub(crate) fn stock_extension_utf16(&self) -> utf16::Extension {
        self.worker_extension(YamlUnitMode::TimedViewport(
            crate::language::lezer::timed::stock_budget(),
        ))
    }

    fn worker_extension(&self, mode: YamlUnitMode) -> utf16::Extension {
        static WORKER: LazyLock<utf16::Extension> = LazyLock::new(|| {
            crate::language::yaml::YamlUnitClockScheduler::view_worker()
                .with_syntax(utf16::Extension::default())
        });
        utf16::Extension::group([
            install_yaml_utf16(self.clone(), self.1.clone(), mode),
            WORKER.clone(),
        ])
    }

    pub(crate) fn physical_job(&self, source: Vec<u16>) -> YamlUnitParseJob {
        YamlUnitParseJob::physical(source, self.0.mount_rows(), self.0.is_strict())
    }

    /// Start a bounded editor-line job with the configured rows and strict policy.
    pub fn parse_job(&self, text: Text) -> YamlParseJob {
        self.0.yaml_parse_job(text)
    }

    /// Start an owned parse job with the configured rows and strict policy.
    /// Like [`Self::parse_utf16`], this uses exact units without line projection
    /// or fallback, with the same limit of 1,048,576 units.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> YamlUnitParseJob {
        self.0.yaml_unit_parse_job(source)
    }

    /// Start a physical YAML job over selected ranges. Job positions and
    /// runtime errors count from the first selected range. Constructor errors
    /// use absolute source positions. Excluded units are not tokenized.
    pub fn parse_job_utf16_ranges(
        &self,
        source: Vec<u16>,
        ranges: &[Range<usize>],
    ) -> Result<YamlUnitParseJob, ParseError> {
        YamlUnitParseJob::ranged(source, ranges, self.0.mount_rows(), self.0.is_strict())
    }

    /// Install opt-in viewport parsing instead of synchronous syntax.
    /// Parse errors stop the job without rejecting editor transactions.
    /// Indentation, folds, bracket matching, and opt-in bidi marks use
    /// published syntax without advancing the parse. An edit confined to unread
    /// input can keep live work. Changes to parser identity or line policy, and
    /// edits to input already read, start a new job. A nonempty explicit
    /// separator keeps lone CR as line content.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// The stock facet that identifies all YAML handles. Replacing a root
    /// data property changes that parser's positional data, not its identity.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Install data on the stock YAML facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock YAML facet at a UTF-16 position, including inside
    /// surrogate pairs. Association can affect queries at mount boundaries.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if YAML is active, even with a
    /// different root facet or before viewport publication. Otherwise return
    /// mounted ranges with the stock facet, including empty front matter ranges.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Yaml, self.data_facet())
    }

    /// Check for the stock YAML facet at an original byte position, including
    /// YAML front matter and a mounted YAML body.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .as_ref()
                .and_then(|doc| doc.yaml_facet_at(position, side))
                == Some(self.data_facet());
        }
        self.0.is_active_at(state, position, side)
    }

    /// Return the whole document for a top-level YAML attachment, or mounted
    /// regions with the stock YAML facet, in original byte order.
    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .iter()
                .flat_map(|doc| doc.yaml_ranges(self.data_facet()))
                .collect();
        }
        self.0.find_regions(state)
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

    /// Parse original bytes without editor line projection or local fallback.
    /// Strict mode skips recovery. Either mode can reach a native parse limit.
    /// This is not YAML validation.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }

    /// Parse exact UTF-16 units with this handle's policy and node rows.
    /// Ranges and error offsets count units, including unpaired surrogates.
    /// This raw tree uses unbuffered ranges. It does not project line breaks,
    /// reuse a tree, or use a local fallback. The input limit is 1,048,576 units.
    /// Strict mode skips recovery. Permissive recovery is bounded and can
    /// differ from upstream. Neither mode validates YAML data.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.0.parse_yaml_units(source)
    }

    /// Parse ordered, nonoverlapping ranges of exact UTF-16 source. Multiple
    /// ranges must all be nonempty. The parser does not read excluded units.
    /// Tree offsets start at the first range and retain gaps. Errors use source
    /// offsets. The 1,048,576-unit limit applies to the span, including gaps.
    /// This uses the node rows and strictness of [`Self::parse_utf16`].
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16_ranges(source, ranges, self.0.is_strict())
            .map(|tree| self.0.configure_tree(tree))
    }
}

impl NativeLanguageSupport {
    /// Return the stock YAML handle for YAML support.
    pub fn yaml_language(self) -> Option<&'static YamlLanguage> {
        (self.language() == NativeLanguage::Yaml).then(yaml_language)
    }
}
