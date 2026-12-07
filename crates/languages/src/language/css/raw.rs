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
    CssTop, highlight, parse_raw_utf16, parse_raw_utf16_ranges, tables,
};

/// A CSS parser configuration for raw UTF-16 input or a lossless editor.
/// Clones share one attachment identity.
#[derive(Clone, Debug)]
pub struct CssLanguage {
    top: CssTop,
    strict: bool,
    rows: NodeTypes,
    // Distinct handles install distinct providers. Clones keep the identity.
    metadata: Extension,
}

/// The stock CSS configuration: permissive parsing with the `StyleSheet` top rule.
pub fn css_language() -> &'static CssLanguage {
    static LANGUAGE: LazyLock<CssLanguage> = LazyLock::new(|| CssLanguage {
        top: CssTop::Sheet,
        strict: false,
        rows: stock_rows(),
        metadata: unit_language::metadata_provider(),
    });
    &LANGUAGE
}

impl CssLanguage {
    /// Select a top rule and strict policy. `None` keeps the current setting.
    /// Changing either setting does not change the node rows.
    pub fn configure(&self, top: Option<CssTop>, strict: Option<bool>) -> Self {
        Self {
            top: top.unwrap_or(self.top),
            strict: strict.unwrap_or(self.strict),
            rows: self.rows.clone(),
            metadata: unit_language::metadata_provider(),
        }
    }

    /// Override node properties. Rows not affected by the sources are shared.
    /// The properties do not affect tokenization or recovery.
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

    /// The stock data facet, shared by all CSS configurations.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        stock_facet()
    }

    /// Attach synchronous CSS syntax and metadata to a lossless editor.
    /// The first unit language in precedence order supplies the parser. When
    /// CSS wins, parse exact units with one LF per stored break, using the
    /// configured top, strictness, and node rows. A parse error rejects the
    /// state change. The effective root row controls metadata. The tree supplies
    /// the shared fold, highlight, indentation, and bracket queries. No
    /// completion sources or input handlers are installed.
    pub fn utf16_extension(&self) -> Extension {
        let root_data = self
            .rows
            .get(self.top.term())
            .and_then(NodeType::data_facet);
        super::unit_syntax::install(self.clone(), root_data, self.metadata.clone(), None)
    }

    /// Attach stock-style viewport parsing to a whole lossless document.
    /// Use the configured top, strictness, and node rows. Create an initial
    /// prefix and spend at most `edit_rounds` live parser rounds per edit.
    /// A strict syntax error reached by these live rounds rejects creation
    /// or the edit. Failed cutoff staging does not reject text. Continue
    /// parsing and publish with [`super::CssUnitViewport`] or
    /// [`super::CssUnitClockScheduler`]; errors found later stop that job.
    /// This does not change mounted CSS or install completion sources.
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
        crate::language::css::CssUnitClockScheduler::view_worker().with_syntax(
            super::unit_syntax::install(self.clone(), None, self.metadata.clone(), Some(budget)),
        )
    }

    pub(in crate::language) fn physical_grammar(&self) -> crate::language::template_mixed::Grammar {
        (
            self.top.physical_parser().raw(),
            self.rows.clone(),
            NativeLanguage::Css,
            self.strict,
        )
    }

    pub(super) fn viewport_job(&self, units: Vec<u16>) -> LrUnitParseJob {
        LrUnitParseJob::new(units, self.rows.clone(), NativeLanguage::Css, |units| {
            RecoveringSession::new_lr_units(self.top.raw_parser().raw(), units, self.strict)
        })
    }

    /// Install a metadata row for the stock CSS facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Check whether the active root advertises the stock CSS facet at this
    /// UTF-16 position, including in a mount or inside a surrogate pair.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole document range when CSS wins, even if its root facet
    /// was changed or removed. In a supported host, return the direct mount
    /// ranges that use the stock CSS facet. Ranges count exact UTF-16 units.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, NativeLanguage::Css, self.data_facet())
    }

    pub(in crate::language) fn same_configuration(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }

    /// Parse exact units and attach this configuration's rows to the tree.
    /// See [`parse_raw_utf16`] for offset and recovery rules.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16(self.top, source, self.strict)
            .map(|tree| tree.with_node_types(NativeLanguage::Css.highlight_id(), self.rows.clone()))
    }

    /// Parse selected UTF-16 ranges with this handle's configuration. Node
    /// offsets start at the first range and include gaps. Parse errors use
    /// absolute offsets. See [`parse_raw_utf16_ranges`] for range requirements.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16_ranges(self.top, source, ranges, self.strict)
            .map(|tree| tree.with_node_types(NativeLanguage::Css.highlight_id(), self.rows.clone()))
    }
}

fn stock_facet() -> &'static LanguageFacet {
    NativeLanguage::Css
        .stylesheet_data_facet()
        .expect("CSS data facet")
}

fn stock_rows() -> NodeTypes {
    let tops = [CssTop::Sheet.term(), CssTop::Styles.term()];
    let fold = stock_fold();
    let unit_fold = stock_unit_fold();
    let indent: LrIndentStrategy =
        Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.line_context().unit())));
    let unit_indent: LrUnitIndent =
        Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.context().unit())));
    NodeTypes::with_tops(
        tables::NODE_NAMES,
        tables::REPEAT_NODE_COUNT,
        &tops,
        &[0, 5, 130],
        |term, name, props| {
            match term {
                5 | 38 => props.insert(&ISOLATE, Some(Isolation::Auto)),
                23 => props.insert(&OPENED_BY, vec!["(".into()]),
                24 => props.insert(&CLOSED_BY, vec![")".into()]),
                30 => props.insert(&OPENED_BY, vec!["[".into()]),
                31 => props.insert(&CLOSED_BY, vec!["]".into()]),
                33 => props.insert(&OPENED_BY, vec!["{".into()]),
                34 => props.insert(&CLOSED_BY, vec!["}".into()]),
                _ if tops.contains(&term) => {
                    props.insert(&LANGUAGE_DATA, Some(stock_facet().clone()))
                }
                _ => (),
            }
            match name {
                "Declaration" => {
                    props.insert(&INDENT, Some(indent.clone()));
                    props.insert(&UNIT_INDENT, Some(unit_indent.clone()));
                }
                "Block" | "KeyframeList" => {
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
