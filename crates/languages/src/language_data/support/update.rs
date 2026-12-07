use std::fmt;

use crate::{
    ChangeSet, EditError,
    language::{
        StreamUpdateError,
        editor_line_policy::EditorLinePolicy,
        lezer::{ParseError, ReuseStats},
    },
    stream_parser::TokenizeError,
};

use super::{NativeLanguage, NativeSyntax, StrictParser, SupportedDocument, markdown_mounts};

/// An incremental update that did not change the current syntax snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyntaxUpdateError {
    Edit(EditError),
    Tokenize(TokenizeError),
    StrictSyntax(ParseError),
}

impl fmt::Display for SyntaxUpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Edit(error) => write!(f, "invalid syntax document edit: {error:?}"),
            Self::Tokenize(error) => error.fmt(f),
            Self::StrictSyntax(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SyntaxUpdateError {}

impl From<EditError> for SyntaxUpdateError {
    fn from(error: EditError) -> Self {
        Self::Edit(error)
    }
}

impl From<StreamUpdateError> for SyntaxUpdateError {
    fn from(error: StreamUpdateError) -> Self {
        match error {
            StreamUpdateError::Edit(error) => Self::Edit(error),
            StreamUpdateError::Tokenize(error) => Self::Tokenize(error),
        }
    }
}

impl SupportedDocument {
    /// Apply edits in old-document byte coordinates. Reuse validated parser
    /// state when the current grammar supports it. Otherwise parse a new
    /// snapshot. An invalid edit or a strict parse failure leaves the existing
    /// syntax and mounts intact.
    pub fn apply_changes(&mut self, changes: &ChangeSet) -> Result<(), SyntaxUpdateError> {
        if changes.is_empty() {
            return Ok(());
        }
        match &mut self.syntax {
            NativeSyntax::Asn1(doc) => doc.apply_changes(changes).map_err(Into::into),
            NativeSyntax::Legacy(doc) => doc.apply_changes(changes).map_err(Into::into),
            _ => {
                *self = self.reparse(changes)?;
                Ok(())
            }
        }
    }

    /// Create a new snapshot without changing the one held by the old state.
    pub(crate) fn reparse(&self, changes: &ChangeSet) -> Result<Self, SyntaxUpdateError> {
        let syntax = if let Some(parser) = &self.strict_parser {
            let mut text = self.text().clone();
            changes.apply_to(&mut text)?;
            match parser {
                StrictParser::Lr(super::LrGrammar::Go) => {
                    let NativeSyntax::Go(doc) = &self.syntax else {
                        unreachable!("strict Go syntax")
                    };
                    doc.strict_edit(text, changes).map(|next| {
                        NativeSyntax::Go(next.with_node_types(
                            doc.configured_node_types().expect("strict Go rows").clone(),
                        ))
                    })
                }
                StrictParser::Lr(super::LrGrammar::Lezer) => {
                    let NativeSyntax::LezerGrammar(doc) = &self.syntax else {
                        unreachable!("strict Lezer grammar syntax")
                    };
                    doc.strict_edit(text, changes)
                        .map(NativeSyntax::LezerGrammar)
                }
                StrictParser::Lr(grammar) => {
                    let node_types = match &self.syntax {
                        NativeSyntax::Cpp(doc) => doc.node_types(),
                        NativeSyntax::Go(doc) => doc
                            .configured_node_types()
                            .expect("strict Go attachment has configured rows"),
                        NativeSyntax::Java(doc) => doc.node_types(),
                        NativeSyntax::Json(doc) => doc.node_types(),
                        NativeSyntax::LezerGrammar(doc) => doc.node_types(),
                        NativeSyntax::Rust(doc) => doc.node_types(),
                        NativeSyntax::Xml(doc) => doc.node_types(),
                        NativeSyntax::Yaml(doc) => doc.node_types(),
                        _ => unreachable!("strict LR attachment has the corresponding grammar"),
                    };
                    let policy = EditorLinePolicy::from_lone_cr_breaks;
                    let line_policy = match &self.syntax {
                        NativeSyntax::Cpp(doc) => policy(doc.uses_lone_cr_breaks()),
                        NativeSyntax::Go(doc) => policy(doc.uses_lone_cr_breaks()),
                        NativeSyntax::Java(doc) => policy(doc.uses_lone_cr_breaks()),
                        NativeSyntax::Json(doc) => policy(doc.uses_lone_cr_breaks()),
                        NativeSyntax::LezerGrammar(doc) => doc.line_policy(),
                        NativeSyntax::Rust(doc) => policy(doc.uses_lone_cr_breaks()),
                        NativeSyntax::Xml(doc) => policy(doc.uses_lone_cr_breaks()),
                        NativeSyntax::Yaml(doc) => policy(doc.uses_lone_cr_breaks()),
                        _ => EditorLinePolicy::Default,
                    };
                    grammar.parse_editor(text, true, node_types, line_policy)
                }
                StrictParser::Wast(config) => {
                    let NativeSyntax::Wast(doc) = &self.syntax else {
                        unreachable!("strict WAST attachment has WAST syntax");
                    };
                    config
                        .parse_document(text, doc.line_policy(), Some((doc, changes)))
                        .map(NativeSyntax::Wast)
                }
            }
            .map_err(SyntaxUpdateError::StrictSyntax)?
        } else {
            self.reparse_permissive(changes)?
        };
        self.with_edited_syntax(syntax)
    }

    pub(crate) fn remount_lezer(&self, changes: &ChangeSet) -> Result<Self, SyntaxUpdateError> {
        let NativeSyntax::LezerGrammar(doc) = &self.syntax else {
            unreachable!("Lezer body")
        };
        debug_assert!(changes.is_empty());
        let doc = doc
            .remount(self.strict_parser.is_some(), changes)
            .map_err(SyntaxUpdateError::StrictSyntax)?;
        self.with_edited_syntax(NativeSyntax::LezerGrammar(doc))
    }

    fn with_edited_syntax(&self, mut syntax: NativeSyntax) -> Result<Self, SyntaxUpdateError> {
        Ok(Self {
            language: self.language,
            settings: self.settings,
            markdown_parser: self.markdown_parser.clone(),
            strict_parser: self.strict_parser.clone(),
            html_base: self.html_base.clone(),
            markdown_mounts: markdown_mounts(
                &mut syntax,
                self.settings,
                self.markdown_parser.as_deref(),
            )
            .map_err(SyntaxUpdateError::StrictSyntax)?,
            syntax,
        })
    }

    fn reparse_permissive(&self, changes: &ChangeSet) -> Result<NativeSyntax, SyntaxUpdateError> {
        if let Some(base) = &self.html_base {
            return self.reparse_html_base(base, changes);
        }
        let stream = |lone_cr_breaks| {
            // Stream checkpoints support in-place updates only.
            let mut text = self.text().clone();
            changes.apply_to(&mut text)?;
            self.language
                .parse_with_stream_line_policy(text, self.settings, lone_cr_breaks)
                .map_err(SyntaxUpdateError::Tokenize)
        };
        Ok(match &self.syntax {
            NativeSyntax::Asn1(doc) => stream(doc.uses_lone_cr_breaks())?,
            NativeSyntax::Legacy(doc) => stream(doc.uses_lone_cr_breaks())?,
            NativeSyntax::Angular(doc) => NativeSyntax::Angular(doc.reparse(changes)?),
            NativeSyntax::Cpp(doc) => NativeSyntax::Cpp(doc.reparse(changes)?),
            NativeSyntax::Css(doc) => NativeSyntax::Css(doc.reparse(changes)?),
            NativeSyntax::Go(doc) => NativeSyntax::Go(doc.reparse(changes)?),
            NativeSyntax::Html(doc) => NativeSyntax::Html(doc.reparse(changes)?),
            NativeSyntax::Java(doc) => NativeSyntax::Java(doc.reparse(changes)?),
            NativeSyntax::Javascript(doc) => NativeSyntax::Javascript(doc.reparse(changes)?),
            NativeSyntax::Jinja(doc) => NativeSyntax::Jinja(doc.reparse(changes)?),
            NativeSyntax::Json(doc) => NativeSyntax::Json(doc.reparse(changes)?),
            NativeSyntax::Less(doc) => NativeSyntax::Less(doc.reparse(changes)?),
            NativeSyntax::LezerGrammar(doc) => NativeSyntax::LezerGrammar(doc.reparse(changes)?),
            NativeSyntax::Liquid(doc) => NativeSyntax::Liquid(doc.reparse(changes)?),
            NativeSyntax::Markdown(doc) => NativeSyntax::Markdown(doc.reparse(changes)?),
            NativeSyntax::Php(doc) => NativeSyntax::Php(Box::new(doc.reparse(changes)?)),
            NativeSyntax::Python(doc) => NativeSyntax::Python(doc.reparse(changes)?),
            NativeSyntax::Rust(doc) => NativeSyntax::Rust(doc.reparse(changes)?),
            NativeSyntax::Sass(doc) => NativeSyntax::Sass(doc.reparse(changes)?),
            NativeSyntax::Sql(doc) => {
                let NativeLanguage::Sql(dialect) = self.language else {
                    unreachable!("matched SQL syntax")
                };
                NativeSyntax::Sql(dialect.language().reparse(doc, changes)?)
            }
            NativeSyntax::Vue(doc) => NativeSyntax::Vue(doc.reparse(changes)?),
            NativeSyntax::Wast(doc) => NativeSyntax::Wast(doc.reparse(changes)?),
            NativeSyntax::Xml(doc) => NativeSyntax::Xml(doc.reparse(changes)?),
            NativeSyntax::Yaml(doc) => NativeSyntax::Yaml(doc.reparse(changes)?),
        })
    }

    /// Lezer checkpoint reuse for the current syntax tree. Stream modes keep
    /// line state instead, and do not report it in these counts.
    pub fn reuse_stats(&self) -> ReuseStats {
        match &self.syntax {
            NativeSyntax::Angular(doc) => doc.reuse_stats(),
            NativeSyntax::Cpp(doc) => doc.reuse_stats(),
            NativeSyntax::Css(doc) => doc.reuse_stats(),
            NativeSyntax::Go(doc) => doc.reuse_stats(),
            NativeSyntax::Html(doc) => doc.reuse_stats(),
            NativeSyntax::Java(doc) => doc.reuse_stats(),
            NativeSyntax::Javascript(doc) => doc.reuse_stats(),
            NativeSyntax::Jinja(doc) => doc.reuse_stats(),
            NativeSyntax::Json(doc) => doc.reuse_stats(),
            NativeSyntax::Less(doc) => doc.reuse_stats(),
            NativeSyntax::LezerGrammar(doc) => doc.reuse_stats(),
            NativeSyntax::Liquid(doc) => doc.reuse_stats(),
            NativeSyntax::Php(doc) => doc.reuse_stats(),
            NativeSyntax::Python(doc) => doc.reuse_stats(),
            NativeSyntax::Rust(doc) => doc.reuse_stats(),
            NativeSyntax::Sass(doc) => doc.reuse_stats(),
            NativeSyntax::Sql(doc) => doc.reuse_stats(),
            NativeSyntax::Vue(doc) => doc.reuse_stats(),
            NativeSyntax::Wast(doc) => doc.reuse_stats(),
            NativeSyntax::Xml(doc) => doc.reuse_stats(),
            NativeSyntax::Yaml(doc) => doc.reuse_stats(),
            NativeSyntax::Asn1(_) | NativeSyntax::Legacy(_) | NativeSyntax::Markdown(_) => {
                ReuseStats::default()
            }
        }
    }
}
