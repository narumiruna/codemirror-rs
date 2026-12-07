use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;

mod job;
mod owned;
mod viewport;
pub(in crate::language) use owned::SqlOwnedJob;
pub use viewport::{SqlIdleClock, SqlParseWorker, sql_parse_clock_utf16, sql_parse_worker_utf16};
pub(super) mod wrapped;
pub use job::{SqlDonorSelection, SqlRangeParseOutput, SqlUnitParseJob, SqlUnitParseOutput};

use crate::{
    ConfigurationError, LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        LanguageId,
        lezer::{
            ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, LrUnitFold, LrUnitIndent,
            NodePropSource, NodeType, NodeTypes, STYLE_RULES, StyleRules, SyntaxTree, UNIT_FOLD,
            UNIT_INDENT, fold_unit_tree, stock_unit_comment_fold, unit_bracket_provider,
            unit_indent, unit_quote_provider,
        },
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        },
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, StateField, Text},
};

use super::{
    BLOCK_COMMENT, CLOSE_BRACKETS, LINE_COMMENT, SqlDialect, SqlLanguage, SqlNodeKind,
    SqlSchemaConfig, highlight, keyword_completion_support_utf16, schema_completion_support_utf16,
    tables,
};

static STOCK: LazyLock<crate::utf16::Facet<bool, bool>> = LazyLock::new(|| {
    crate::utf16::Facet::new(|values: &[&bool]| values.first().is_some_and(|value| **value))
});

static SYNTAX: LazyLock<StateField<Option<Arc<SqlUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            let Some((language, strict)) = unit_language::active_sql(state)? else {
                return Ok(None);
            };
            if *state.facet(&STOCK)? {
                viewport::parse(language, strict, state, None).map(Some)
            } else {
                SqlUnitSyntax::parse(language, strict, state.text(), None).map(Some)
            }
        },
        |previous: &Option<Arc<SqlUnitSyntax>>, update| {
            let state = update.state();
            let Some((language, strict)) = unit_language::active_sql(state)? else {
                return Ok(None);
            };
            let stock = *state.facet(&STOCK)?;
            let previous = previous.as_ref().filter(|old| {
                old.language.same_configuration(&language)
                    && old.strict == strict
                    && old.hosted().is_some() == stock
            });
            if update.changes().is_empty()
                && let Some(old) = previous
            {
                return Ok(Some(viewport::adopt(old, update).unwrap_or(old).clone()));
            }
            if stock {
                viewport::parse(
                    language,
                    strict,
                    state,
                    previous.map(|s| (s.as_ref(), update.changes())),
                )
                .map(Some)
            } else {
                let direct = previous.and_then(|s| match &s.output {
                    Output::Direct(out) => Some((out, update.changes())),
                    _ => None,
                });
                SqlUnitSyntax::parse(language, strict, state.text(), direct).map(Some)
            }
        },
    )
});

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

impl SqlLanguage {
    /// Attach this dialect's syntax and language data to a lossless editor.
    /// The first unit language in extension precedence order supplies the parser.
    /// Each edit reparses exact units, with one LF per stored break. `strict`
    /// disables recovery and rejects a state change if the parse fails. In
    /// either mode, native parser limits can also reject a state change.
    /// Use the shared UTF-16 syntax queries for folding, highlights, brackets,
    /// indentation, and bidi isolation marks. This installs no completion
    /// sources or input handlers.
    pub fn utf16_extension(&self, strict: bool) -> Extension {
        self.install_utf16(strict, false)
    }

    /// Install the stock 3,000-unit initial viewport and view-owned idle parser.
    pub fn stock_viewport_extension_utf16(&self, strict: bool) -> Extension {
        sql_parse_worker_utf16().with_syntax(self.install_utf16(strict, true))
    }

    fn install_utf16(&self, strict: bool, stock: bool) -> Extension {
        static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
            fold_syntax_provider(|state| {
                sql_syntax_utf16(state)
                    .expect("resolved SQL unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            })
        });
        static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
            indent_syntax_provider(|state| {
                sql_syntax_utf16(state)
                    .expect("resolved SQL unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            })
        });
        Extension::group([
            unit_language::register_sql(
                self.clone(),
                self.strict_mode(strict),
                STOCK.of(stock),
                STOCK.of(false),
            ),
            self.unit_services().metadata.clone(),
            FOLDS.clone(),
            INDENTATION.clone(),
            unit_bracket_provider(),
            unit_quote_provider(),
        ])
    }

    /// Attach the parser with the default keyword builder and optional schema
    /// completion. The schema source comes first when present. This does not
    /// install the completion session. This language supplies the SQL dialect.
    pub fn utf16_support(
        &self,
        strict: bool,
        config: SqlSchemaConfig<'_>,
        upper_case_keywords: bool,
    ) -> Extension {
        Extension::group([
            self.stock_viewport_extension_utf16(strict),
            schema_completion_support_utf16(self, config),
            keyword_completion_support_utf16(self, upper_case_keywords),
        ])
    }

    /// Install a stock bundle with shared exact-unit schema options, including native actions.
    pub fn utf16_support_items(
        &self,
        strict: bool,
        config: SqlSchemaConfig<'_, Arc<crate::autocomplete::utf16::PickedCompletion>>,
        upper_case_keywords: bool,
    ) -> Extension {
        let schema = config
            .schema
            .map(|_| super::completion::items_for(self, config, |s| s.encode_utf16().collect()));
        self.bundle_with_schema(
            strict,
            schema,
            super::keyword_completion_source_utf16(self, upper_case_keywords),
        )
    }

    /// Install the stock SQL bundle with exact UTF-16 schema names and options.
    pub fn utf16_support_units(
        &self,
        strict: bool,
        config: super::SqlUnitSchemaConfig<'_>,
        upper_case_keywords: bool,
    ) -> Extension {
        self.bundle_with_schema(
            strict,
            config.schema.map(|_| config.completion_source_for(self)),
            super::keyword_completion_source_utf16(self, upper_case_keywords),
        )
    }

    /// Install both exact-unit sources and retain options returned by the keyword builder.
    pub fn utf16_support_units_with(
        &self,
        strict: bool,
        config: super::SqlUnitSchemaConfig<'_>,
        upper_case_keywords: bool,
        build: impl FnMut(&[u16], &str) -> Arc<crate::autocomplete::utf16::PickedCompletion>,
    ) -> Extension {
        Extension::group([
            self.stock_viewport_extension_utf16(strict),
            self.utf16_completion_support_units_with(config, upper_case_keywords, build),
        ])
    }

    /// The completion part of the SQL bundle. Install this beside a host grammar
    /// that mounts this dialect without replacing that grammar's root parser.
    pub fn utf16_completion_support_units_with(
        &self,
        config: super::SqlUnitSchemaConfig<'_>,
        upper_case_keywords: bool,
        build: impl FnMut(&[u16], &str) -> Arc<crate::autocomplete::utf16::PickedCompletion>,
    ) -> Extension {
        self.completion_extensions(
            config.schema.map(|_| config.completion_source_for(self)),
            super::keyword_completion_source_units_with(self, upper_case_keywords, build),
        )
    }

    fn bundle_with_schema(
        &self,
        strict: bool,
        source: Option<crate::autocomplete::utf16::CompletionSource>,
        keywords: crate::autocomplete::utf16::CompletionSource,
    ) -> Extension {
        Extension::group([
            self.stock_viewport_extension_utf16(strict),
            self.completion_extensions(source, keywords),
        ])
    }

    fn completion_extensions(
        &self,
        source: Option<crate::autocomplete::utf16::CompletionSource>,
        keywords: crate::autocomplete::utf16::CompletionSource,
    ) -> Extension {
        let schema = source.map(|source| {
            self.utf16_data_facet()
                .of_utf16(LanguageData::default().with("autocomplete", source))
        });
        Extension::group([
            schema.unwrap_or_default(),
            self.utf16_data_facet()
                .of_utf16(LanguageData::default().with("autocomplete", keywords)),
        ])
    }

    /// Install the same ordered sources as `sql({schema, upperCaseKeywords, keywordCompletion})`.
    pub fn utf16_support_with(
        &self,
        strict: bool,
        config: SqlSchemaConfig<'_>,
        upper_case_keywords: bool,
        build: impl FnMut(&str, &str) -> crate::autocomplete::utf16::PickedCompletion,
    ) -> Extension {
        let keywords =
            super::keyword_completion_source_with_utf16(self, upper_case_keywords, build);
        Extension::group([
            self.stock_viewport_extension_utf16(strict),
            schema_completion_support_utf16(self, config),
            self.utf16_data_facet()
                .of_utf16(LanguageData::default().with("autocomplete", keywords)),
        ])
    }

    /// The configured language name. A rename does not replace the data facet.
    pub fn name(&self) -> &str {
        &self.unit_services().name
    }

    /// Return a configuration with new node properties for exact-unit trees.
    /// Unchanged terms share their node types with the original dialect.
    /// Tokenization, byte documents, and the dialect's data facet do not change.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        self.configure_language(sources, None)
    }

    /// Configure typed parser rows and optionally rename the language. An empty name retains the old name.
    pub fn configure_language(&self, sources: &[NodePropSource], name: Option<&str>) -> Self {
        self.configure_parser(
            SqlParserConfig {
                props: sources,
                ..Default::default()
            },
            name,
        )
        .expect("default SQL top")
    }

    /// Configure the stock SQL parser. Keep unspecified settings and the
    /// original language data facet. Only `Script` is a SQL top rule.
    pub fn configure_parser(
        &self,
        config: SqlParserConfig<'_>,
        name: Option<&str>,
    ) -> Result<Self, String> {
        if let Some(top) = config.top
            && !matches!(top, "" | "Script")
        {
            return Err(format!("Invalid top rule name {top}"));
        }
        let old = self.unit_services();
        let current = self.external_tokenizer();
        let replace = config
            .tokenizers
            .iter()
            .find(|(from, _)| current.same(from))
            .map(|(_, to)| to);
        let scanner = replace.cloned().or_else(|| old.scanner.clone());
        let changed = replace.is_some() || config.context_tracker.is_some();
        let tracker = config.context_tracker.or_else(|| old.tracker.clone());
        let parsers = if changed
            || config
                .buffer_length
                .is_some_and(|len| len != self.buffer_length())
        {
            let scanner = scanner.as_ref().unwrap_or(&current);
            let len = config.buffer_length.unwrap_or_else(|| self.buffer_length());
            Some(Arc::new((
                super::sql_parser(scanner, true, Some(len), tracker.as_ref()),
                super::sql_parser(scanner, false, Some(len), tracker.as_ref()),
            )))
        } else {
            old.parsers.clone()
        };
        Ok(Self(
            self.0.clone(),
            Some(Arc::new(Services {
                id: old.id,
                name: name.filter(|s| !s.is_empty()).unwrap_or(&old.name).into(),
                rows: old.rows.extend(config.props),
                parsers,
                scanner,
                tracker,
                wrappers: old.wrappers.iter().cloned().chain(config.wrap).collect(),
                strict: config.strict.unwrap_or(old.strict),
                metadata: unit_language::metadata_provider(),
            })),
        ))
    }

    pub fn has_wrappers(&self) -> bool {
        self.1.as_ref().is_some_and(|s| !s.wrappers.is_empty())
    }

    pub fn buffer_length(&self) -> usize {
        self.lf_parser().raw().buffer_length()
    }

    pub(super) fn strict_mode(&self, requested: bool) -> bool {
        requested || self.1.as_ref().is_some_and(|s| s.strict)
    }

    /// Read all configured SQL node types, including anonymous repeat groups.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.unit_services().rows.iter()
    }

    /// Parse exact UTF-16 like [`Self::parse_raw_utf16`], retaining the configured rows.
    pub fn parse_utf16(
        &self,
        source: &[u16],
        strict: bool,
    ) -> Result<SyntaxTree, crate::language::lezer::ParseError> {
        let services = self.unit_services();
        if !services.wrappers.is_empty() {
            return self
                .wrapped_ranges(
                    source,
                    std::slice::from_ref(&(0..source.len())),
                    strict,
                    None,
                )
                .map(|r| r.0);
        }
        self.lf_parser()
            .raw()
            .parse_lr_utf16_retaining_cold_layout(source, self.strict_mode(strict))
            .map(|tree| {
                SyntaxTree::from_raw(tree).with_node_types(services.id, services.rows.clone())
            })
    }

    /// Parse selected UTF-16 ranges as one mounted SQL tree. The tree starts at the
    /// first selected range; its positions retain gaps. Error offsets are absolute.
    pub fn parse_utf16_ranges(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        strict: bool,
    ) -> Result<SyntaxTree, crate::language::lezer::ParseError> {
        let services = self.unit_services();
        if !services.wrappers.is_empty() {
            return self
                .wrapped_ranges(source, ranges, strict, None)
                .map(|(tree, _, _)| tree);
        }
        self.lf_parser()
            .raw()
            .parse_lr_utf16_ranges_retaining_cold_layout(source, ranges, self.strict_mode(strict))
            .map(|tree| {
                SyntaxTree::from_raw(tree).with_node_types(services.id, services.rows.clone())
            })
    }

    /// The original dialect facet, even if a configured Script row uses a different one.
    pub fn utf16_data_facet(&self) -> &LanguageFacet {
        self.stock_services()
            .root_data()
            .expect("SQL Script data facet")
    }

    pub(in crate::language) fn effective_utf16_data(&self) -> Option<&LanguageFacet> {
        self.unit_services().root_data()
    }

    pub(super) fn unit_services(&self) -> &Services {
        self.1.as_deref().unwrap_or_else(|| self.stock_services())
    }

    fn stock_services(&self) -> &Services {
        self.0
            .unit_services
            .get_or_init(|| Services::new(self.0.dialect))
    }
}

pub(crate) fn stock_data() -> LanguageData {
    let units = |token: &str| token.encode_utf16().collect();
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(units(LINE_COMMENT)),
                block: Some((units(BLOCK_COMMENT.0), units(BLOCK_COMMENT.1))),
            },
        )
        .with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(CLOSE_BRACKETS.map(|ch| vec![ch as u16]).into()),
                ..Default::default()
            },
        )
}

/// Typed SQL parser settings. Buffer lengths count UTF-16 units. The SQL
/// grammar has no LR dialect switches; SQL dialects use tokenizer rules.
#[derive(Default)]
pub struct SqlParserConfig<'a> {
    pub props: &'a [NodePropSource],
    pub top: Option<&'a str>,
    pub strict: Option<bool>,
    pub buffer_length: Option<usize>,
    pub wrap: Option<crate::language::lezer::partial::ParseWrapper>,
    pub tokenizers: &'a [(super::SqlTokenizer, super::SqlTokenizer)],
    pub context_tracker: Option<super::SqlContextTracker>,
}

#[derive(Debug)]
pub(super) struct Services {
    pub(super) scanner: Option<super::SqlTokenizer>,
    pub(super) tracker: Option<super::SqlContextTracker>,
    wrappers: Vec<crate::language::lezer::partial::ParseWrapper>,
    pub(super) parsers: Option<Arc<(super::Parser, super::Parser)>>,
    strict: bool,
    name: Box<str>,
    id: LanguageId,
    rows: NodeTypes,
    metadata: Extension,
}

impl Services {
    fn root_data(&self) -> Option<&LanguageFacet> {
        self.rows
            .get(tables::TOP_RULE[1])
            .and_then(NodeType::data_facet)
    }

    fn new(dialect: Option<SqlDialect>) -> Self {
        let (id, data) = dialect.map_or_else(
            || {
                (
                    LanguageId::new("codemirror:sql"),
                    LanguageFacet::with_utf16_default(None, Some(stock_data())),
                )
            },
            |dialect| {
                (
                    NativeLanguage::Sql(dialect).highlight_id(),
                    dialect.data_facet().clone(),
                )
            },
        );
        let rows = Self::grammar_rows()
            .extend(&[LANGUAGE_DATA.add(move |n| n.is_top().then(|| Some(data.clone())))]);
        Self {
            name: super::NAME.into(),
            parsers: None,
            scanner: None,
            tracker: None,
            wrappers: Vec::new(),
            strict: false,
            id,
            rows,
            metadata: unit_language::metadata_provider(),
        }
    }

    // SQLDialect.define replaces the tokenizer and the Script data facet.
    // Every other stock row comes from the same configured grammar.
    fn grammar_rows() -> &'static NodeTypes {
        static ROWS: LazyLock<NodeTypes> = LazyLock::new(|| {
            let indent: LrUnitIndent =
                Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.context().unit())));
            let fold: LrUnitFold = Arc::new(|node, state| {
                let range = node.range();
                let line = state.text().line_at(range.start)?;
                Some((range.start + 100).min(line.range.end)..range.end)
            });
            let comment = stock_unit_comment_fold();
            NodeTypes::new(
                tables::NODE_NAMES,
                tables::REPEAT_NODE_COUNT,
                tables::TOP_RULE[1],
                &[0, 1, 2],
                |term, name, props| {
                    // Both Statement terms get the same rules. The grammar has
                    // no named delimiter partners: matching uses the shared scan
                    // and groups do not add a separate indentation rule.
                    match name {
                        "Statement" => {
                            props.insert(&UNIT_INDENT, Some(indent.clone()));
                            props.insert(&UNIT_FOLD, Some(fold.clone()));
                        }
                        "BlockComment" => props.insert(&UNIT_FOLD, Some(comment.clone())),
                        _ => (),
                    }
                    if !name.is_empty() {
                        let kind = SqlNodeKind::from_term(term);
                        if let Some(tags) = highlight::stock_tags(kind) {
                            props.insert(&STYLE_RULES, StyleRules::normal(tags));
                        }
                        if kind.bidi_isolate().is_some() {
                            props.insert(&ISOLATE, Some(Isolation::Auto));
                        }
                    }
                },
            )
        });
        &ROWS
    }
}

#[derive(Debug)]
enum Output {
    Direct(SqlUnitParseOutput),
    Hosted(viewport::Hosted),
}

/// Current published SQL syntax. All ranges count UTF-16 units.
#[derive(Debug)]
pub struct SqlUnitSyntax {
    language: SqlLanguage,
    strict: bool,
    text: Text,
    output: Output,
}

impl SqlUnitSyntax {
    fn hosted(&self) -> Option<&viewport::Hosted> {
        match &self.output {
            Output::Hosted(h) => Some(h),
            _ => None,
        }
    }

    /// Requested coverage; a token can extend past this position.
    pub fn parsed_to(&self) -> usize {
        self.hosted().map_or(self.text.len(), |h| h.stage.target)
    }

    fn parse(
        language: SqlLanguage,
        strict: bool,
        text: &Text,
        previous: Option<(&SqlUnitParseOutput, &crate::utf16::ChangeDesc)>,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let output = language
            .utf16_parse_job(text.to_units(), strict, previous)
            .advance(text.len(), usize::MAX)
            .map_err(ConfigurationError::StrictSyntax)?
            .expect("unlimited rounds reach EOF");
        Ok(Arc::new(Self {
            language,
            strict,
            text: text.clone(),
            output: Output::Direct(output),
        }))
    }

    /// The original structured editor text.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The parser's tree with SQL node rows and the dialect's root data facet.
    pub fn tree(&self) -> &SyntaxTree {
        match &self.output {
            Output::Direct(out) => out.tree(),
            Output::Hosted(h) => &h.stage.publication.tree,
        }
    }

    /// Number of closed SQL subtrees consumed by this revision.
    pub fn reused_subtrees(&self) -> usize {
        match &self.output {
            Output::Direct(out) => out.reused_subtrees,
            Output::Hosted(h) => h.stage.publication.reused_subtrees,
        }
    }
}

impl FoldSyntax for SqlUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(
            self.tree(),
            state,
            line,
            self.parsed_to() == self.text.len(),
            self.text.len(),
        )
    }
}

impl IndentSyntax for SqlUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indentation(self.tree(), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(self.tree(), position)
    }
}

/// Read the current SQL syntax if SQL is active. This query does not parse.
pub fn sql_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<SqlUnitSyntax>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}
