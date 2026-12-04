use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditError, LanguageData,
    autocomplete::utf16::{CompletionSource, CompletionSourceResult},
    language::html::utf16::stock_tag_options_utf16,
    utf16::{EditorState, Extension, language_data_provider},
};

use super::super::{
    MarkdownNodeKind::*, MarkdownUnitSyntax, markdown_syntax_utf16, unit_install::syntax_in_context,
};

/// Query stock HTML opening tags in the accepted CommonMark prose tree.
/// Positions and the 25-unit prefix window use exact UTF-16 coordinates.
/// Code, links, images, and projected HTML regions do not use this source.
/// It does not parse markup or start a completion session.
pub fn markdown_completion_source_utf16() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(|| Arc::new(complete));
    &SOURCE
}

/// Register the prose source for the active CommonMark attachment without
/// adding syntax or completing inside projected HTML mounts.
pub fn markdown_completion_support_utf16() -> Extension {
    static SUPPORT: LazyLock<Extension> = LazyLock::new(|| {
        let data = Arc::new(
            LanguageData::default()
                .with("autocomplete", markdown_completion_source_utf16().clone()),
        );
        language_data_provider(move |state, at, side| {
            let syntax = syntax_in_context(state).expect("resolved CommonMark unit syntax");
            if syntax.as_deref().is_some_and(|syntax| {
                !in_html(syntax, at, side) && syntax.code_overlay_at(at, side).is_none()
            }) {
                vec![data.clone()]
            } else {
                Vec::new()
            }
        })
    });
    SUPPORT.clone()
}

fn complete(
    state: &EditorState,
    pos: usize,
    _explicit: bool,
) -> Result<Option<CompletionSourceResult>, EditError> {
    let Some(syntax) = markdown_syntax_utf16(state)? else {
        return Ok(None);
    };
    if pos > state.text().len() || in_html(&syntax, pos, Assoc::Before) {
        return Ok(None);
    }
    let prefix = state.slice_doc(pos.saturating_sub(25)..pos)?;
    let Some(start) = prefix.iter().rposition(|&unit| !tag_character(unit)) else {
        return Ok(None);
    };
    if prefix[start] != u16::from(b'<') {
        return Ok(None);
    }
    let Some(from) = pos.checked_sub(prefix.len() - start) else {
        return Ok(None);
    };
    if syntax.path(pos, Assoc::Before).any(|kind| {
        matches!(
            kind,
            CodeBlock | FencedCode | ProcessingInstructionBlock | CommentBlock | Link | Image
        )
    }) {
        return Ok(None);
    }
    Ok(Some(CompletionSourceResult {
        from,
        to: Some(pos),
        options: stock_tag_options_utf16().clone(),
        filter: true,
        commit_characters: Vec::new(),
        valid_for: Some(Arc::new(
            |text: &[u16], _: Range<usize>, _: &EditorState| {
                text.strip_prefix(&[u16::from(b'<')])
                    .is_some_and(|tail| tail.iter().all(|&unit| tag_character(unit)))
            },
        )),
    }))
}

fn in_html(syntax: &MarkdownUnitSyntax, position: usize, side: Assoc) -> bool {
    matches!(syntax.html_overlay_at(position, side), Ok(Some(_)))
}

fn tag_character(unit: u16) -> bool {
    matches!(unit, 0x2d..=0x2e | 0x30..=0x3a | 0x41..=0x5a | 0x5f | 0x61..=0x7a | 0xb7..=0xffff)
}
