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
        CLOSED_BY, FOLD, INDENT, ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, LrFoldCallback,
        LrIndentStrategy, LrUnitFold, LrUnitIndent, LrUnitParseJob, NodePropSource, NodeType,
        NodeTypes, OPENED_BY, ParseError, STYLE_RULES, StyleRules, SyntaxTree, UNIT_FOLD,
        UNIT_INDENT, session::RecoveringSession, stock_fold, stock_unit_fold,
    },
    SassDialect, SassTop, highlight, parse_raw_utf16, parse_raw_utf16_ranges, tables,
};

/// A Sass or SCSS configuration for exact UTF-16 input and lossless editor state.
/// Clones share one attachment identity.
#[derive(Clone, Debug)]
pub struct SassLanguage {
    dialect: SassDialect,
    top: SassTop,
    strict: bool,
    rows: NodeTypes,
    metadata: Extension,
}

/// The stock configuration for a Sass dialect: permissive `StyleSheet` parsing.
pub fn sass_language(dialect: SassDialect) -> &'static SassLanguage {
    static SCSS: LazyLock<SassLanguage> = LazyLock::new(|| SassLanguage {
        dialect: SassDialect::Scss,
        top: SassTop::Sheet,
        strict: false,
        rows: scss_rows(),
        metadata: unit_language::metadata_provider(),
    });
    static INDENTED: LazyLock<SassLanguage> = LazyLock::new(|| {
        let block = |row: &NodeType| row.name() == "Block";
        let indented = |row: &NodeType| matches!(row.name(), "Block" | "RuleSet");
        let fold: LrFoldCallback = Arc::new(|node, _| Some(node.range()));
        let fold_unit: LrUnitFold = Arc::new(|node, _| Some(node.range()));
        let (indent, indent_unit) = indent_step();
        SassLanguage {
            dialect: SassDialect::Indented,
            rows: SCSS.rows.extend(&[
                FOLD.add(move |node| block(node).then(|| Some(fold.clone()))),
                UNIT_FOLD.add(move |node| block(node).then(|| Some(fold_unit.clone()))),
                INDENT.add(move |node| indented(node).then(|| Some(indent.clone()))),
                UNIT_INDENT.add(move |node| indented(node).then(|| Some(indent_unit.clone()))),
            ]),
            metadata: unit_language::metadata_provider(),
            ..*SCSS
        }
    });
    match dialect {
        SassDialect::Scss => &SCSS,
        SassDialect::Indented => &INDENTED,
    }
}

impl SassLanguage {
    /// Set the top rule and strict policy. `None` keeps the current setting.
    /// The node rows and dialect do not change.
    pub fn configure(&self, top: Option<SassTop>, strict: Option<bool>) -> Self {
        Self {
            top: top.unwrap_or(self.top),
            strict: strict.unwrap_or(self.strict),
            rows: self.rows.clone(),
            metadata: unit_language::metadata_provider(),
            ..*self
        }
    }

    /// Override node properties without changing the dialect or parse rules.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self {
            rows: self.rows.extend(sources),
            metadata: unit_language::metadata_provider(),
            ..*self
        }
    }

    pub fn dialect(&self) -> SassDialect {
        self.dialect
    }

    /// Read the grammar rows in term order, including anonymous rows.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.rows.iter()
    }

    /// The stock language data facet, shared by Sass and SCSS.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        self.kind()
            .stylesheet_data_facet()
            .expect("Sass data facet")
    }

    /// Attach synchronous syntax to a lossless editor. Only the first unit
    /// language in precedence order parses. It uses one LF per stored break.
    /// A strict parse failure rejects the state change; queries use the active
    /// tree and the effective root data facet. No completion or input handlers
    /// are installed.
    pub fn utf16_extension(&self) -> Extension {
        let root_data = self
            .rows
            .get(self.top.term())
            .and_then(NodeType::data_facet);
        super::unit_syntax::install(self.clone(), root_data, self.metadata.clone(), None)
    }

    /// Opt in to viewport parsing for a whole lossless document. Use this
    /// handle's dialect, top rule, strict policy, and node rows. Publish an
    /// initial prefix and spend at most `edit_rounds` live parser rounds per
    /// document change. A strict syntax error reached by these live rounds
    /// rejects creation or the edit. Failed cutoff staging does not reject
    /// text. Continue with [`super::SassUnitViewport`] or
    /// [`super::SassUnitClockScheduler`]; errors found later stop that job.
    /// This does not install completion sources or change mounted parsing.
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
        crate::language::sass::SassUnitClockScheduler::view_worker().with_syntax(
            super::unit_syntax::install(self.clone(), None, self.metadata.clone(), Some(budget)),
        )
    }

    pub(in crate::language) fn physical_grammar(&self) -> crate::language::template_mixed::Grammar {
        (
            super::parser::physical_parser(self.dialect, self.top).raw(),
            self.rows.clone(),
            self.kind(),
            self.strict,
        )
    }

    pub(super) fn viewport_job(&self, units: Vec<u16>) -> LrUnitParseJob {
        let parser = super::unit_parser(self.dialect, self.top);
        LrUnitParseJob::new(units, self.rows.clone(), self.kind(), |units| {
            RecoveringSession::new_lr_units(parser.raw(), units, self.strict)
        })
    }

    /// Install a metadata row for the shared stock facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Check whether the active root advertises the stock facet at this unit
    /// position, even inside a surrogate pair.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole document range when either Sass dialect wins, even if
    /// its root facet was changed or removed. All positions are UTF-16 units.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        let kind = super::unit_syntax::attachment(state)?
            .map_or_else(|| self.kind(), |value| value.language.kind());
        unit_language::find_regions(state, kind, self.data_facet())
    }

    pub(super) const fn kind(&self) -> NativeLanguage {
        NativeLanguage::Sass(self.dialect)
    }

    pub(in crate::language) fn same_configuration(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }

    /// Parse exact UTF-16 units with this handle's dialect, top, strict policy,
    /// and node rows. See [`parse_raw_utf16`] for offset and recovery rules.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16(self.dialect, self.top, source, self.strict)
            .map(|tree| self.configure_tree(tree))
    }

    /// Parse selected UTF-16 ranges with this handle's configuration. Node
    /// offsets start at the first range and include gaps. Parse errors use
    /// absolute offsets. See [`parse_raw_utf16_ranges`] for range requirements.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16_ranges(self.dialect, self.top, source, ranges, self.strict)
            .map(|tree| self.configure_tree(tree))
    }

    fn configure_tree(&self, tree: SyntaxTree) -> SyntaxTree {
        tree.with_node_types(self.kind().highlight_id(), self.rows.clone())
    }
}

fn indent_step() -> (LrIndentStrategy, LrUnitIndent) {
    (
        Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.line_context().unit()))),
        Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.context().unit()))),
    )
}

fn scss_rows() -> NodeTypes {
    let block = stock_fold();
    let block_unit = stock_unit_fold();
    let comment: LrFoldCallback = Arc::new(|node, state| {
        let range = node.range();
        let tail = range.end.checked_sub(2)?..range.end;
        Some(
            range.start + 2..if state.text().slice(tail) == Some("*/") {
                range.end - 2
            } else {
                range.end
            },
        )
    });
    let comment_unit: LrUnitFold = Arc::new(|node, state| {
        let range = node.range();
        let tail = range.end.checked_sub(2)?..range.end;
        let closed = state
            .slice_doc(tail)
            .is_ok_and(|units| units == [0x2a, 0x2f]);
        Some(range.start + 2..if closed { range.end - 2 } else { range.end })
    });
    let (indent, indent_unit) = indent_step();
    let tops = [SassTop::Sheet.term(), SassTop::Styles.term()];
    NodeTypes::with_tops(
        tables::NODE_NAMES,
        tables::REPEAT_NODE_COUNT,
        &tops,
        &[0, 6, 7, 146],
        |term, name, props| {
            match name {
                "LineComment" | "Comment" | "StringLiteral" => {
                    props.insert(&ISOLATE, Some(Isolation::Auto));
                }
                "(" => props.insert(&CLOSED_BY, vec![")".into()]),
                ")" => props.insert(&OPENED_BY, vec!["(".into()]),
                "[" => props.insert(&CLOSED_BY, vec!["]".into()]),
                "]" => props.insert(&OPENED_BY, vec!["[".into()]),
                "{" => props.insert(&CLOSED_BY, vec!["}".into()]),
                "}" => props.insert(&OPENED_BY, vec!["{".into()]),
                // In the stock grammar both interpolation terms only have openedBy.
                "InterpolationStart" => props.insert(&OPENED_BY, vec!["InterpolationEnd".into()]),
                "InterpolationEnd" => props.insert(&OPENED_BY, vec!["InterpolationStart".into()]),
                _ if tops.contains(&term) => props.insert(
                    &LANGUAGE_DATA,
                    NativeLanguage::Sass(SassDialect::Scss)
                        .stylesheet_data_facet()
                        .cloned(),
                ),
                _ => (),
            }
            if name == "Declaration" {
                props.insert(&INDENT, Some(indent.clone()));
                props.insert(&UNIT_INDENT, Some(indent_unit.clone()));
            }
            match name {
                "Block" => {
                    props.insert(&FOLD, Some(block.clone()));
                    props.insert(&UNIT_FOLD, Some(block_unit.clone()));
                }
                "Comment" => {
                    props.insert(&FOLD, Some(comment.clone()));
                    props.insert(&UNIT_FOLD, Some(comment_unit.clone()));
                }
                _ => (),
            }
            if let Some(tags) = highlight::tags(name) {
                props.insert(&STYLE_RULES, StyleRules::normal(tags));
            }
        },
    )
}
