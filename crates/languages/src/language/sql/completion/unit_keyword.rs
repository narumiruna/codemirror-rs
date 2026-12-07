use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionSource, ListSource, PickedCompletion,
};

use crate::{Assoc, LanguageData, language::lezer::UnitNode, utf16::Extension};

use super::super::SqlLanguage;

/// Build a lossless SQL keyword source using the dialect's word table.
/// Default options have a boost of -1. Inspect current syntax, not a new parse.
pub fn keyword_completion_source_utf16(
    language: &SqlLanguage,
    upper_case: bool,
) -> CompletionSource {
    keyword_completion_source_units_with(language, upper_case, |label, kind| {
        let kind: Vec<_> = kind.encode_utf16().collect();
        Arc::new(PickedCompletion::from(&Completion {
            kind: Some(&kind),
            boost: Some(-1),
            ..Completion::new(label)
        }))
    })
}

/// Scalar builder for representable word tables. Use the unit builder when
/// labels may contain isolated surrogate units.
pub fn keyword_completion_source_with_utf16(
    language: &SqlLanguage,
    upper_case: bool,
    build: impl FnMut(&str, &str) -> PickedCompletion,
) -> CompletionSource {
    try_keyword_completion_source_with_utf16(language, upper_case, build)
        .expect("non-scalar labels: use keyword_completion_source_units_with")
}

/// Reject non-scalar labels before running any scalar callback.
pub fn try_keyword_completion_source_with_utf16(
    language: &SqlLanguage,
    upper_case: bool,
    mut build: impl FnMut(&str, &str) -> PickedCompletion,
) -> Option<CompletionSource> {
    let options = language
        .try_words()?
        .iter()
        .map(|w| {
            let label = if upper_case {
                &w.label.to_uppercase()
            } else {
                &w.label
            };
            Arc::new(build(label, w.completion_type()))
        })
        .collect();
    Some(list_source(options))
}

/// Build once per word. Retain the returned allocation, even when different
/// words return the same option. Uppercasing preserves unpaired surrogates.
pub fn keyword_completion_source_units_with(
    language: &SqlLanguage,
    upper_case: bool,
    mut build: impl FnMut(&[u16], &str) -> Arc<PickedCompletion>,
) -> CompletionSource {
    let options = language
        .unit_words()
        .iter()
        .map(|w| {
            if !upper_case {
                return build(&w.label, w.completion_type());
            }
            let mut upper = Vec::new();
            for c in char::decode_utf16(w.label.iter().copied()) {
                match c {
                    Ok(c) => {
                        for u in c.to_uppercase() {
                            upper.extend_from_slice(u.encode_utf16(&mut [0; 2]));
                        }
                    }
                    Err(s) => upper.push(s.unpaired_surrogate()),
                }
            }
            build(&upper, w.completion_type())
        })
        .collect();
    list_source(options)
}

fn list_source(options: Vec<Arc<PickedCompletion>>) -> CompletionSource {
    let source = ListSource::new(options).into_source();
    Arc::new(move |state, pos, explicit| {
        let blocked =
            super::with_unit_root(state, pos, |root| excludes(root, pos))?.unwrap_or(false);
        if blocked {
            Ok(None)
        } else {
            source(state, pos, explicit)
        }
    })
}

/// Register the stock keyword source on this dialect's data facet. Install
/// the parser and completion lifecycle separately. This does not add a schema.
pub fn keyword_completion_support_utf16(language: &SqlLanguage, upper_case: bool) -> Extension {
    language
        .utf16_data_facet()
        .of_utf16(LanguageData::default().with(
            "autocomplete",
            keyword_completion_source_utf16(language, upper_case),
        ))
}

fn excludes(mut node: UnitNode<'_>, position: usize) -> bool {
    let mut blocked = false;
    loop {
        if node.syntax().node_type().is_some_and(|kind| kind.is_top()) {
            // The pinned ancestor test stops at the innermost grammar root.
            blocked = false;
        }
        blocked |= matches!(
            node.syntax().name(),
            "QuotedIdentifier" | "String" | "LineComment" | "BlockComment" | "."
        );
        let Some(child) = node.enter(position, Some(Assoc::Before)) else {
            return blocked;
        };
        node = child;
    }
}
