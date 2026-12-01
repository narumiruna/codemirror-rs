use std::{ops::Range, sync::LazyLock};

use crate::{
    EditorState, Extension, LINE_SEPARATOR,
    language::{
        fold::{AttachedFold, syntax_fold_attachment, syntax_fold_default, syntax_fold_in_state},
        lezer::{LrPublication, viewport_fold},
        markdown::markdown_snapshot,
        wast::WastPublication,
    },
    language_data::{NativeSyntax, attached_language_snapshot, fold_catalog_markdown_html},
};

pub(crate) fn attached_fold_extension() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| {
        syntax_fold_attachment(|state, start, end| {
            let Some(snapshot) = attached_language_snapshot(state) else {
                if let Some(wast) = state.publication::<WastPublication>() {
                    return wast
                        .foldable(state, start..end)
                        .map_or(AttachedFold::NoFold, AttachedFold::Fold);
                }
                let Some((syntax, output)) = LrPublication::editor_syntax(state) else {
                    return AttachedFold::Defer;
                };
                return viewport_fold(state, syntax, output, start..end)
                    .map_or(AttachedFold::NoFold, AttachedFold::Fold);
            };
            let range = match snapshot.syntax() {
                NativeSyntax::Markdown(host) => host
                    .foldable(start, end)
                    .or_else(|| fold_catalog_markdown_html(state, &snapshot, start, end)),
                syntax => fold_native(state, syntax, start..end),
            };
            range.map_or(AttachedFold::NoFold, AttachedFold::Fold)
        })
    });
    EXTENSION.clone()
}

pub(crate) fn markdown_fold_extension() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| {
        syntax_fold_default(|state, start, end| {
            let snapshot = markdown_snapshot(state)?;
            snapshot.markdown_code_fold(state, start, end).or_else(|| {
                let NativeSyntax::Markdown(doc) = snapshot.syntax() else {
                    return None;
                };
                doc.foldable(start, end)
                    .or_else(|| snapshot.markdown_html_fold(start, end))
            })
        })
    });
    EXTENSION.clone()
}

// The host checks that explicit syntax matches the editor text. If it is
// current, its no-fold result takes precedence over installed syntax, too.
pub fn syntax_fallback(
    explicit: Option<&NativeSyntax>,
) -> impl Fn(&EditorState, usize, usize) -> Option<Range<usize>> + '_ {
    move |state, start, end| match explicit {
        Some(syntax) => fold_native(state, syntax, start..end),
        None => syntax_fold_in_state(state, start, end),
    }
}

fn fold_native(
    state: &EditorState,
    syntax: &NativeSyntax,
    line: Range<usize>,
) -> Option<Range<usize>> {
    if let NativeSyntax::Cpp(doc) = syntax {
        doc.foldable_in_state(state, line)
    } else if let NativeSyntax::Sql(doc) = syntax {
        let context = state.context();
        let separator = context.facet(&LINE_SEPARATOR).ok()?;
        doc.foldable_with_line_policy(
            line.start,
            line.end,
            separator.as_deref().is_none_or(str::is_empty),
        )
    } else if syntax.has_configured_folds() {
        syntax.foldable_in_scope(state, 0..state.text().len(), line)
    } else {
        syntax.foldable(line.start, line.end)
    }
}
