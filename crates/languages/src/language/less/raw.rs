use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::unit_language,
    language_data::NativeLanguage,
    utf16::{EditorState, Extension},
};

use super::{
    super::lezer::{
        CLOSED_BY, FOLD, INDENT, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet,
        LrIndentStrategy, LrUnitIndent, LrUnitParseJob, NodePropSource, NodeType, NodeTypes,
        OPENED_BY, ParseError, STYLE_RULES, StyleRules, SyntaxTree, UNIT_FOLD, UNIT_INDENT,
        session::RecoveringSession, stock_fold, stock_unit_fold,
    },
    highlight, parse_raw_utf16, parse_raw_utf16_ranges,
    parser::PARSER,
    tables,
};

/// A Less parser configuration for raw UTF-16 input or a lossless editor.
/// Clones share one attachment identity.
#[derive(Clone, Debug)]
pub struct LessLanguage {
    strict: bool,
    rows: NodeTypes,
    // Distinct handles install distinct providers. Clones keep the identity.
    metadata: Extension,
}

/// The stock Less configuration: permissive parsing with the `StyleSheet` top rule.
pub fn less_language() -> &'static LessLanguage {
    static LANGUAGE: LazyLock<LessLanguage> = LazyLock::new(|| LessLanguage {
        strict: false,
        rows: stock_rows(),
        metadata: unit_language::metadata_provider(),
    });
    &LANGUAGE
}

impl LessLanguage {
    /// Set the strict policy without changing the node rows.
    pub fn configure(&self, strict: bool) -> Self {
        Self {
            strict,
            rows: self.rows.clone(),
            metadata: unit_language::metadata_provider(),
        }
    }

    /// Override node properties without changing the parse rules. Rows not
    /// affected by the sources are shared with the original configuration.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self {
            rows: self.rows.extend(sources),
            metadata: unit_language::metadata_provider(),
            ..*self
        }
    }

    /// Read immutable grammar rows in term order, including anonymous repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.rows.iter()
    }

    /// The stock data facet, shared by all Less configurations.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        stock_facet()
    }

    /// Attach synchronous Less syntax and metadata to a lossless editor.
    /// Only the first unit language in precedence order parses. Less uses its
    /// configured rows and strictness, with one LF per stored text break.
    /// A parse error rejects the state change. The root row controls metadata.
    /// The tree supplies shared editor queries. No completion sources or input
    /// handlers are installed.
    pub fn utf16_extension(&self) -> Extension {
        let root_data = self.rows.get(tables::TOP).and_then(NodeType::data_facet);
        super::unit_syntax::install(self.clone(), root_data, self.metadata.clone(), None)
    }

    /// Opt in to viewport parsing for a whole lossless document. Use the
    /// configured strict policy and node rows. Publish an initial prefix and
    /// spend at most `edit_rounds` live parser rounds per accepted edit.
    /// A strict syntax error reached by these live rounds rejects creation
    /// or the edit. Failed cutoff staging does not reject text. Continue
    /// parsing and publish with [`super::LessUnitViewport`] or
    /// [`super::LessUnitClockScheduler`]; errors found later stop that job.
    /// This does not install completion sources or change mounted Less.
    pub fn stock_viewport_extension_utf16(&self, edit_rounds: NonZeroUsize) -> Extension {
        self.viewport_extension(crate::language::lezer::PrefixBudget::Rounds(
            edit_rounds.get(),
        ))
    }

    /// Install the view-owned worker and use a 20 ms host clock for bootstrap
    /// and state updates. The clock returns monotonic milliseconds.
    pub fn timed_viewport_extension_utf16(
        &self,
        now_ms: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Extension {
        self.viewport_extension(crate::language::lezer::PrefixBudget::Timed(
            crate::language::lezer::PrefixClock::new(now_ms),
        ))
    }

    pub(super) fn viewport_extension(
        &self,
        budget: crate::language::lezer::PrefixBudget,
    ) -> Extension {
        crate::language::less::LessUnitClockScheduler::view_worker().with_syntax(
            super::unit_syntax::install(self.clone(), None, self.metadata.clone(), Some(budget)),
        )
    }

    pub(in crate::language) fn physical_grammar(&self) -> crate::language::template_mixed::Grammar {
        (
            super::parser::PHYSICAL.raw(),
            self.rows.clone(),
            NativeLanguage::Less,
            self.strict,
        )
    }

    pub(super) fn viewport_job(&self, units: Vec<u16>) -> LrUnitParseJob {
        // Less uses deterministic unit scanners, fixed specializers and no
        // context tracker. This uses the raw parser's mode and recovery limits.
        LrUnitParseJob::new(units, self.rows.clone(), NativeLanguage::Less, |units| {
            RecoveringSession::new_lr_units(PARSER.raw(), units, self.strict)
        })
    }

    /// Install a metadata row for the stock Less facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Check whether the active root advertises the stock Less facet at this
    /// UTF-16 position, including positions inside surrogate pairs.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole document range when Less wins, even if its root facet
    /// was changed or removed. Ranges count exact UTF-16 units.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Less, self.data_facet())
    }

    pub(in crate::language) fn same_configuration(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }

    /// Parse exact units and attach this configuration's rows to the tree.
    /// See [`parse_raw_utf16`] for offset and recovery rules.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16(source, self.strict).map(|tree| self.configure_tree(tree))
    }

    /// Parse selected UTF-16 ranges with this handle's configuration. Node
    /// offsets start at the first range and include gaps. Parse errors use
    /// absolute offsets. See [`parse_raw_utf16_ranges`] for range requirements.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16_ranges(source, ranges, self.strict).map(|tree| self.configure_tree(tree))
    }

    fn configure_tree(&self, tree: SyntaxTree) -> SyntaxTree {
        tree.with_node_types(NativeLanguage::Less.highlight_id(), self.rows.clone())
    }
}

fn stock_facet() -> &'static LanguageFacet {
    NativeLanguage::Less
        .stylesheet_data_facet()
        .expect("Less data facet")
}

fn stock_rows() -> NodeTypes {
    let fold = stock_fold();
    let unit_fold = stock_unit_fold();
    let indent: LrIndentStrategy =
        Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.line_context().unit())));
    let unit_indent: LrUnitIndent =
        Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.context().unit())));
    NodeTypes::new(
        tables::NODE_NAMES,
        tables::REPEAT_NODE_COUNT,
        tables::TOP,
        &[0, 3, 4],
        |term, name, props| {
            match term {
                3 | 4 | 30 => props.insert(&ISOLATE, Some(Isolation::Auto)),
                tables::TOP => props.insert(&LANGUAGE_DATA, Some(stock_facet().clone())),
                17 => props.insert(&OPENED_BY, vec!["(".into()]),
                26 => props.insert(&CLOSED_BY, vec![")".into()]),
                59 => props.insert(&OPENED_BY, vec!["{".into()]),
                60 => props.insert(&CLOSED_BY, vec!["}".into()]),
                _ => (),
            }
            match name {
                "Declaration" => {
                    props.insert(&INDENT, Some(indent.clone()));
                    props.insert(&UNIT_INDENT, Some(unit_indent.clone()));
                }
                "Block" => {
                    props.insert(&FOLD, Some(fold.clone()));
                    props.insert(&UNIT_FOLD, Some(unit_fold.clone()));
                }
                _ => (),
            }
            if let Some(tags) = highlight::stock_row_tags(name) {
                props.insert(&STYLE_RULES, StyleRules::normal(tags));
            }
        },
    )
}
