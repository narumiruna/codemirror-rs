use std::sync::LazyLock;

use crate::{
    EditorState, Extension,
    autocomplete::session::SourceResult,
    language::{
        LanguageData,
        go::{GoDocument, go_local_completion, go_snippet_completion, stock_data_facet},
        lezer::LrPublication,
    },
};

use super::{NativeSyntax, attached_language_snapshot, go_language};

/// A callable Go `autocomplete` value. Positions are original UTF-8 bytes.
pub type GoCompletionSource = fn(&EditorState, usize, bool) -> Option<SourceResult>;

/// Install the singleton Go parser and metadata without completion sources.
/// The active snapshot follows accepted edits. This does not install keys,
/// matching, automatic closing, or reindentation on input.
pub fn go_language_extension() -> Extension {
    go_language().extension()
}

/// Install the Go parser with its default snippet, keyword, and local-name
/// completion sources, in that order. Each call registers its own pair of
/// sources. It does not install a completion UI.
pub fn go_extension() -> Extension {
    Extension::group([go_language_extension(), completion_extension()])
}

pub(super) fn stock_extension() -> Extension {
    static BUNDLE: LazyLock<Extension> =
        LazyLock::new(|| Extension::group([go_language_extension(), go_support_extension()]));
    BUNDLE.clone()
}

pub(super) fn go_support_extension() -> Extension {
    static SUPPORT: LazyLock<Extension> = LazyLock::new(completion_extension);
    SUPPORT.clone()
}

fn completion_extension() -> Extension {
    let fixed: GoCompletionSource =
        |state, at, explicit| complete(state, at, explicit, go_snippet_completion);
    let local: GoCompletionSource =
        |state, at, explicit| complete(state, at, explicit, go_local_completion);
    let register =
        |source| stock_data_facet().of(LanguageData::default().with("autocomplete", source));
    Extension::group([register(fixed), register(local)])
}

fn complete(
    state: &EditorState,
    at: usize,
    explicit: bool,
    source: fn(&GoDocument, usize, bool) -> Option<SourceResult>,
) -> Option<SourceResult> {
    if let Some((doc, _)) = LrPublication::go_document(state) {
        return source(doc, at, explicit);
    }
    let doc = attached_language_snapshot(state)?;
    let NativeSyntax::Go(doc) = doc.syntax() else {
        return None;
    };
    source(doc, at, explicit)
}
