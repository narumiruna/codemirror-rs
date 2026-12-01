use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
        xml::XmlParseJob,
        yaml::frontmatter_language::YamlFrontmatterDocument,
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
};

use super::lr::LrLanguage;

/// An installable XML language. Clones share a parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct XmlLanguage(LrLanguage);

/// The stock permissive XML language.
pub fn xml_language() -> &'static XmlLanguage {
    static LANGUAGE: LazyLock<XmlLanguage> =
        LazyLock::new(|| XmlLanguage(LrLanguage::new(LrGrammar::Xml, "xml", false)));
    &LANGUAGE
}

impl XmlLanguage {
    /// Create a parser identity with the same grammar and typed node rows.
    /// `None` keeps a setting; an empty name also keeps the current name.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self(self.0.configure(strict, name))
    }

    /// Create a parser identity with updated node properties. Attached XML
    /// uses configured root data, isolation, styles, indentation, fold, and
    /// bracket properties on verified grammar rows. For custom fold callbacks,
    /// query through the editor state instead of the state-free syntax helper.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self(self.0.with_node_props(sources))
    }

    /// Read immutable grammar rows in term order, including anonymous repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.0.node_types()
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }

    /// Read the name of the current synchronous whole-document XML attachment.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Xml)
    }

    /// Track syntax using original bytes without installing schema completion
    /// or tag input handlers. In strict mode, a syntax error rejects updates.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Start a bounded, editor-line parse using this parser's rows and strict policy.
    pub fn parse_job(&self, text: Text) -> XmlParseJob {
        self.0.xml_parse_job(text)
    }

    /// Install caller-driven viewport parsing in place of a synchronous
    /// attachment. In strict mode, a parse error ends the job; it does not
    /// reject a document transaction. Indentation, folds, bracket feedback,
    /// opt-in bidi marks, and a registered schema completion source use the
    /// published tree, not a staged result. An edit strictly in the unread
    /// tail can retain in-flight work. This does not reuse completed trees.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// The stock language-data facet shared by XML configurations.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .as_ref()
                .is_some_and(|doc| doc.xml_at(position, side, self.data_facet()));
        }
        self.0.is_active_at(state, position, side)
    }

    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .as_ref()
                .and_then(|doc| doc.xml_body_with_facet(self.data_facet()))
                .into_iter()
                .collect();
        }
        self.0.find_regions(state)
    }

    pub(crate) fn parse_for_editor(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, ParseError> {
        self.0.parse_for_editor(text, settings)
    }

    pub(crate) fn parse_for_editor_with_lines(
        &self,
        text: Text,
        settings: StreamSettings,
        lone_cr_breaks: bool,
    ) -> Result<SupportedDocument, ParseError> {
        self.0
            .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
    }

    /// Parse original bytes without the local editor fallback. Strict mode
    /// skips recovery. This is not XML schema validation.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }
}

impl NativeLanguageSupport {
    /// Return the shared stock parser handle for XML support.
    pub fn xml_language(self) -> Option<&'static XmlLanguage> {
        (self.language() == NativeLanguage::Xml).then(xml_language)
    }
}
