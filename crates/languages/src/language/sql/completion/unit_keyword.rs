use std::sync::Arc;

use codemirror_autocomplete::autocomplete::utf16::{
    Completion, CompletionSource, ListSource, PickedCompletion,
};

use crate::{
    Assoc, LanguageData,
    language::{
        lezer::UnitNode, unit_language,
        yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16,
    },
    utf16::Extension,
};

use super::super::SqlLanguage;

/// Build a lossless SQL keyword source using the dialect's word table.
/// Default options have a boost of -1. Inspect current syntax, not a new parse.
pub fn keyword_completion_source_utf16(
    language: &SqlLanguage,
    upper_case: bool,
) -> CompletionSource {
    keyword_completion_source_with_utf16(language, upper_case, |label, kind| {
        let label: Vec<_> = label.encode_utf16().collect();
        let kind: Vec<_> = kind.encode_utf16().collect();
        PickedCompletion::from(&Completion {
            kind: Some(&kind),
            boost: Some(-1),
            ..Completion::new(&label)
        })
    })
}

/// Build one option for each word, in dialect order. Uppercase the word
/// before the callback when requested. The returned unit labels determine
/// prefix matching and validity.
pub fn keyword_completion_source_with_utf16(
    language: &SqlLanguage,
    upper_case: bool,
    mut build: impl FnMut(&str, &str) -> PickedCompletion,
) -> CompletionSource {
    let options = language
        .words()
        .iter()
        .map(|entry| {
            let label = if upper_case {
                &entry.label.to_uppercase()
            } else {
                &entry.label
            };
            Arc::new(build(label, entry.completion_type()))
        })
        .collect();
    let source = ListSource::new(options).into_source();
    Arc::new(move |state, pos, explicit| {
        let blocked = if let Some(syntax) = unit_language::syntax(state)? {
            excludes(syntax.unit_root(), pos)
        } else if let Some(wrapper) = yaml_frontmatter_syntax_utf16(state)? {
            excludes(UnitNode::frontmatter(&wrapper), pos)
        } else {
            false
        };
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
