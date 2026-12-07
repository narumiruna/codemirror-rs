use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use crate::{
    Assoc, ChangeSet, ConfigurationError, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        lezer::{ParseError, SyntaxTree},
        markdown::markdown_snapshot,
        unit_language,
        wast::{
            WastDataFacet, WastDocument, WastLinePolicy, WastNodeType, WastNodeTypes, WastParseJob,
            WastPropSource, WastUnitMode, WastUnitParseJob, install_wast_utf16,
            parse_incremental_utf16_with_node_types, parse_raw_utf16_with_node_types,
            parse_raw_with_node_types, parse_utf16_ranges_with_node_types,
        },
    },
    utf16,
};

use super::{
    Attachment, NativeLanguageSupport, SupportedDocument, active_support, active_wast_viewport,
    attached_language_snapshot, install_attachment,
};
use crate::language_data::{NativeLanguage, NativeSyntax, support::StrictParser};

/// One installable WAST language and its parser configuration. Configured
/// copies have separate parser identities and share WAST's original facet.
#[derive(Clone)]
pub struct WastLanguage {
    config: Arc<WastConfig>,
    extension: Extension,
    unit_metadata: utf16::Extension,
}

impl PartialEq for WastLanguage {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.config, &other.config)
    }
}

impl Eq for WastLanguage {}

pub(crate) struct WastConfig {
    name: Arc<str>,
    pub(super) strict: bool,
    node_types: WastNodeTypes,
    line_policy: WastLinePolicy,
    explicit_viewport: OnceLock<Arc<Self>>,
    explicit_lf_viewport: OnceLock<Arc<Self>>,
}

impl WastConfig {
    pub(crate) fn root_node_type(&self) -> &WastNodeType {
        self.node_types.root()
    }

    pub(crate) fn viewport_job(&self, text: Text) -> WastParseJob {
        WastParseJob::viewport(text, self.node_types.clone(), self.strict, self.line_policy)
    }

    pub(crate) fn lone_cr_breaks(&self) -> bool {
        self.line_policy.lone_cr_breaks()
    }

    pub(super) fn with_viewport_policy(self: Arc<Self>, policy: WastLinePolicy) -> Arc<Self> {
        let slot = match policy {
            WastLinePolicy::Default => return self,
            WastLinePolicy::Explicit => &self.explicit_viewport,
            WastLinePolicy::ExplicitLf => &self.explicit_lf_viewport,
        };
        Arc::clone(slot.get_or_init(|| {
            Arc::new(Self {
                name: Arc::clone(&self.name),
                strict: self.strict,
                node_types: self.node_types.clone(),
                line_policy: policy,
                explicit_viewport: OnceLock::new(),
                explicit_lf_viewport: OnceLock::new(),
            })
        }))
    }

    pub(in crate::language_data::support) fn parse_document(
        &self,
        text: Text,
        policy: WastLinePolicy,
        reuse: Option<(&WastDocument, &ChangeSet)>,
    ) -> Result<WastDocument, ParseError> {
        let node_types = self.node_types.clone();
        if self.strict {
            WastDocument::parse_strict(text, node_types, policy, reuse)
        } else {
            Ok(WastDocument::parse_with_node_types(
                text, node_types, policy,
            ))
        }
    }
}

/// The stock permissive language used by the WAST attachment and catalog.
pub fn wast_language() -> &'static WastLanguage {
    static LANGUAGE: LazyLock<WastLanguage> =
        LazyLock::new(|| WastLanguage::new("wast", false, WastNodeTypes::stock()));
    &LANGUAGE
}

impl WastLanguage {
    fn new(name: &str, strict: bool, node_types: WastNodeTypes) -> Self {
        let config = Arc::new(WastConfig {
            name: Arc::from(name),
            strict,
            node_types,
            line_policy: WastLinePolicy::Default,
            explicit_viewport: OnceLock::new(),
            explicit_lf_viewport: OnceLock::new(),
        });
        let extension = install_attachment(Attachment::Wast(Arc::clone(&config)));
        Self {
            config,
            extension,
            unit_metadata: unit_language::metadata_provider(),
        }
    }

    /// Create a separate parser configuration. An empty name or `None`
    /// retains the current name. `Some(false)` restores recovery after a
    /// strict configuration. The node-type rows do not change.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self::new(
            name.filter(|name| !name.is_empty()).unwrap_or(self.name()),
            strict.unwrap_or(self.config.strict),
            self.config.node_types.clone(),
        )
    }

    /// Create a separate parser configuration with one batch of property sources.
    /// Visit rows in term order and sources in slice order. Each source reads
    /// the original row. Each value updates the pending row before the next
    /// source runs. Rows without contributions retain their identity.
    ///
    /// These properties are available on direct, synchronous, and viewport
    /// trees. They do not change the grammar. Editor services read the
    /// property keys they support.
    pub fn with_node_props(&self, sources: &[WastPropSource]) -> Self {
        Self::new(
            self.name(),
            self.config.strict,
            self.config.node_types.extend(sources),
        )
    }

    /// The parser's node-type rows in term ID order, including anonymous rows.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &WastNodeType> {
        self.config.node_types.iter()
    }

    pub fn name(&self) -> &str {
        &self.config.name
    }

    /// Install synchronous WAST syntax without key bindings or input handlers.
    /// A nonempty explicit separator keeps lone CR as syntax content.
    /// Explicit LF also keeps CR before LF in the parser input.
    /// Strict edits can share a verified App from the previous strict tree.
    /// A failed strict parse rejects the edit without error recovery.
    pub fn extension(&self) -> Extension {
        self.extension.clone()
    }

    /// Install synchronous WAST syntax and language data in a lossless editor.
    /// Only the first unit language in extension precedence order parses.
    /// The parser reads exact content units and one LF per stored line break.
    /// Parse errors reject state creation or the transaction. A document edit
    /// can share a verified shifted App or a standalone Tree from a packed
    /// sibling list. A reused Tree retains its original TreeBuffers.
    /// Strict mode does not run error recovery after a stall.
    /// Selection-only updates retain syntax.
    /// The active tree supplies fold, bracket, quote, and indentation queries.
    /// Data queries use the active tree's root facet and
    /// [`UNIT_SUBLANGUAGES`](crate::language::wast::UNIT_SUBLANGUAGES) rules.
    /// This does not install commands, mounts, or viewport parsing.
    pub fn utf16_extension(&self) -> utf16::Extension {
        install_wast_utf16(
            self.clone(),
            self.unit_metadata.clone(),
            WastUnitMode::Direct,
        )
    }

    /// Install caller-driven WAST parsing for a lossless editor state.
    /// The active parser starts without a tree. Use
    /// [`crate::language::wast::WastUnitViewport`] to stage and publish syntax.
    /// Edits are accepted without parsing, even in strict mode. Syntax services
    /// and positional data use only published trees.
    pub fn viewport_extension_utf16(&self) -> utf16::Extension {
        install_wast_utf16(
            self.clone(),
            self.unit_metadata.clone(),
            WastUnitMode::ManualViewport,
        )
    }

    /// Install whole-document lossless viewport syntax. Install targets at
    /// most 3,000 units in 3,001 live rounds. An edited candidate runs at
    /// most `edit_rounds` live rounds toward the mapped target. Input is
    /// exact UTF-16 content with one LF per stored break. A round can scan a
    /// whole token, which can extend past coverage. Input setup and staging
    /// are separate from the live-round quota. The parser's limits still apply.
    ///
    /// A strict syntax error reached during this live pass rejects creation
    /// or the edit. Staging failures, work limits, and errors found later by
    /// the worker do not. Unchanged fragments can retain physical Trees in
    /// a published balanced list. The round limit is not a 20 ms deadline. Use
    /// [`crate::language::wast::WastUnitClockScheduler`] for host-driven idle
    /// work. Syntax services use only published trees.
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
            crate::language::wast::WastUnitClockScheduler::view_worker()
                .with_syntax(utf16::Extension::default())
        });
        let syntax = install_wast_utf16(
            self.clone(),
            self.unit_metadata.clone(),
            WastUnitMode::StockViewport(budget),
        );
        utf16::Extension::group([syntax, WORKER.clone()])
    }

    /// Install the opt-in viewport parser for a native `EditorView`.
    /// A strict job stops on a live syntax error without rejecting an edit.
    /// A bare state uses the configured root facet. When a view publishes a
    /// tree, state and view data queries both use it for positional rules.
    /// Explicit LF keeps CR before LF in the parser input. Editor positions
    /// still treat CRLF as one break. Changing the syntax line policy drops
    /// the old publication and starts a new job.
    pub fn viewport_extension(&self) -> Option<Extension> {
        Some(install_attachment(Attachment::WastViewport(Arc::clone(
            &self.config,
        ))))
    }

    /// Start an editor-line WAST job with the configured rows and strict policy.
    pub fn parse_job(&self, text: Text) -> WastParseJob {
        WastParseJob::configured(
            text,
            self.config.node_types.clone(),
            self.config.strict,
            self.config.line_policy,
        )
    }

    /// Start an owned job over raw UTF-16 units, with the configured rows and
    /// strictness. This does not project stored editor breaks.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> WastUnitParseJob {
        WastUnitParseJob::with_config(source, self.config.node_types.clone(), self.config.strict)
    }

    /// Parse original bytes directly, without projecting editor line breaks.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        parse_raw_with_node_types(source, self.config.strict, self.config.node_types.clone())
    }

    /// Parse exact UTF-16 units with the configured rows and strictness.
    /// Node ranges and error offsets count units. This does not normalize
    /// line breaks or reuse parse state.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16_with_node_types(source, self.config.strict, self.config.node_types.clone())
    }

    pub(crate) fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_utf16_ranges_with_node_types(
            source,
            ranges,
            self.config.strict,
            self.config.node_types.clone(),
        )
    }

    pub(crate) fn mount_config(&self) -> (crate::language::lezer::NodeTypes, bool) {
        (self.config.node_types.rows(), self.config.strict)
    }

    pub(crate) fn parse_mount(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        fragments: &[crate::language::BodyFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        crate::language::wast::parse_mount(
            source,
            ranges,
            self.config.strict,
            self.config.node_types.clone(),
            fragments,
        )
    }

    pub(crate) fn parse_sync_utf16(
        &self,
        text: &utf16::Text,
        fragments: &[codemirror_syntax::TreeFragment<'_>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_incremental_utf16_with_node_types(
            text.to_units(),
            self.config.strict,
            fragments,
            self.config.node_types.clone(),
        )
    }

    pub(crate) fn parse_for_editor(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, ParseError> {
        self.parse_for_editor_with_policy(text, settings, WastLinePolicy::Default)
    }

    pub(crate) fn parse_for_editor_with_policy(
        &self,
        text: Text,
        settings: StreamSettings,
        policy: WastLinePolicy,
    ) -> Result<SupportedDocument, ParseError> {
        parse_configured(text, settings, &self.config, policy)
    }

    /// The original stock facet, even if parser props change the root facet.
    pub fn data_facet(&self) -> &'static WastDataFacet {
        crate::language::wast::stock_data_facet()
    }

    /// Add data to the original stock facet. A configured parser can
    /// select another facet on its root, including in a Markdown mount.
    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Install metadata for the original stock WAST facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> utf16::Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock WAST facet at a UTF-16 position, including inside
    /// surrogate pairs. Association affects front matter and Markdown mounts.
    pub fn is_active_at_utf16(
        &self,
        state: &utf16::EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document if WAST is active, even with a
    /// different root facet or before viewport publication. Otherwise return
    /// front matter and Markdown mount ranges with the stock facet.
    pub fn find_regions_utf16(
        &self,
        state: &utf16::EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Wast, self.data_facet())
    }

    /// The name of the active whole-document WAST configuration, if any.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        match active_support(&state.context()).expect("typed attached parser")? {
            Attachment::Wast(config) | Attachment::WastViewport(config) => {
                Some(Arc::clone(&config.name))
            }
            _ => None,
        }
    }

    /// Test whether the effective top node uses this language's original
    /// data facet at a UTF-8 byte boundary. Sublanguage rules do not change
    /// this identity. A viewport attachment checks the configured root without
    /// a syntax tree.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        if !state.text().is_char_boundary(position) {
            return false;
        }
        if let Some(config) = active_wast_viewport(&state.context()) {
            return config.root_node_type().data_facet() == Some(self.data_facet());
        }
        language_document(state)
            .is_some_and(|doc| doc.root_facet_at(position, side) == Some(self.data_facet()))
    }

    /// Return this language's regions in original UTF-8 bytes. An active
    /// whole-document WAST language returns the whole range even after a root
    /// facet change. A Markdown mount contributes only if its root facet matches.
    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        if active_wast_viewport(&state.context()).is_some() {
            return std::iter::once(0..state.text().len()).collect();
        }
        language_document(state).map_or_else(Vec::new, |doc| doc.wast_regions())
    }
}

fn language_document(state: &EditorState) -> Option<Arc<SupportedDocument>> {
    attached_language_snapshot(state).or_else(|| markdown_snapshot(state))
}

impl NativeLanguageSupport {
    /// Return the shared WAST root language from a loaded WAT or WAST support.
    pub fn wast_language(self) -> Option<&'static WastLanguage> {
        (self.language() == NativeLanguage::Wast).then(wast_language)
    }
}

pub(super) fn parse(
    text: Text,
    config: &Arc<WastConfig>,
    policy: WastLinePolicy,
) -> Result<SupportedDocument, ConfigurationError> {
    parse_configured(text, StreamSettings::default(), config, policy)
        .map_err(ConfigurationError::StrictSyntax)
}

fn parse_configured(
    text: Text,
    settings: StreamSettings,
    config: &Arc<WastConfig>,
    policy: WastLinePolicy,
) -> Result<SupportedDocument, ParseError> {
    let syntax = config.parse_document(text, policy, None)?;
    Ok(SupportedDocument {
        language: NativeLanguage::Wast,
        syntax: NativeSyntax::Wast(syntax),
        settings,
        markdown_parser: None,
        html_base: None,
        markdown_mounts: Vec::new(),
        strict_parser: config
            .strict
            .then(|| StrictParser::Wast(Arc::clone(config))),
    })
}
