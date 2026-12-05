use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditorState, Extension, Precedence, Transaction,
    autocomplete::session::SourceResult,
    commands::CommandResult,
    language::{
        IndentContext, IndentOptions, LanguageData,
        fold::fold_service,
        html::indentation_with_source,
        line_projection::splits_crlf,
        markdown::{
            MarkdownMarkupCommand, MarkdownSourceMap, markdown_completion_source, markdown_keymap,
            markdown_snapshot, paste_url_as_link, plan_markdown_markup,
        },
    },
    view::{clipboard_paste_handler, keymap::keymap_input},
};

use super::{
    LrDataFacet, NativeLanguage, NativeSyntax, ScriptCompletionSource, SupportedDocument,
    attached_language_snapshot, html_install, metadata,
    route::{self, HtmlDataSite},
};

pub(super) static DATA: LazyLock<LrDataFacet> =
    LazyLock::new(|| LrDataFacet::new(Some(metadata(NativeLanguage::Markdown))));

pub(super) fn extension() -> Extension {
    static BUNDLE: LazyLock<Extension> =
        LazyLock::new(|| Extension::group([language_extension(), support()]));
    BUNDLE.clone()
}

/// Install the catalog's CommonMark parser with HTML mounts and no fence resolver.
/// Block folds and mounted HTML folds and indentation come from this syntax.
pub(super) fn language_extension() -> Extension {
    static LANGUAGE: LazyLock<Extension> = LazyLock::new(|| {
        NativeLanguage::Markdown
            .support()
            .tracked_syntax_extension()
    });
    LANGUAGE.clone()
}

/// Install heading folds and the other stock Markdown and HTML support, without a parser.
pub(super) fn support() -> Extension {
    static SUPPORT: LazyLock<Extension> = LazyLock::new(|| {
        let tags: ScriptCompletionSource = Arc::new(complete_tag);
        Extension::group([
            html_install::support(),
            fold_service(|state, start, end| {
                let active = attached_language_snapshot(state)?;
                let NativeSyntax::Markdown(host) = active.syntax() else {
                    return None;
                };
                host.heading_fold(start, end)
            }),
            clipboard_paste_handler(plan_paste),
            keymap_input(Vec::from(markdown_keymap())).with_precedence(Precedence::High),
            DATA.of(LanguageData::default().with("autocomplete", tags)),
        ])
    });
    SUPPORT.clone()
}

fn complete_tag(state: &EditorState, at: usize, explicit: bool) -> Option<SourceResult> {
    let active = attached_language_snapshot(state)?;
    let NativeSyntax::Markdown(doc) = active.syntax() else {
        return None;
    };
    if !matches!(
        route::html_data_site(&active, at, Assoc::Before),
        Some(HtmlDataSite::MarkdownRoot)
    ) {
        return None;
    }
    markdown_completion_source(doc, at, explicit)
}

impl SupportedDocument {
    pub(crate) fn markdown_html_fold(&self, start: usize, end: usize) -> Option<Range<usize>> {
        let map = route::markdown_html_projection(self, end, Assoc::Before)?;
        let range = map
            .document
            .foldable(map.project_boundary(start), map.project_boundary(end))?;
        // A closing tag at a join starts after the skipped markup, not at
        // the end of the preceding segment. At EOF, use the final segment.
        let next = map.source(range.end..range.end);
        let mut fold = map.selection_bounds(range)?;
        if let Some(next) = next {
            fold.end = next.start;
        }
        (start <= fold.start && fold.start <= end && end < fold.end).then_some(fold)
    }

    pub(super) fn nested_markdown_html_indentation(
        &self,
        lines: &IndentContext<'_>,
        outer: MarkdownSourceMap<'_>,
    ) -> Option<usize> {
        let inner_at = |at, side| {
            let (segment, local) = outer.segment_at(at, side)?;
            Some(local + (at - segment.start))
        };
        let at = inner_at(lines.position(), Assoc::Before)?;
        let html = route::markdown_html_projection(self, at, Assoc::Before)?;
        let (_, local) = html.at(at, Assoc::Before)?;
        let to_source =
            |pos, side| Some(outer.source_offset_with_side(html.source_boundary(pos, side), side));
        let indent = |pos| lines.line_indent(to_source(pos, Assoc::After)?, Assoc::After);
        let options = lines.options();
        let simulate_break = options.simulate_break.and_then(|point| {
            let at = inner_at(point, Assoc::Before).or_else(|| inner_at(point, Assoc::After))?;
            html.at(at, Assoc::Before)
                .or_else(|| html.at(at, Assoc::After))
                .map(|(_, pos)| pos)
        });
        let projected = IndentContext::new(
            html.document.text(),
            local,
            lines.settings(),
            IndentOptions {
                override_indentation: Some(&indent),
                simulate_break,
                simulate_double_break: options.simulate_double_break,
            },
        )?;
        indentation_with_source(html.document, &projected, lines, to_source).flatten()
    }

    pub(crate) fn markdown_html_indentation(&self, lines: &IndentContext<'_>) -> Option<usize> {
        let at = lines.position();
        let map = route::markdown_html_projection(self, at, Assoc::Before)?;
        let (_, local) = map.at(at, Assoc::Before)?;
        let options = lines.options();
        if options.override_indentation.is_none() && options.simulate_break.is_none() {
            return map.document.indentation(local, lines.settings(), options);
        }
        let projected = map.source(0..map.document.text().len()).filter(|range| {
            lines
                .text()
                .line_at(range.start)
                .is_some_and(|line| line.range.start == range.start)
                && matches!(
                    route::html_data_site(self, at, Assoc::Before),
                    Some(HtmlDataSite::Host { .. })
                )
        });
        let lookup = |line| {
            let origin = projected.as_ref()?.start;
            options
                .override_indentation
                .and_then(|get| get(origin + line))
        };
        let simulate_break = if let Some(point) = options.simulate_break {
            let range = projected.as_ref()?;
            if !range.contains(&point) || splits_crlf(lines.text().as_str(), point) {
                return None;
            }
            Some(point - range.start)
        } else {
            None
        };
        let local_options = IndentOptions {
            override_indentation: options
                .override_indentation
                .map(|_| &lookup as &dyn Fn(usize) -> Option<usize>),
            simulate_break,
            simulate_double_break: options.simulate_double_break,
        };
        map.document
            .indentation(local, lines.settings(), local_options)
    }
}

pub fn plan_markup(state: &EditorState, command: MarkdownMarkupCommand) -> CommandResult {
    // The host uses the same binding for explicit and catalog installations.
    if markdown_snapshot(state).is_some() {
        return plan_markdown_markup(state, command);
    }
    if state.read_only() {
        return Ok(None);
    }
    let Some(active) = attached_language_snapshot(state) else {
        return Ok(None);
    };
    let NativeSyntax::Markdown(doc) = active.syntax() else {
        return Ok(None);
    };
    if state.selection().ranges().iter().any(|range| {
        let at = range.range().start;
        let markdown = |side| {
            matches!(
                route::html_data_site(&active, at, side),
                Some(HtmlDataSite::MarkdownRoot)
            )
        };
        !markdown(Assoc::Before)
            && (command != MarkdownMarkupCommand::Continue || !markdown(Assoc::After))
    }) {
        return Ok(None);
    }
    command.run(doc, state)
}

fn plan_paste(state: &EditorState, clipboard: &str) -> Option<Transaction> {
    let active = attached_language_snapshot(state)?;
    let NativeSyntax::Markdown(doc) = active.syntax() else {
        return None;
    };
    paste_url_as_link(doc, state, clipboard)
}
