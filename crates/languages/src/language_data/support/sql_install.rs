use std::sync::{Arc, OnceLock};

use crate::{
    Assoc, EditorState, Extension,
    autocomplete::session::{CompletionItem, SourceResult},
    language::{
        LanguageData,
        sql::{
            SqlDialect, SqlKeywordCompletionSource, SqlSchemaConfig, keyword_completion_source,
            schema_completion_source, stock_unit_data,
        },
    },
};

use super::{
    LrDataFacet, NativeLanguage, NativeSyntax, attached_language_snapshot,
    completion::sql_keywords, metadata,
};

/// A callable SQL `autocomplete` value. Positions are original UTF-8 bytes.
pub type SqlCompletionSource =
    Arc<dyn Fn(&EditorState, usize, bool) -> Option<SourceResult> + Send + Sync>;

impl SqlDialect {
    /// The bare byte language extension, without completion providers.
    pub fn extension(self) -> Extension {
        sql_language_extension(self)
    }

    /// Install configured byte SQL support, with schema options before keywords.
    pub fn support(self, config: SqlSchemaConfig<'_>, uppercase: bool) -> Extension {
        self.bundle(
            config,
            keyword_completion_source(self.language(), uppercase),
        )
    }

    /// Install a keyword source built with a custom completion builder.
    pub fn support_with(
        self,
        config: SqlSchemaConfig<'_>,
        uppercase: bool,
        build: impl FnMut(&str, &str) -> CompletionItem,
    ) -> Extension {
        self.bundle(
            config,
            SqlKeywordCompletionSource::with_builder(self.language(), uppercase, build),
        )
    }

    fn bundle(
        self,
        config: SqlSchemaConfig<'_>,
        keywords: SqlKeywordCompletionSource,
    ) -> Extension {
        let mut extensions = vec![self.extension()];
        if config.schema.is_some() {
            let schema = schema_completion_source(SqlSchemaConfig {
                dialect: self.spec(),
                ..config
            });
            extensions.push(sql_provider(self, move |doc, at, explicit| {
                schema.complete(doc, at, explicit)
            }));
        }
        extensions.push(sql_provider(self, move |doc, at, explicit| {
            keywords.complete(doc, at, explicit)
        }));
        Extension::group(extensions)
    }

    /// The language data facet of this stock dialect's byte and lossless attachments.
    pub fn data_facet(self) -> &'static LrDataFacet {
        static FACETS: [OnceLock<LrDataFacet>; 8] = [const { OnceLock::new() }; 8];
        FACETS[self as usize].get_or_init(|| {
            LrDataFacet::with_utf16_default(
                Some(metadata(NativeLanguage::Sql(self))),
                Some(stock_unit_data()),
            )
        })
    }
}

pub(super) fn sql_extension(dialect: SqlDialect) -> Extension {
    static BUNDLES: [OnceLock<Extension>; 8] = [const { OnceLock::new() }; 8];
    BUNDLES[dialect as usize]
        .get_or_init(|| {
            Extension::group([
                sql_language_extension(dialect),
                sql_support_extension(dialect),
            ])
        })
        .clone()
}

pub(super) fn sql_language_extension(dialect: SqlDialect) -> Extension {
    static LANGUAGES: [OnceLock<Extension>; 8] = [const { OnceLock::new() }; 8];
    LANGUAGES[dialect as usize]
        .get_or_init(|| {
            NativeLanguage::Sql(dialect)
                .support()
                .tracked_syntax_extension()
        })
        .clone()
}

pub(super) fn sql_support_extension(dialect: SqlDialect) -> Extension {
    static SUPPORTS: [OnceLock<Extension>; 8] = [const { OnceLock::new() }; 8];
    SUPPORTS[dialect as usize]
        .get_or_init(|| {
            sql_provider(dialect, move |doc, at, explicit| {
                sql_keywords(dialect).complete(doc, at, explicit)
            })
        })
        .clone()
}

fn sql_provider(
    dialect: SqlDialect,
    complete: impl Fn(&crate::language::sql::SqlDocument, usize, bool) -> Option<SourceResult>
    + Send
    + Sync
    + 'static,
) -> Extension {
    let source: SqlCompletionSource = Arc::new(move |state, at, explicit| {
        let active = attached_language_snapshot(state)?;
        if active.language_at(at, Assoc::Before)? != NativeLanguage::Sql(dialect) {
            return None;
        }
        let NativeSyntax::Sql(doc) = active.syntax() else {
            return None;
        };
        complete(doc, at, explicit)
    });
    dialect
        .data_facet()
        .of(LanguageData::default().with("autocomplete", source))
}
