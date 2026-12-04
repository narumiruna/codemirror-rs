//! Stock Sass and SCSS completion for the lossless editor.

use std::sync::LazyLock;

use crate::{
    LanguageData,
    autocomplete::utf16::CompletionSource,
    language::css::utf16::{VariableSyntax, stylesheet_completion_source},
    utf16::Extension,
};

use super::super::{SassDialect, sass_language};

/// Install stock syntax for this dialect and the shared Sass completion datum.
/// Use [`super::super::SassLanguage::utf16_extension`] for syntax alone. This
/// does not install a completion session, input handlers, or a viewport worker.
pub fn sass_extension(dialect: SassDialect) -> Extension {
    Extension::group([
        sass_language(dialect).utf16_extension(),
        sass_completion_support(),
    ])
}

/// Register the stock completion datum on the shared Sass and SCSS data facet
/// without installing a parser. This also works for preloaded Markdown code
/// blocks; the effective root data facet controls where the source is registered.
pub fn sass_completion_support() -> Extension {
    sass_language(SassDialect::Scss)
        .utf16_data(LanguageData::default().with("autocomplete", sass_completion_source().clone()))
}

/// Get the shared stock callback. It applies the Sass variable predicate to
/// the current stylesheet tree, including preloaded Markdown code overlays.
/// It resolves on the preceding side of a UTF-16 position and does not parse,
/// rank, or filter. Results on malformed input may differ from Lezer's recovery.
pub fn sass_completion_source() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> =
        LazyLock::new(|| stylesheet_completion_source(VariableSyntax::Sass));
    &SOURCE
}
