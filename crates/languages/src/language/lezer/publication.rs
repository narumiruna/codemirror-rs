use std::{
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{
    EditError, EditorState, RangeSet, RangeSetUpdate, StateContext, StatePublication,
    language::{
        HighlightContext, HighlightSpan, cpp::CppDocument, go::GoDocument, java::JavaDocument,
        json::JsonDocument, lezer::ConfiguredHighlights, lezer_grammar::LezerDocument,
        line_projection::splits_crlf, rust::RustDocument, xml::XmlDocument, yaml::YamlDocument,
    },
    language_data::{NativeLanguage, NativeSyntax, active_lr_viewport},
    view::MarkDecoration,
};

use super::LrParseOutput;

#[doc(hidden)]
pub struct LrPublication {
    pub(crate) output: Arc<LrParseOutput>,
    highlights: OnceLock<ConfiguredHighlights>,
    editor_syntax: OnceLock<Option<Box<NativeSyntax>>>,
}

impl fmt::Debug for LrPublication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LrPublication")
            .field("parsed_to", &self.output.parsed_to)
            .field("complete", &self.output.complete)
            .finish_non_exhaustive()
    }
}

impl LrPublication {
    pub(crate) fn new(output: Arc<LrParseOutput>) -> Self {
        Self {
            output,
            highlights: OnceLock::new(),
            editor_syntax: OnceLock::new(),
        }
    }

    /// Build at most one service adapter from the already published tree.
    /// Do not rebuild the parser or inspect its live frontier.
    pub(in crate::language) fn editor_syntax(
        state: &EditorState,
    ) -> Option<(&NativeSyntax, &LrParseOutput)> {
        Self::editor_syntax_for(state, None)
    }

    fn editor_syntax_for(
        state: &EditorState,
        expected: Option<NativeLanguage>,
    ) -> Option<(&NativeSyntax, &LrParseOutput)> {
        let publication = state.publication::<Self>()?;
        let output = publication.output.as_ref();
        let language = output.language();
        if expected.is_some_and(|expected| expected != language)
            || !matches!(
                language,
                NativeLanguage::Cpp
                    | NativeLanguage::Go
                    | NativeLanguage::Java
                    | NativeLanguage::Json
                    | NativeLanguage::LezerGrammar
                    | NativeLanguage::Rust
                    | NativeLanguage::Xml
                    | NativeLanguage::Yaml
            )
        {
            return None;
        }
        let syntax =
            if let Some(syntax) = publication.editor_syntax.get() {
                syntax
            } else {
                let config = active_lr_viewport(&state.context())?;
                publication.editor_syntax.get_or_init(|| {
                    let text = state.text().clone();
                    let tree = &output.tree;
                    Some(Box::new(match language {
                        NativeLanguage::Cpp => NativeSyntax::Cpp(CppDocument::from_published_tree(
                            text,
                            tree,
                            config.lone_cr_breaks(),
                        )),
                        NativeLanguage::Go => NativeSyntax::Go(GoDocument::from_published_tree(
                            text,
                            tree,
                            config.lone_cr_breaks(),
                        )),
                        NativeLanguage::Java => NativeSyntax::Java(
                            JavaDocument::from_published_tree(text, tree, config.lone_cr_breaks()),
                        ),
                        NativeLanguage::Json => NativeSyntax::Json(
                            JsonDocument::from_published_tree(text, tree, config.lone_cr_breaks()),
                        ),
                        NativeLanguage::LezerGrammar => NativeSyntax::LezerGrammar(
                            LezerDocument::from_published_tree(text, tree, config.lone_cr_breaks()),
                        ),
                        NativeLanguage::Rust => NativeSyntax::Rust(
                            RustDocument::from_published_tree(text, tree, config.lone_cr_breaks()),
                        ),
                        NativeLanguage::Xml => NativeSyntax::Xml(XmlDocument::from_projected_tree(
                            text,
                            tree,
                            config.lone_cr_breaks(),
                        )),
                        NativeLanguage::Yaml => NativeSyntax::Yaml(
                            YamlDocument::from_published_tree(text, tree, config.lone_cr_breaks())?,
                        ),
                        _ => unreachable!(
                            "only configured viewport grammars can build service documents"
                        ),
                    }))
                })
            };
        Some((syntax.as_deref()?, output))
    }

    pub(in crate::language) fn json_document(
        state: &EditorState,
    ) -> Option<(&JsonDocument, &LrParseOutput)> {
        let (NativeSyntax::Json(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::Json))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(in crate::language) fn java_document(
        state: &EditorState,
    ) -> Option<(&JavaDocument, &LrParseOutput)> {
        let (NativeSyntax::Java(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::Java))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(in crate::language) fn cpp_document(
        state: &EditorState,
    ) -> Option<(&CppDocument, &LrParseOutput)> {
        let (NativeSyntax::Cpp(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::Cpp))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(in crate::language) fn go_document(
        state: &EditorState,
    ) -> Option<(&GoDocument, &LrParseOutput)> {
        let (NativeSyntax::Go(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::Go))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(in crate::language) fn lezer_document(
        state: &EditorState,
    ) -> Option<(&LezerDocument, &LrParseOutput)> {
        let (NativeSyntax::LezerGrammar(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::LezerGrammar))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(in crate::language) fn rust_document(
        state: &EditorState,
    ) -> Option<(&RustDocument, &LrParseOutput)> {
        let (NativeSyntax::Rust(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::Rust))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(in crate::language) fn xml_document(
        state: &EditorState,
    ) -> Option<(&XmlDocument, &LrParseOutput)> {
        let (NativeSyntax::Xml(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::Xml))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(in crate::language) fn yaml_document(
        state: &EditorState,
    ) -> Option<(&YamlDocument, &LrParseOutput)> {
        let (NativeSyntax::Yaml(doc), output) =
            Self::editor_syntax_for(state, Some(NativeLanguage::Yaml))?
        else {
            return None;
        };
        Some((doc, output))
    }

    pub(crate) fn highlights(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = HighlightSpan<'_>> {
        self.highlights
            .get_or_init(|| ConfiguredHighlights::build(self.output.tree.root()))
            .clipped(range)
    }
}

impl LrParseOutput {
    pub(in crate::language) fn covered_bidi_marks(
        &self,
        marks: Result<Arc<RangeSet<MarkDecoration>>, EditError>,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let marks = marks?;
        if marks.end() <= self.parsed_to {
            return Ok(marks);
        }
        let mut retain = |mark: &crate::Range<MarkDecoration>| mark.to <= self.parsed_to;
        let filtered = marks
            .update(RangeSetUpdate {
                filter: Some(&mut retain),
                ..RangeSetUpdate::default()
            })
            .expect("filter only retains existing marks");
        Ok(Arc::new(filtered))
    }
}

impl StatePublication for LrPublication {
    fn retain(&self, start: &StateContext<'_>, next: &StateContext<'_>) -> bool {
        active_lr_viewport(start)
            .is_some_and(|old| active_lr_viewport(next).is_some_and(|new| Arc::ptr_eq(&old, &new)))
    }
}

/// Queries for the supported LR viewport publications.
pub trait LrStateExt {
    /// Read the published JSON tree at a covered UTF-8 byte offset.
    fn json_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Read the published Lezer grammar tree at a covered UTF-8 byte offset.
    fn lezer_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Get the JSON highlight context for a nonempty published range.
    fn json_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext>;

    /// Get the Lezer highlight context for a nonempty published range.
    fn lezer_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext>;

    /// Read the published XML tree at a covered UTF-8 byte offset.
    fn xml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Get the XML highlight context for a nonempty published range.
    fn xml_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext>;

    /// Read the published YAML tree at a covered UTF-8 byte offset.
    fn yaml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Get the YAML highlight context for a nonempty published range.
    fn yaml_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext>;

    /// Read the named language's published tree if its prefix covers `upto`.
    /// EOF requires a complete tree. A staged tree is not a publication.
    fn lr_syntax_tree(&self, language: NativeLanguage, upto: usize) -> Option<Arc<LrParseOutput>>;

    /// Get the grammar root and its effective facet for a covered, nonempty range.
    fn lr_viewport_highlight_context(
        &self,
        language: NativeLanguage,
        range: &Range<usize>,
    ) -> Option<HighlightContext>;

    #[doc(hidden)]
    fn lr_publication_for_range(
        &self,
        language: NativeLanguage,
        range: &Range<usize>,
    ) -> Option<&LrPublication>;
}

impl LrStateExt for EditorState {
    /// Read the published JSON viewport tree that covers the offset.
    fn json_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.lr_syntax_tree(NativeLanguage::Json, upto)
    }

    /// Read the published Lezer grammar viewport tree that covers the offset.
    fn lezer_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.lr_syntax_tree(NativeLanguage::LezerGrammar, upto)
    }

    /// Get the JSON root highlight scope when a valid nonempty range is covered.
    fn json_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext> {
        self.lr_viewport_highlight_context(NativeLanguage::Json, range)
    }

    /// Get the Lezer grammar root highlight scope when a valid nonempty range is covered.
    fn lezer_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext> {
        self.lr_viewport_highlight_context(NativeLanguage::LezerGrammar, range)
    }

    fn xml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.lr_syntax_tree(NativeLanguage::Xml, upto)
    }

    fn xml_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext> {
        self.lr_viewport_highlight_context(NativeLanguage::Xml, range)
    }

    fn yaml_syntax_tree(&self, upto: usize) -> Option<Arc<LrParseOutput>> {
        self.lr_syntax_tree(NativeLanguage::Yaml, upto)
    }

    fn yaml_viewport_highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext> {
        self.lr_viewport_highlight_context(NativeLanguage::Yaml, range)
    }

    // Working stages and token overrun do not extend coverage. EOF requires
    // a complete parse. The language check prevents cross-grammar queries.
    fn lr_syntax_tree(&self, language: NativeLanguage, upto: usize) -> Option<Arc<LrParseOutput>> {
        let output = &self.publication::<LrPublication>()?.output;
        (output.language() == language
            && self.text().is_char_boundary(upto)
            && output.covers(upto, self.text().len()))
        .then(|| Arc::clone(output))
    }

    fn lr_viewport_highlight_context(
        &self,
        language: NativeLanguage,
        range: &Range<usize>,
    ) -> Option<HighlightContext> {
        if range.is_empty() {
            return None;
        }
        self.lr_publication_for_range(language, range)?
            .output
            .tree
            .highlight_context()
    }

    fn lr_publication_for_range(
        &self,
        language: NativeLanguage,
        range: &Range<usize>,
    ) -> Option<&LrPublication> {
        let published = self.publication::<LrPublication>()?;
        (published.output.language() == language
            && self.text().is_valid_range(range.clone())
            && !splits_crlf(self.text().as_str(), range.start)
            && !splits_crlf(self.text().as_str(), range.end)
            && published.output.covers(range.end, self.text().len()))
        .then_some(published)
    }
}
