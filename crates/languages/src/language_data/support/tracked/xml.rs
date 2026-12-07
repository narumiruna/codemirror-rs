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
        xml::{XmlParseJob, XmlUnitMode, XmlUnitParseJob, install_xml_utf16, parse_unit_ranges},
        yaml::frontmatter_language::YamlFrontmatterDocument,
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
    utf16,
};

use super::lr::LrLanguage;

/// An installable XML language. Clones share a parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct XmlLanguage(LrLanguage, utf16::Extension);

/// The stock permissive XML language.
pub fn xml_language() -> &'static XmlLanguage {
    static LANGUAGE: LazyLock<XmlLanguage> =
        LazyLock::new(|| XmlLanguage::new(LrLanguage::new(LrGrammar::Xml, "xml", false)));
    &LANGUAGE
}

impl XmlLanguage {
    fn new(language: LrLanguage) -> Self {
        Self(language, unit_language::metadata_provider())
    }

    /// Create a parser identity with the same grammar and typed node rows.
    /// `None` keeps a setting; an empty name also keeps the current name.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self::new(self.0.configure(strict, name))
    }

    /// Create a parser identity with updated node properties. Attached XML
    /// uses configured root data, isolation, styles, indentation, fold, and
    /// bracket properties on verified grammar rows. For custom fold callbacks,
    /// query through the byte editor state instead of the state-free syntax
    /// helper. Lossless states use the same root data and style rows, and use
    /// [`crate::language::lezer::UNIT_FOLD`], [`crate::language::lezer::UNIT_INDENT`],
    /// and [`crate::language::lezer::UNIT_BRACKET_MATCHING_HANDLE`] instead of the
    /// corresponding byte properties.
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

    /// Read the name of the current synchronous whole-document XML attachment.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Xml)
    }

    /// Track syntax using original bytes without installing schema completion
    /// or tag input handlers. In strict mode, a syntax error rejects updates.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Attach synchronous XML syntax and typed metadata to a lossless state.
    /// Only the winning unit language parses. Edits reparse exact units with
    /// LF for stored breaks. Parse failure rejects the state change. This
    /// supplies syntax for highlight, parent selection, bracket matching,
    /// folding, and indentation. It does not install schema completion,
    /// autoclose, or viewport parsing.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_xml_utf16(self.clone(), self.1.clone(), XmlUnitMode::Direct)
    }

    /// Attach caller-driven XML viewport parsing instead of synchronous syntax.
    /// Metadata is active immediately. Syntax services read only adopted
    /// publications. In strict mode, parse failure stops work for the current
    /// text without rejecting edits. This does not install schema completion
    /// or tag input handlers.
    /// Use [`crate::language::xml::XmlUnitViewport`] to stage and publish work.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_xml_utf16(self.clone(), self.1.clone(), XmlUnitMode::ColdViewport)
    }

    /// Attach a lossless XML viewport that publishes a bounded prefix at
    /// installation and after accepted text edits. Initialization targets up
    /// to 3,000 UTF-16 units in at most 3,001 live rounds. Edits start a new
    /// parse with at most `edit_rounds` and publish the reached prefix, if
    /// any. A strict syntax error reached during this live pass rejects the
    /// state change. Errors found later by the worker, staging failures, and
    /// work limits do not.
    ///
    /// A round can scan a whole token. Input setup and tree staging use
    /// separate work. Round quotas are not browser time slices. Use
    /// [`crate::language::xml::XmlUnitScheduler`] with host geometry to extend
    /// coverage. The worker does not inherit the synchronous parse frontier.
    /// As with [`Self::viewport_extension_utf16`], register schema completion
    /// or tag input separately when needed.
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> utf16::Extension {
        self.budget_extension_utf16(crate::language::lezer::PrefixBudget::Rounds(
            edit_rounds.get(),
        ))
    }

    /// Install the stock 20 ms initialization and edit policy with a host clock.
    /// Later ensure callers share the private parse until the state publishes a tree.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> utf16::Extension {
        self.budget_extension_utf16(crate::language::lezer::PrefixBudget::Timed(
            crate::language::lezer::PrefixClock::new(now_ms),
        ))
    }

    pub(crate) fn stock_extension_utf16(&self) -> utf16::Extension {
        self.budget_extension_utf16(crate::language::lezer::timed::stock_budget())
    }

    fn budget_extension_utf16(
        &self,
        budget: crate::language::lezer::PrefixBudget,
    ) -> utf16::Extension {
        // The package installs one ParseWorker plugin. Reconfiguring only the
        // parser must not grant a new idle time pool.
        static WORKER: LazyLock<utf16::Extension> = LazyLock::new(|| {
            crate::language::xml::XmlUnitClockScheduler::view_worker()
                .with_syntax(utf16::Extension::default())
        });
        let syntax = install_xml_utf16(
            self.clone(),
            self.1.clone(),
            XmlUnitMode::StockViewport(budget),
        );
        utf16::Extension::group([syntax, WORKER.clone()])
    }

    /// Start a bounded, editor-line parse using this parser's rows and strict policy.
    pub fn parse_job(&self, text: Text) -> XmlParseJob {
        self.0.xml_parse_job(text)
    }

    /// Start a bounded job with owned UTF-16 units, configured node rows, and
    /// this handle's strict policy. Like [`Self::parse_utf16`], this uses exact
    /// units without line projection or a local fallback.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> XmlUnitParseJob {
        self.0.xml_unit_parse_job(source)
    }

    /// Install caller-driven viewport parsing in place of a synchronous
    /// attachment. In strict mode, a parse error ends the job; it does not
    /// reject a document transaction. Indentation, folds, bracket feedback,
    /// opt-in bidi marks, and a registered schema completion source use the
    /// published tree, not a staged result. An edit strictly in the unread
    /// tail can retain in-flight work. This does not reuse completed trees.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// The stock language-data facet shared by XML configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Install data on the stock XML facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock XML facet at a UTF-16 position, including inside
    /// surrogate pairs. Association affects mounted language boundaries.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if XML is active, even with a
    /// different root facet or before viewport publication. Otherwise return
    /// direct front matter mounts (including empty ranges) and Markdown code
    /// mount ranges with the stock facet.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Xml, self.data_facet())
    }

    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .as_ref()
                .is_some_and(|doc| doc.xml_at(position, side, self.data_facet()));
        }
        self.0.is_active_at(state, position, side)
    }

    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .as_ref()
                .and_then(|doc| doc.xml_body_with_facet(self.data_facet()))
                .into_iter()
                .collect();
        }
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

    /// Parse original bytes without the local editor fallback. Strict mode
    /// skips recovery. This is not XML schema validation.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }

    /// Parse exact UTF-16 units with this handle's policy and node rows.
    /// Ranges and error offsets count units, including unpaired surrogates.
    /// This does not project line breaks, reuse a tree, or use a local fallback.
    /// Permissive parsing uses bounded LR recovery, which can differ from
    /// upstream. Neither mode checks an XML schema.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.0.parse_xml_units(source)
    }

    pub(crate) fn mount_config(&self) -> (crate::language::lezer::NodeTypes, bool) {
        self.0.xml_mount_config()
    }

    pub(crate) fn parse_mount(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        fragments: &[crate::language::BodyFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        crate::language::xml::parse_mount(source, ranges, self.0.is_strict(), fragments)
            .map(|tree| self.0.configure_tree(tree))
    }

    /// Parse ordered, nonoverlapping parts of exact UTF-16 source. Multiple
    /// ranges must all be nonempty. The parser does not read excluded units
    /// or project line breaks. The tree starts at the first range and retains
    /// gaps; errors use absolute source offsets. Uses the same bounded LR
    /// parser, node properties, and strictness as [`Self::parse_utf16`].
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_unit_ranges(source, ranges, self.0.is_strict())
            .map(|tree| self.0.configure_tree(tree))
    }
}

impl NativeLanguageSupport {
    /// Return the shared stock parser handle for XML support.
    pub fn xml_language(self) -> Option<&'static XmlLanguage> {
        (self.language() == NativeLanguage::Xml).then(xml_language)
    }
}
