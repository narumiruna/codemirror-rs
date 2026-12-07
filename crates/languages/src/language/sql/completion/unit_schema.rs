use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{
    CompletionSource, CompletionSourceResult, PickedCompletion,
};

use crate::{
    EditError, LanguageData,
    utf16::{EditorState, Extension},
};

use super::super::SqlLanguage;
use super::{
    SqlSchemaConfig,
    schema::{Schema, SchemaItem, compile_schema, needs_quotes},
    unit_context::{UnitContext, quoted_span},
};

type Options = Arc<[Arc<PickedCompletion>]>;

/// Lossless SQL configuration. Use `Vec<u16>` for namespace keys and generated
/// column names, unit slices for defaults, and shared options for explicit items.
/// In contrast, `SqlSchemaConfig` with its default type parameters takes strings.
pub type SqlUnitSchemaConfig<'a> = SqlSchemaConfig<'a, Arc<PickedCompletion>, [u16]>;

impl SqlUnitSchemaConfig<'_> {
    /// Use the defining dialect's first delimiter unit and identifier case policy.
    pub fn completion_source_for(self, language: &SqlLanguage) -> CompletionSource {
        items_for(language, self, <[u16]>::to_vec)
    }

    /// Compile the schema without borrowing it. Do not decode or normalize names.
    pub fn completion_source(self) -> CompletionSource {
        source(
            self,
            <[u16]>::to_vec,
            self.dialect.identifier_quotes.encode_utf16().next(),
            self.dialect.case_insensitive_identifiers,
            |item| item,
        )
    }
}

pub(in crate::language::sql) fn items_for<N: ?Sized + ToOwned>(
    language: &SqlLanguage,
    config: SqlSchemaConfig<'_, Arc<PickedCompletion>, N>,
    units: fn(&N) -> Vec<u16>,
) -> CompletionSource {
    source(
        config,
        units,
        language.unit_spec().identifier_quotes.first().copied(),
        language.case_insensitive_identifiers(),
        |item| item,
    )
}

/// Compile an in-memory schema completion source.
/// Generated quotes use the configured dialect's first delimiter unit.
/// Schema keys and explicit items use Rust strings. Queries and aliases use
/// exact UTF-16 units, including positions inside surrogate pairs.
/// Resolve the published tree by node name, regardless of its language facet.
/// At a valid position without an identifier or qualifier, only explicit
/// queries return the root options. Without a schema, all queries decline.
pub fn schema_completion_source_utf16(config: SqlSchemaConfig<'_>) -> CompletionSource {
    let dialect = config.dialect;
    source(
        config,
        units,
        dialect.identifier_quotes.encode_utf16().next(),
        dialect.case_insensitive_identifiers,
        convert,
    )
}

/// Use native exact-unit completion objects, including function-valued apply actions.
/// Unquoted queries retain their allocation. Quoted queries copy the option and
/// remove its apply action, as in the stock schema source.
pub fn schema_completion_source_items_utf16(
    config: SqlSchemaConfig<'_, Arc<PickedCompletion>>,
) -> CompletionSource {
    source(
        config,
        units,
        config.dialect.identifier_quotes.encode_utf16().next(),
        config.dialect.case_insensitive_identifiers,
        |item| item,
    )
}

/// Register schema completion on this language's positional data facet.
/// The language overrides the config's dialect. A config without a schema
/// installs nothing. Install the parser, keyword source (if wanted), and
/// completion lifecycle separately. Registrations follow data precedence.
pub fn schema_completion_support_utf16(
    language: &SqlLanguage,
    config: SqlSchemaConfig<'_>,
) -> Extension {
    if config.schema.is_none() {
        return Extension::default();
    }
    let source = source(
        config,
        units,
        language.0.config.identifier_quotes.first().copied(),
        language.case_insensitive_identifiers(),
        convert,
    );
    language
        .utf16_data_facet()
        .of_utf16(LanguageData::default().with("autocomplete", source))
}

fn source<I: Clone, N: ?Sized + ToOwned>(
    config: SqlSchemaConfig<'_, I, N>,
    name_units: fn(&N) -> Vec<u16>,
    quote: Option<u16>,
    ignore_case: bool,
    explicit: impl Fn(I) -> Arc<PickedCompletion>,
) -> CompletionSource {
    let quote = quote.unwrap_or(b'"' as u16);
    let schema = compile_schema(
        config,
        name_units,
        |o: &Arc<PickedCompletion>| o.label.clone(),
        |item| match item {
            SchemaItem::Name(label, kind) => {
                let mut item = named(label, kind);
                if needs_quotes(&item.label, ignore_case) {
                    item.insert = Some(quoted(quote, closing_quote(quote), &item.label));
                }
                Arc::new(item)
            }
            SchemaItem::Explicit(item) => explicit(*item),
        },
    );
    Arc::new(move |state, position, explicit| {
        if !schema.is_enabled() || position > state.text().len() {
            return Ok(None);
        }
        let context = super::with_unit_root(state, position, |root| {
            UnitContext::at(state.text(), root, position)
        })?
        .unwrap_or_else(|| Some(UnitContext::root(position)));
        let Some(context) = context.filter(|context| explicit || !context.empty) else {
            return Ok(None);
        };
        complete(&schema, context, state, position)
    })
}

fn complete(
    schema: &Schema<Options>,
    context: UnitContext,
    state: &EditorState,
    position: usize,
) -> Result<Option<CompletionSourceResult>, EditError> {
    let mut parents = context.parents.as_slice();
    if let [parent] = parents
        && let Some((_, path)) = context.aliases.iter().find(|(name, _)| name == parent)
    {
        parents = path;
    }
    let Some((options, at_root)) = schema.options_for(parents) else {
        return Ok(None);
    };
    let aliases = if at_root { context.aliases } else { Vec::new() };
    let delimiters = context.quoted.map(|open| (open, closing_quote(open)));
    let options = if aliases.is_empty() && delimiters.is_none() {
        options.clone()
    } else {
        options
            .iter()
            .cloned()
            .chain(
                aliases
                    .into_iter()
                    .map(|(name, _)| Arc::new(named(name, "constant"))),
            )
            .map(|item| {
                let Some((open, close)) = delimiters else {
                    return item;
                };
                let mut item = (*item).clone();
                if item.label.first() != Some(&open) {
                    item.label = quoted(open, close, &item.label);
                }
                item.insert = None;
                item.apply = None;
                item.snippet = None;
                Arc::new(item)
            })
            .collect()
    };
    // Unlike syntax reads, the closing-quote check uses the editor separator.
    let to = match delimiters {
        Some((_, close))
            if position < state.text().len()
                && state.slice_doc(position..position + 1)? == [close] =>
        {
            Some(position + 1)
        }
        _ => None,
    };
    Ok(Some(CompletionSourceResult {
        from: context.from,
        to,
        options,
        filter: true,
        commit_characters: Vec::new(),
        valid_for: Some(Arc::new(move |text, _, _| {
            if delimiters.is_some() {
                quoted_span(text)
            } else {
                text.iter().copied().all(super::word)
            }
        })),
    }))
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn named(label: Vec<u16>, kind: &str) -> PickedCompletion {
    PickedCompletion {
        label,
        display_label: None,
        sort_text: None,
        detail: None,
        kind: Some(units(kind)),
        info: None,
        info_markdown: false,
        insert: None,
        apply: None,
        snippet: None,
        commit_characters: None,
        boost: None,
        section: None,
    }
}

fn convert(item: crate::autocomplete::session::CompletionItem) -> Arc<PickedCompletion> {
    Arc::new(PickedCompletion {
        label: units(&item.label),
        display_label: item.display_label.as_deref().map(units),
        sort_text: item.sort_text.as_deref().map(units),
        detail: item.detail.as_deref().map(units),
        kind: item.kind.as_deref().map(units),
        info: item.info.as_deref().map(units),
        info_markdown: false,
        insert: item.insert.as_deref().map(units),
        apply: None,
        snippet: None,
        commit_characters: item.commit_characters.map(|keys| {
            keys.into_iter()
                .map(|key| key.encode_utf16(&mut [0; 2]).to_vec())
                .collect()
        }),
        boost: (item.boost != 0).then_some(item.boost),
        section: item.section.map(|(name, rank)| (units(&name), rank)),
    })
}

fn closing_quote(open: u16) -> u16 {
    if open == b'[' as u16 {
        b']' as u16
    } else {
        open
    }
}

fn quoted(open: u16, close: u16, label: &[u16]) -> Vec<u16> {
    let mut text = Vec::with_capacity(label.len() + 2);
    text.push(open);
    text.extend_from_slice(label);
    text.push(close);
    text
}
