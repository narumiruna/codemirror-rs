//! Stock Less completion for the lossless editor.

use std::sync::LazyLock;

use crate::{
    LanguageData,
    autocomplete::utf16::CompletionSource,
    language::css::utf16::{VariableSyntax, stylesheet_completion_source},
    utf16::Extension,
};

use super::super::less_language;

/// Install stock Less syntax and its completion datum. Use
/// [`super::super::LessLanguage::utf16_extension`] for syntax alone. This does
/// not install a completion session, input handlers, or a viewport worker.
pub fn less_extension() -> Extension {
    Extension::group([less_language().utf16_extension(), less_completion_support()])
}

/// Register the stock completion datum on the Less data facet without
/// installing a parser. Works with synchronous and viewport Less and with
/// preloaded Markdown code blocks. The effective root data facet controls
/// where the source is registered.
pub fn less_completion_support() -> Extension {
    less_language()
        .utf16_data(LanguageData::default().with("autocomplete", less_completion_source().clone()))
}

/// Get the shared stock callback. It applies the Less variable predicate to
/// the current stylesheet tree, including preloaded Markdown code overlays.
/// It resolves on the preceding side of a UTF-16 position and does not parse,
/// rank, or filter. Results on malformed input may differ from Lezer's recovery.
pub fn less_completion_source() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> =
        LazyLock::new(|| stylesheet_completion_source(VariableSyntax::Less));
    &SOURCE
}
