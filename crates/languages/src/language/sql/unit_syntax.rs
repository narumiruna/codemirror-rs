use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    ConfigurationError, LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        LanguageId,
        lezer::{
            ISOLATE, Isolation, LANGUAGE_DATA, LanguageFacet, LrUnitFold, LrUnitIndent, NodeTypes,
            STYLE_RULES, StyleRules, SyntaxTree, UNIT_FOLD, UNIT_INDENT, fold_unit_tree,
            stock_unit_comment_fold, unit_bracket_provider, unit_indent, unit_quote_provider,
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

static SYNTAX: LazyLock<StateField<Option<Arc<SqlUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            unit_language::active_sql(state)?
                .map(|(language, strict)| SqlUnitSyntax::parse(language, strict, state.text()))
                .transpose()
        },
        |previous: &Option<Arc<SqlUnitSyntax>>, update| {
            let state = update.state();
            let Some((language, strict)) = unit_language::active_sql(state)? else {
                return Ok(None);
            };
            if update.changes().is_empty()
                && let Some(previous) = previous
                && Arc::ptr_eq(&previous.language.0, &language.0)
                && previous.strict == strict
            {
                return Ok(Some(previous.clone()));
            }
            SqlUnitSyntax::parse(language, strict, state.text()).map(Some)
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
            unit_language::register_sql(self.clone(), strict),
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
            self.utf16_extension(strict),
            schema_completion_support_utf16(self, config),
            keyword_completion_support_utf16(self, upper_case_keywords),
        ])
    }

    /// The root data facet. Clones and both strictness modes share this facet.
    /// Install additional lossless data with [`LanguageFacet::of_utf16`].
    pub fn utf16_data_facet(&self) -> &LanguageFacet {
        self.unit_services()
            .rows
            .get(tables::TOP_RULE[1])
            .and_then(|root| root.data_facet())
            .expect("SQL Script data facet")
    }

    fn unit_services(&self) -> &Services {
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

#[derive(Debug)]
pub(super) struct Services {
    id: LanguageId,
    rows: NodeTypes,
    metadata: Extension,
}

impl Services {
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
        let indent: LrUnitIndent =
            Arc::new(|cx| Some(cx.base_indent()?.saturating_add(cx.context().unit())));
        let fold: LrUnitFold = Arc::new(|node, state| {
            let range = node.range();
            let line = state.text().line_at(range.start)?;
            Some((range.start + 100).min(line.range.end)..range.end)
        });
        let comment = stock_unit_comment_fold();
        let rows = NodeTypes::new(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            tables::TOP_RULE[1],
            &[0, 1, 2],
            |term, name, props| {
                // Both Statement terms get the same rules. The grammar has
                // no named delimiter partners: matching uses the shared scan
                // and groups do not add a separate indentation rule.
                match name {
                    "Script" => props.insert(&LANGUAGE_DATA, Some(data.clone())),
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
        );
        Self {
            id,
            rows,
            metadata: unit_language::metadata_provider(),
        }
    }
}

/// Current synchronous SQL syntax. All ranges count UTF-16 units.
#[derive(Debug)]
pub struct SqlUnitSyntax {
    language: SqlLanguage,
    strict: bool,
    text: Text,
    tree: SyntaxTree,
}

impl SqlUnitSyntax {
    fn parse(
        language: SqlLanguage,
        strict: bool,
        text: &Text,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let services = language.unit_services();
        let tree = language
            .parse_raw_utf16(&text.to_units(), strict)
            .map_err(ConfigurationError::StrictSyntax)?
            .with_node_types(services.id, services.rows.clone());
        Ok(Arc::new(Self {
            language,
            strict,
            text: text.clone(),
            tree,
        }))
    }

    /// The original structured editor text.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The parser's tree with SQL node rows and the dialect's root data facet.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for SqlUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, true, self.text.len())
    }
}

impl IndentSyntax for SqlUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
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
