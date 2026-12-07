//! Configured byte-document routes. The parser supplies syntax and a data
//! facet; the host separately installs the package's completion support.
use std::{fmt, ops::Range};

use super::{HtmlCustomDocument, HtmlEmbeddedDocument, HtmlMount, HtmlMountParser};
use crate::{
    autocomplete::session::SourceResult,
    language::{
        HighlightSpan, IndentOptions, StreamSettings,
        css::{CssDocument, CssPropertySnapshot, CssTop, css_completion_source_with_properties},
        less::{LessDocument, less_completion_source_with_properties},
        sass::{SassDialect, SassDocument, sass_completion_source_with_properties},
    },
    language_data::{NativeLanguage, NativeSyntax},
};

pub(crate) struct StyleMount {
    pub(crate) kind: NativeLanguage,
    pub(crate) syntax: NativeSyntax,
}

impl fmt::Debug for StyleMount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.kind.fmt(f)
    }
}
impl HtmlCustomDocument for StyleMount {
    fn highlights(&self, range: Range<usize>) -> Vec<HighlightSpan<'_>> {
        self.syntax
            .highlights(range)
            .into_iter()
            .flatten()
            .collect()
    }
    fn foldable(&self, from: usize, to: usize) -> Option<Range<usize>> {
        self.syntax.foldable(from, to)
    }
    fn indentation(
        &self,
        pos: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        self.syntax.indentation(pos, settings, options)
    }
}
impl StyleMount {
    pub(crate) fn complete(
        &self,
        at: usize,
        explicit: bool,
        properties: &CssPropertySnapshot,
    ) -> Option<SourceResult> {
        match &self.syntax {
            NativeSyntax::Css(doc) => {
                css_completion_source_with_properties(doc, at, explicit, properties)
            }
            NativeSyntax::Less(doc) => {
                less_completion_source_with_properties(doc, at, explicit, properties)
            }
            NativeSyntax::Sass(doc) => {
                sass_completion_source_with_properties(doc, at, explicit, properties)
            }
            _ => unreachable!(),
        }
    }
}
impl HtmlMount {
    /// Return the byte syntax of a route created with [`HtmlMountParser::css`],
    /// [`HtmlMountParser::less`], or [`HtmlMountParser::sass`]. Ranges are local
    /// to the mounted text. The stock CSS route uses `HtmlEmbeddedDocument::Css`.
    pub fn stylesheet_syntax(&self) -> Option<&NativeSyntax> {
        self.configured_stylesheet().map(|style| &style.syntax)
    }

    pub(crate) fn configured_stylesheet(&self) -> Option<&StyleMount> {
        let HtmlEmbeddedDocument::Custom(child) = self.document() else {
            return None;
        };
        child.downcast_ref()
    }
}
impl HtmlMountParser {
    /// Mount the CSS stylesheet or declaration-list grammar.
    pub fn css(top: CssTop) -> Self {
        Self::new("css", move |text| StyleMount {
            kind: NativeLanguage::Css,
            syntax: NativeSyntax::Css(match top {
                CssTop::Sheet => CssDocument::parse(text),
                CssTop::Styles => CssDocument::parse_styles(text),
            }),
        })
    }
    /// Mount Less syntax and its language data facet.
    pub fn less() -> Self {
        Self::new("less", |text| StyleMount {
            kind: NativeLanguage::Less,
            syntax: NativeSyntax::Less(LessDocument::parse(text)),
        })
    }
    /// Mount the chosen Sass syntax and its language data facet.
    pub fn sass(dialect: SassDialect) -> Self {
        Self::new("sass", move |text| StyleMount {
            kind: NativeLanguage::Sass(dialect),
            syntax: NativeSyntax::Sass(SassDocument::parse(text, dialect)),
        })
    }
}
