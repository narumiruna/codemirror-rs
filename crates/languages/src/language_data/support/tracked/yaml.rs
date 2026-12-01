use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings,
        lezer::{NodePropSource, NodeType, ParseError, SyntaxTree},
        yaml::{YamlParseJob, frontmatter_language::YamlFrontmatterDocument},
    },
    language_data::{
        LrDataFacet, NativeLanguage, NativeLanguageSupport, SupportedDocument, support::LrGrammar,
    },
};

use super::lr::LrLanguage;

/// An installable YAML language. Clones share one parser identity.
#[derive(Clone, PartialEq, Eq)]
pub struct YamlLanguage(LrLanguage);

/// The stock permissive YAML language.
pub fn yaml_language() -> &'static YamlLanguage {
    static LANGUAGE: LazyLock<YamlLanguage> =
        LazyLock::new(|| YamlLanguage(LrLanguage::new(LrGrammar::Yaml, "yaml", false)));
    &LANGUAGE
}

impl YamlLanguage {
    /// Create a distinct parser identity with the same grammar and metadata.
    /// `None` keeps the current setting. An empty name also keeps the current
    /// name. Set strict to `Some(false)` to restore recovery.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self(self.0.configure(strict, name))
    }

    /// Create a parser identity with updated typed grammar rows. The selected
    /// properties drive root data, isolation, styles, folds, indentation, and
    /// brackets on verified syntax. Stock queries remain for fallback trees.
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

    /// The name of the active whole-document YAML attachment, if installed.
    pub fn active_name(state: &EditorState) -> Option<Arc<str>> {
        LrLanguage::active_name(state, LrGrammar::Yaml)
    }

    /// Track synchronous syntax and metadata without input handlers or keys.
    /// In strict mode a parse failure rejects the state change. Strict edits
    /// parse the final text from the start.
    pub fn extension(&self) -> Extension {
        self.0.extension()
    }

    /// Start a bounded editor-line job with the configured rows and strict policy.
    pub fn parse_job(&self, text: Text) -> YamlParseJob {
        self.0.yaml_parse_job(text)
    }

    /// Install opt-in viewport parsing instead of synchronous syntax.
    /// Parse errors stop the job without rejecting editor transactions.
    /// Indentation, folds, bracket matching, and opt-in bidi marks use
    /// published syntax without advancing the parse. An edit confined to unread
    /// input can keep live work. Changes to parser identity or line policy, and
    /// edits to input already read, start a new job. A nonempty explicit
    /// separator keeps lone CR as line content.
    pub fn viewport_extension(&self) -> Extension {
        self.0.viewport_extension()
    }

    /// The stock facet that identifies all YAML handles. Replacing a root
    /// data property changes that parser's positional data, not its identity.
    pub fn data_facet(&self) -> &'static LrDataFacet {
        self.0.data_facet()
    }

    pub fn data(&self, data: LanguageData) -> Extension {
        self.data_facet().of(data)
    }

    /// Check for the stock YAML facet at an original byte position, including
    /// YAML front matter and a mounted YAML body.
    pub fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .as_ref()
                .and_then(|doc| doc.yaml_facet_at(position, side))
                == Some(self.data_facet());
        }
        self.0.is_active_at(state, position, side)
    }

    /// Return the whole document for a top-level YAML attachment, or mounted
    /// regions with the stock YAML facet, in original byte order.
    pub fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        if let Some(snapshot) = YamlFrontmatterDocument::state_snapshot(state) {
            return snapshot
                .as_ref()
                .iter()
                .flat_map(|doc| doc.yaml_ranges(self.data_facet()))
                .collect();
        }
        self.0.find_regions(state)
    }

    pub(crate) fn parse_for_editor(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, ParseError> {
        self.parse_for_editor_with_lines(text, settings, true)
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

    /// Parse original bytes without editor line projection or local fallback.
    /// Strict mode skips recovery. Either mode can reach a native parse limit.
    /// This is not YAML validation.
    pub fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        self.0.parse(source)
    }
}

impl NativeLanguageSupport {
    /// Return the stock YAML handle for YAML support.
    pub fn yaml_language(self) -> Option<&'static YamlLanguage> {
        (self.language() == NativeLanguage::Yaml).then(yaml_language)
    }
}
