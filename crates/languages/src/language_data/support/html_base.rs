use std::sync::Arc;

use crate::{
    ChangeSet, Text,
    language::{
        StreamSettings,
        angular::AngularDocument,
        html::{HtmlBase, HtmlDocument, HtmlOptions},
        jinja::{JinjaDocument, JinjaOptions},
        lezer::ParseError,
        liquid::{LiquidDocument, LiquidOptions},
        vue::VueDocument,
    },
};

use super::{
    NativeLanguage, NativeSyntax, SupportedDocument, SyntaxUpdateError, projection::HtmlProjection,
};

impl SupportedDocument {
    pub(super) fn parse_html_base(
        language: NativeLanguage,
        text: Text,
        settings: StreamSettings,
        base: Arc<HtmlBase>,
    ) -> Result<Self, ParseError> {
        let options = base.options;
        let syntax = base.with_nesting(|routes| match language {
            NativeLanguage::Html => {
                NativeSyntax::Html(HtmlDocument::parse_with_nesting(text, options, routes))
            }
            NativeLanguage::Angular => {
                NativeSyntax::Angular(AngularDocument::parse_with_nesting(text, options, routes))
            }
            NativeLanguage::Vue => {
                // Vue replaces the base dialect with `selfClosing`, which
                // also restores the default closing-tag match policy.
                let options = HtmlOptions {
                    self_closing_tags: true,
                    match_closing_tags: true,
                };
                NativeSyntax::Vue(VueDocument::parse_with_nesting(text, options, routes))
            }
            NativeLanguage::Jinja => NativeSyntax::Jinja(JinjaDocument::parse_with_nesting(
                text,
                JinjaOptions {
                    html: Some(options),
                },
                routes,
            )),
            NativeLanguage::Liquid => NativeSyntax::Liquid(LiquidDocument::parse_with_nesting(
                text,
                LiquidOptions { html: options },
                routes,
            )),
            _ => unreachable!("only HTML-based attachments have a configured HTML base"),
        });
        check_mounts(&syntax)?;
        Ok(Self {
            language,
            syntax,
            settings,
            html_base: Some(base),
            markdown_parser: None,
            markdown_mounts: Vec::new(),
            strict_parser: None,
        })
    }

    pub(super) fn reparse_html_base(
        &self,
        base: &HtmlBase,
        changes: &ChangeSet,
    ) -> Result<NativeSyntax, SyntaxUpdateError> {
        base.with_nesting(|routes| {
            let syntax = match &self.syntax {
                NativeSyntax::Html(doc) => {
                    NativeSyntax::Html(doc.reparse_with_nesting(changes, routes)?)
                }
                NativeSyntax::Angular(doc) => {
                    NativeSyntax::Angular(doc.reparse_with_nesting(changes, routes)?)
                }
                NativeSyntax::Vue(doc) => {
                    NativeSyntax::Vue(doc.reparse_with_nesting(changes, routes)?)
                }
                NativeSyntax::Jinja(doc) => {
                    NativeSyntax::Jinja(doc.reparse_with_nesting(changes, routes)?)
                }
                NativeSyntax::Liquid(doc) => {
                    NativeSyntax::Liquid(doc.reparse_with_nesting(changes, routes)?)
                }
                NativeSyntax::Php(doc) => {
                    NativeSyntax::Php(Box::new(doc.reparse_with_html_nesting(changes, routes)?))
                }
                _ => unreachable!("an HTML base only attaches to an HTML-based document"),
            };
            check_mounts(&syntax).map_err(SyntaxUpdateError::StrictSyntax)?;
            Ok(syntax)
        })
    }
}

pub(super) fn check_mounts(syntax: &NativeSyntax) -> Result<(), ParseError> {
    let error = if let NativeSyntax::Html(doc) = syntax {
        doc.mount_parse_error(|at, _| at)
    } else {
        HtmlProjection::new(syntax).and_then(|html| {
            html.document
                .mount_parse_error(|at, side| html.source_boundary(at, side))
        })
    };
    error.map_or(Ok(()), Err)
}
