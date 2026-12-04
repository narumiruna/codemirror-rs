use std::sync::{Arc, LazyLock, OnceLock};

use crate::{
    Assoc, EditorState, Extension, Transaction,
    autocomplete::session::SourceResult,
    commands::CommentTokens,
    language::{
        LanguageData,
        html::HtmlEmbeddedDocument,
        javascript::{self, JavascriptDocument, JavascriptOptions},
        python::{self, PythonDocument},
    },
    view::input::input_completion_handler,
};

use super::{
    LrDataFacet, NativeLanguage, NativeSyntax, SupportedDocument, attached_language_snapshot,
    metadata,
    route::{self, HtmlDataSite},
};

/// A callable Python or JavaScript-family `autocomplete` value.
/// Positions are original UTF-8 bytes in the supplied state.
pub type ScriptCompletionSource =
    Arc<dyn Fn(&EditorState, usize, bool) -> Option<SourceResult> + Send + Sync>;

pub(super) static PYTHON_DATA: LazyLock<LrDataFacet> =
    LazyLock::new(|| LrDataFacet::new(Some(metadata(NativeLanguage::Python))));
// Both dialects use the same language data, but install distinct fixed lists.
pub(super) static JAVASCRIPT_DATA: LazyLock<LrDataFacet> = LazyLock::new(|| {
    LrDataFacet::new(Some(metadata(NativeLanguage::Javascript(
        JavascriptOptions::default(),
    ))))
});

pub(super) fn configured_data(
    state: &EditorState,
    document: &SupportedDocument,
    position: usize,
    side: Assoc,
) -> Vec<Arc<LanguageData>> {
    let Some(site) = document.site(position, side) else {
        return Vec::new();
    };
    match site.language {
        NativeLanguage::Python => PYTHON_DATA.read(state),
        NativeLanguage::Javascript(_) => {
            let mut rows = javascript_data(state);
            if route::in_jsx(&site) {
                rows.insert(0, jsx_comment_data());
            }
            rows
        }
        _ => document.data_at(position, side),
    }
}

pub(super) fn jsx_comment_data() -> Arc<LanguageData> {
    static JSX: LazyLock<Arc<LanguageData>> = LazyLock::new(|| {
        Arc::new(LanguageData::default().with(
            "commentTokens",
            CommentTokens {
                line: None,
                block: Some(javascript::JSX_BLOCK_COMMENT),
            },
        ))
    });
    Arc::clone(&JSX)
}

pub(super) fn javascript_data(state: &EditorState) -> Vec<Arc<LanguageData>> {
    JAVASCRIPT_DATA.read(state)
}

pub(super) fn python_extension() -> Extension {
    static BUNDLE: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([python_language_extension(), python_support_extension()])
    });
    BUNDLE.clone()
}

pub(super) fn python_language_extension() -> Extension {
    static LANGUAGE: LazyLock<Extension> =
        LazyLock::new(|| NativeLanguage::Python.support().tracked_syntax_extension());
    LANGUAGE.clone()
}

pub(super) fn python_support_extension() -> Extension {
    static SUPPORT: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group(source_inputs(
            &PYTHON_DATA,
            [
                Arc::new(|state, at, explicit| {
                    complete_python(state, at, explicit, python::local_completion_source)
                }),
                Arc::new(|state, at, explicit| {
                    complete_python(state, at, explicit, python::global_completion_source)
                }),
            ],
        ))
    });
    SUPPORT.clone()
}

pub(super) fn javascript_extension(language: NativeLanguage) -> Extension {
    static BUNDLES: [OnceLock<Extension>; 4] = [const { OnceLock::new() }; 4];
    let (_, index) = javascript_variant(language);
    BUNDLES[index]
        .get_or_init(|| {
            Extension::group([
                javascript_language_extension(language),
                javascript_support_extension(language),
            ])
        })
        .clone()
}

pub(super) fn javascript_language_extension(language: NativeLanguage) -> Extension {
    static LANGUAGES: [OnceLock<Extension>; 4] = [const { OnceLock::new() }; 4];
    let (_, index) = javascript_variant(language);
    LANGUAGES[index]
        .get_or_init(|| language.support().tracked_syntax_extension())
        .clone()
}

pub(super) fn javascript_support_extension(language: NativeLanguage) -> Extension {
    static SUPPORTS: [OnceLock<Extension>; 4] = [const { OnceLock::new() }; 4];
    let (options, index) = javascript_variant(language);
    SUPPORTS[index]
        .get_or_init(|| {
            let completion = javascript_support(options.typescript);
            if options.jsx {
                Extension::group([completion, jsx_input_handler()])
            } else {
                completion
            }
        })
        .clone()
}

fn javascript_variant(language: NativeLanguage) -> (JavascriptOptions, usize) {
    let NativeLanguage::Javascript(options) = language else {
        unreachable!("stock JavaScript-family catalog bundle");
    };
    let index = usize::from(options.typescript) + 2 * usize::from(options.jsx);
    (options, index)
}

// Each call owns a fixed list input and a local input with a shared callable.
// HTML factories use fresh inputs instead of the stock JavaScript ones.
pub(super) fn javascript_support(typescript: bool) -> Extension {
    let fixed: ScriptCompletionSource = Arc::new(move |state, at, explicit| {
        complete_javascript(state, at, |doc, at| {
            javascript::javascript_completion_source(doc, at, explicit, typescript)
        })
    });
    static LOCAL: LazyLock<ScriptCompletionSource> = LazyLock::new(|| {
        Arc::new(|state, at, explicit| {
            complete_javascript(state, at, |doc, at| {
                javascript::local_completion_source(doc, at, explicit)
            })
        })
    });
    Extension::group(source_inputs(&JAVASCRIPT_DATA, [fixed, Arc::clone(&LOCAL)]))
}

static EMPTY_JS: LazyLock<JavascriptDocument> =
    LazyLock::new(|| JavascriptDocument::parse(crate::Text::new("")));

fn jsx_input_handler() -> Extension {
    static CLOSE_TAGS: LazyLock<Extension> = LazyLock::new(|| {
        input_completion_handler(|input, default| {
            let start = input.state();
            let at = input.range();
            let typed = input.text();
            if start.read_only() || !at.is_empty() || !matches!(typed, ">" | "/") {
                return Ok(None);
            }
            if !matches!(
                attached_language_snapshot(start)
                    .and_then(|doc| doc.language_at(at.start, Assoc::Before)),
                Some(NativeLanguage::Javascript(_))
            ) {
                return Ok(None);
            }
            let state = &default()?.state;
            let Some(snapshot) = attached_language_snapshot(state) else {
                return Ok(None);
            };
            let NativeSyntax::Javascript(doc) = snapshot.syntax() else {
                return Ok(None);
            };
            Ok(javascript::close_tags_after(state, doc, 0, typed, true)?
                .map(Transaction::with_scroll_into_view))
        })
    });
    CLOSE_TAGS.clone()
}

fn source_inputs(data: &LrDataFacet, sources: [ScriptCompletionSource; 2]) -> [Extension; 2] {
    sources.map(|source| data.of(LanguageData::default().with("autocomplete", source)))
}

fn complete_python(
    state: &EditorState,
    at: usize,
    explicit: bool,
    source: fn(&PythonDocument, usize, bool) -> Option<SourceResult>,
) -> Option<SourceResult> {
    let doc = attached_language_snapshot(state)?;
    let NativeSyntax::Python(doc) = doc.syntax() else {
        return None;
    };
    source(doc, at, explicit)
}

fn complete_javascript(
    state: &EditorState,
    at: usize,
    source: impl FnOnce(&JavascriptDocument, usize) -> Option<SourceResult>,
) -> Option<SourceResult> {
    let active = attached_language_snapshot(state)?;
    let syntax = active.syntax();
    if let NativeSyntax::Javascript(doc) = syntax {
        return source(doc, at);
    }
    let script = |side| match route::html_data_site(&active, at, side)? {
        HtmlDataSite::Script(doc, query) => Some((doc, query)),
        HtmlDataSite::Mount(mount, query) => match mount.document() {
            HtmlEmbeddedDocument::Javascript(doc) => Some((doc, query)),
            _ => None,
        },
        _ => None,
    };
    let (doc, query) = script(Assoc::Before).or_else(|| {
        // The template data query can enter an unbracketed child from the
        // right. Its callable still uses a left-biased completion context.
        if !matches!(syntax, NativeSyntax::Vue(_) | NativeSyntax::Angular(_)) {
            return None;
        }
        script(Assoc::After).filter(|(_, query)| query.at == 0)
    })?;
    let doc = if query.at == 0 { &EMPTY_JS } else { doc };
    let result = source(doc, query.at)?;
    active.project_completion(&query, result)
}
