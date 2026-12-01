//! Route indentation queries to stock syntax and installed code mounts.

use std::{ops::Range, sync::Arc};

use codemirror_language::indent_service::{self as generic, IndentSource};

use crate::{
    ChangeSet, EditError, EditorState, Text,
    language_data::{
        NativeSyntax, SupportedDocument, attached_language_snapshot, indent_catalog_markdown_html,
    },
};

use super::{
    IndentContext, IndentOptions,
    lezer::{LrParseOutput, LrPublication, indent::rust_indentation},
    line_projection::splits_crlf,
    markdown::markdown_snapshot,
    wast::WastPublication,
};

mod mounted;

pub(super) use generic::syntax_indent_fallback;
pub use generic::{
    INDENT_UNIT, IndentDecision, IndentStyle, get_indent_unit, indent_service, indent_string,
};
pub(crate) use generic::{has_indent_services, style};
pub use mounted::{MarkdownCodeIndent, MarkdownWastIndent};

/// Get indentation at a byte position. Consult services in priority order,
/// then current explicit or attached syntax, including installed Markdown code
/// mounts. A matching syntax projection supplies logical line bounds. Ignore
/// stale syntax.
pub fn get_indentation(
    state: &EditorState,
    position: usize,
    options: IndentOptions<'_>,
    syntax: Option<&NativeSyntax>,
) -> Result<Option<usize>, EditError> {
    generic::get_indentation(
        state,
        position,
        options,
        Some(&StockIndent::new(state, syntax)),
    )
}

/// Create changes for every logical line touched by the inclusive endpoints.
/// Later queries see the indentation computed for earlier replacements. A
/// whitespace-only line is cleared only if its query produced a column.
/// Do not apply a projected edit that joins separate line breaks.
pub fn indent_range(
    state: &EditorState,
    range: Range<usize>,
    syntax: Option<&NativeSyntax>,
) -> Result<ChangeSet, EditError> {
    generic::indent_range(state, range, Some(&StockIndent::new(state, syntax)))
}

struct StockIndent<'a> {
    explicit: Option<&'a NativeSyntax>,
    tracked: Option<Arc<SupportedDocument>>,
    markdown: Option<Arc<SupportedDocument>>,
    lr_viewport: Option<(&'a NativeSyntax, &'a LrParseOutput)>,
    wast_viewport: Option<(&'a WastPublication, &'a Text)>,
}

impl<'a> StockIndent<'a> {
    fn new(state: &'a EditorState, syntax: Option<&'a NativeSyntax>) -> Self {
        let explicit = syntax.filter(|syntax| syntax.text() == state.text());
        let tracked = if let Some(explicit) = explicit {
            matches!(explicit, NativeSyntax::Rust(_))
                .then(|| attached_language_snapshot(state))
                .flatten()
                .filter(|doc| std::ptr::eq(doc.syntax(), explicit))
        } else {
            attached_language_snapshot(state)
        };
        let markdown = (explicit.is_none() && tracked.is_none())
            .then(|| markdown_snapshot(state))
            .flatten();
        let viewport = explicit.is_none() && tracked.is_none() && markdown.is_none();
        let lr_viewport = viewport
            .then(|| LrPublication::editor_syntax(state))
            .flatten();
        let wast_viewport = viewport
            .then(|| WastPublication::syntax_lines(state))
            .flatten();
        Self {
            explicit,
            tracked,
            markdown,
            lr_viewport,
            wast_viewport,
        }
    }

    fn syntax(&self) -> Option<&NativeSyntax> {
        self.explicit
            .or_else(|| self.tracked.as_deref().map(SupportedDocument::syntax))
    }
}

impl IndentSource for StockIndent<'_> {
    fn projected_lines(&self) -> Option<&Text> {
        self.syntax()
            .and_then(NativeSyntax::projected_lines)
            .or_else(|| {
                self.lr_viewport
                    .and_then(|(syntax, _)| syntax.syntax_lines())
            })
            .or_else(|| self.wast_viewport.map(|(_, lines)| lines))
            .or_else(|| match self.markdown.as_ref()?.syntax() {
                NativeSyntax::Markdown(doc) => doc.projected_lines(),
                _ => None,
            })
    }

    fn indentation(
        &self,
        state: &EditorState,
        context: &IndentContext<'_>,
        options: IndentOptions<'_>,
    ) -> IndentDecision {
        let position = context.position();
        let settings = context.settings();
        let syntax = if let Some(syntax) = self.syntax() {
            syntax
        } else if let Some((syntax, output)) = self.lr_viewport
            && output.covers(position, state.text().len())
        {
            syntax
        } else {
            return match self.wast_viewport {
                Some((publication, _))
                    if publication.output.covers(position, state.text().len())
                        && !splits_crlf(state.text().as_str(), position) =>
                {
                    publication
                        .indentation(state, context)
                        .map_or(IndentDecision::Inherit, IndentDecision::Column)
                }
                _ => IndentDecision::Defer,
            };
        };
        let column = match syntax {
            NativeSyntax::Cpp(doc) => doc.indentation_in_state(state, context),
            NativeSyntax::Go(doc) => doc.indentation_in_state(state, context),
            NativeSyntax::Java(doc) => doc.indentation_in_state(state, context),
            NativeSyntax::Wast(doc) => doc.indentation_with_context(Some(state), context),
            NativeSyntax::Json(doc) => {
                doc.indentation_with_state(Some(state), position, settings, options)
            }
            NativeSyntax::LezerGrammar(doc) => {
                doc.indentation_with_state(Some(state), position, settings, options)
            }
            NativeSyntax::Xml(doc) => {
                doc.indentation_with_state(Some(state), position, settings, options)
            }
            NativeSyntax::Yaml(doc) => {
                doc.indentation_with_state(Some(state), position, settings, options)
            }
            NativeSyntax::Rust(doc)
                if (self.tracked.is_some() || self.lr_viewport.is_some())
                    && !splits_crlf(doc.text().as_str(), position) =>
            {
                rust_indentation(doc, state, context)
            }
            NativeSyntax::Markdown(_) => self
                .tracked
                .as_deref()
                .and_then(|doc| indent_catalog_markdown_html(state, doc, context))
                .or_else(|| syntax.indentation(position, settings, options)),
            _ => syntax.indentation(position, settings, options),
        };
        column.map_or(IndentDecision::Inherit, IndentDecision::Column)
    }
}
