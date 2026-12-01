use std::{ops::Range, sync::Arc};

use crate::{
    Assoc, ChangeDesc, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings, cpp, go, java, json,
        lezer::{LrParseJob, NodePropSource, NodeType, NodeTypes, ParseError, SyntaxTree},
        lezer_grammar,
        line_projection::splits_crlf,
        markdown::markdown_snapshot,
        rust, xml,
        yaml::{self, frontmatter_language::YamlFrontmatterDocument},
    },
    language_data::{LrDataFacet, NativeSyntax},
};

use super::{
    Attachment, SupportedDocument, active_lr_viewport, active_support, attached_language_snapshot,
    install_attachment,
};
use crate::language_data::support::{LrGrammar, StrictParser};

impl LrGrammar {
    pub(in crate::language_data::support) fn parse_editor(
        self,
        text: Text,
        strict: bool,
        node_types: &NodeTypes,
        lone_cr_breaks: bool,
    ) -> Result<NativeSyntax, ParseError> {
        use {
            cpp::CppDocument, go::GoDocument, java::JavaDocument, json::JsonDocument,
            lezer_grammar::LezerDocument, rust::RustDocument, xml::XmlDocument, yaml::YamlDocument,
        };
        Ok(match (self, strict) {
            (Self::Cpp, true) => NativeSyntax::Cpp(
                CppDocument::parse_editor_strict(text, lone_cr_breaks)?
                    .with_node_types(node_types.clone()),
            ),
            (Self::Cpp, false) => NativeSyntax::Cpp(
                CppDocument::parse_editor(text, lone_cr_breaks).with_node_types(node_types.clone()),
            ),
            (Self::Go, true) => NativeSyntax::Go(
                GoDocument::parse_editor_strict(text, lone_cr_breaks)?
                    .with_node_types(node_types.clone()),
            ),
            (Self::Go, false) => NativeSyntax::Go(
                GoDocument::parse_editor(text, lone_cr_breaks).with_node_types(node_types.clone()),
            ),
            (Self::Java(top), strict) => NativeSyntax::Java(JavaDocument::parse_editor(
                text,
                top,
                strict,
                node_types.clone(),
                lone_cr_breaks,
            )?),
            (Self::Json, true) => NativeSyntax::Json(
                JsonDocument::parse_editor_strict(text, lone_cr_breaks)?
                    .with_node_types(node_types.clone()),
            ),
            (Self::Json, false) => NativeSyntax::Json(
                JsonDocument::parse_editor(text, lone_cr_breaks)
                    .with_node_types(node_types.clone()),
            ),
            (Self::Lezer, strict) => NativeSyntax::LezerGrammar(
                LezerDocument::parse_editor(text, strict, lone_cr_breaks)?
                    .with_node_types(node_types.clone()),
            ),
            (Self::Rust, true) => NativeSyntax::Rust(
                RustDocument::parse_editor_strict(text, lone_cr_breaks)?
                    .with_node_types(node_types.clone()),
            ),
            (Self::Rust, false) => NativeSyntax::Rust(
                RustDocument::parse_editor(text, lone_cr_breaks)
                    .with_node_types(node_types.clone()),
            ),
            (Self::Xml, true) => NativeSyntax::Xml(
                XmlDocument::parse_editor_strict(text, lone_cr_breaks)?
                    .with_node_types(node_types.clone()),
            ),
            (Self::Xml, false) => NativeSyntax::Xml(
                XmlDocument::parse_editor(text, lone_cr_breaks).with_node_types(node_types.clone()),
            ),
            (Self::Yaml, true) => NativeSyntax::Yaml(
                YamlDocument::parse_editor_strict(text, lone_cr_breaks)?
                    .with_node_types(node_types.clone()),
            ),
            (Self::Yaml, false) => NativeSyntax::Yaml(
                YamlDocument::parse_editor(text, lone_cr_breaks)
                    .with_node_types(node_types.clone()),
            ),
        })
    }
}

#[derive(Clone)]
pub(crate) struct LrConfig {
    grammar: LrGrammar,
    name: Arc<str>,
    strict: bool,
    node_types: NodeTypes,
    lone_cr_breaks: bool,
}

impl LrConfig {
    pub(crate) fn language(&self) -> crate::language_data::NativeLanguage {
        self.grammar.language()
    }

    pub(crate) fn lone_cr_breaks(&self) -> bool {
        self.lone_cr_breaks
    }

    pub(crate) fn rebind_viewport_job(
        &self,
        job: &mut LrParseJob,
        text: &Text,
        changes: &ChangeDesc,
    ) -> bool {
        match self.grammar {
            LrGrammar::Yaml => {
                yaml::YamlParseJob::rebind_viewport_tail(job, text, changes, self.lone_cr_breaks)
            }
            _ => job.rebind_unread_editor_tail(text, changes, self.lone_cr_breaks),
        }
    }

    pub(crate) fn viewport_job(&self, text: Text) -> LrParseJob {
        let rows = self.node_types.clone();
        match self.grammar {
            LrGrammar::Json => {
                json::JsonParseJob::with_config(text, rows, self.strict, self.lone_cr_breaks).0
            }
            LrGrammar::Lezer => {
                lezer_grammar::LezerParseJob::with_config(
                    text,
                    rows,
                    self.strict,
                    self.lone_cr_breaks,
                )
                .0
            }
            LrGrammar::Xml => {
                xml::XmlParseJob::configured(text, rows, self.strict, self.lone_cr_breaks).0
            }
            LrGrammar::Yaml => {
                yaml::YamlParseJob::configured(text, rows, self.strict, self.lone_cr_breaks).0
            }
            LrGrammar::Rust => {
                rust::RustParseJob::configured(text, rows, self.strict, self.lone_cr_breaks).0
            }
            LrGrammar::Go => {
                go::GoParseJob::configured(text, rows, self.strict, self.lone_cr_breaks).0
            }
            LrGrammar::Cpp => {
                cpp::CppParseJob::configured(text, rows, self.strict, self.lone_cr_breaks).0
            }
            LrGrammar::Java(top) => {
                java::JavaParseJob::configured(text, top, rows, self.strict, self.lone_cr_breaks).0
            }
        }
    }

    fn root_data_facet(&self) -> Option<&LrDataFacet> {
        let root = match self.grammar {
            LrGrammar::Java(top) => self.node_types.get(top.term()),
            _ => self.node_types.iter().find(|row| row.is_top()),
        }?;
        root.data_facet()
    }

    pub(crate) fn lr_viewport_data(
        &self,
        state: &EditorState,
        at: usize,
    ) -> Vec<Arc<LanguageData>> {
        if !state.text().is_char_boundary(at) || splits_crlf(state.text().as_str(), at) {
            return Vec::new();
        }
        self.root_data_facet()
            .map_or_else(Vec::new, |facet| facet.read(state))
    }

    pub(super) fn parse(
        &self,
        text: Text,
        settings: StreamSettings,
        lone_cr_breaks: bool,
    ) -> Result<SupportedDocument, ParseError> {
        let syntax =
            self.grammar
                .parse_editor(text, self.strict, &self.node_types, lone_cr_breaks)?;
        Ok(SupportedDocument {
            language: self.grammar.language(),
            syntax,
            settings,
            markdown_parser: None,
            markdown_mounts: Vec::new(),
            strict_parser: self.strict.then_some(StrictParser::Lr(self.grammar)),
            html_base: None,
        })
    }
}

#[derive(Clone)]
pub(super) struct LrLanguage {
    config: Arc<LrConfig>,
    explicit_viewport: Option<Arc<LrConfig>>,
    extension: Extension,
}

impl PartialEq for LrLanguage {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.config, &other.config)
    }
}

impl Eq for LrLanguage {}

impl LrLanguage {
    pub(super) fn new(grammar: LrGrammar, name: &str, strict: bool) -> Self {
        Self::from_config(LrConfig {
            grammar,
            name: Arc::from(name),
            strict,
            node_types: grammar.node_types().clone(),
            lone_cr_breaks: true,
        })
    }

    fn from_config(config: LrConfig) -> Self {
        let explicit_viewport = matches!(
            config.grammar,
            LrGrammar::Cpp
                | LrGrammar::Go
                | LrGrammar::Json
                | LrGrammar::Java(_)
                | LrGrammar::Lezer
                | LrGrammar::Rust
                | LrGrammar::Xml
                | LrGrammar::Yaml
        )
        .then(|| {
            Arc::new(LrConfig {
                lone_cr_breaks: false,
                ..config.clone()
            })
        });
        let config = Arc::new(config);
        let extension = install_attachment(Attachment::Lr(Arc::clone(&config)));
        Self {
            config,
            explicit_viewport,
            extension,
        }
    }

    pub(super) fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        self.configure_grammar(self.grammar(), strict, name)
    }

    pub(super) fn grammar(&self) -> LrGrammar {
        self.config.grammar
    }

    pub(super) fn configure_grammar(
        &self,
        grammar: LrGrammar,
        strict: Option<bool>,
        name: Option<&str>,
    ) -> Self {
        debug_assert_eq!(grammar.language(), self.config.language());
        let mut config = (*self.config).clone();
        config.grammar = grammar;
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            config.name = Arc::from(name);
        }
        config.strict = strict.unwrap_or(config.strict);
        Self::from_config(config)
    }

    pub(super) fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self::from_config(LrConfig {
            node_types: self.config.node_types.extend(sources),
            ..(*self.config).clone()
        })
    }

    pub(super) fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.config.node_types.iter()
    }

    pub(super) fn json_parse_job(&self, text: Text) -> Option<json::JsonParseJob> {
        debug_assert!(self.config.grammar == LrGrammar::Json);
        Some(json::JsonParseJob(self.config.viewport_job(text)))
    }

    pub(super) fn lezer_parse_job(&self, text: Text) -> Option<lezer_grammar::LezerParseJob> {
        debug_assert!(self.config.grammar == LrGrammar::Lezer);
        Some(lezer_grammar::LezerParseJob(self.config.viewport_job(text)))
    }

    pub(super) fn xml_parse_job(&self, text: Text) -> xml::XmlParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Xml);
        xml::XmlParseJob(self.config.viewport_job(text))
    }

    pub(super) fn yaml_parse_job(&self, text: Text) -> yaml::YamlParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Yaml);
        yaml::YamlParseJob(self.config.viewport_job(text))
    }

    pub(super) fn rust_parse_job(&self, text: Text) -> rust::RustParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Rust);
        rust::RustParseJob(self.config.viewport_job(text))
    }

    pub(super) fn go_parse_job(&self, text: Text) -> go::GoParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Go);
        go::GoParseJob(self.config.viewport_job(text))
    }

    pub(super) fn cpp_parse_job(&self, text: Text) -> cpp::CppParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Cpp);
        cpp::CppParseJob(self.config.viewport_job(text))
    }

    pub(super) fn java_parse_job(&self, text: Text) -> java::JavaParseJob {
        debug_assert!(matches!(self.config.grammar, LrGrammar::Java(_)));
        java::JavaParseJob(self.config.viewport_job(text))
    }

    pub(super) fn viewport_extension(&self) -> Extension {
        install_attachment(Attachment::LrViewport {
            default: self.config.clone(),
            explicit: self.explicit_viewport.clone(),
        })
    }

    pub(super) fn name(&self) -> &str {
        &self.config.name
    }

    pub(super) fn extension(&self) -> Extension {
        self.extension.clone()
    }

    pub(super) fn active_name(state: &EditorState, grammar: LrGrammar) -> Option<Arc<str>> {
        match active_support(&state.context()).expect("typed attached parser")? {
            Attachment::Lr(config)
            | Attachment::LrViewport {
                default: config, ..
            } if config.language() == grammar.language() => Some(Arc::clone(&config.name)),
            _ => None,
        }
    }

    pub(super) fn data_facet(&self) -> &'static LrDataFacet {
        self.config.grammar.data_facet()
    }

    pub(super) fn is_active_at(&self, state: &EditorState, position: usize, side: Assoc) -> bool {
        if let Some(config) = active_lr_viewport(&state.context()) {
            return config.language() == self.config.language()
                && state.text().is_char_boundary(position)
                && !splits_crlf(state.text().as_str(), position)
                && config.root_data_facet() == Some(self.data_facet());
        }
        if let Some(doc) = language_document(state) {
            return doc.root_facet_at(position, side) == Some(self.data_facet());
        }
        YamlFrontmatterDocument::state_snapshot(state).is_some_and(|snapshot| {
            snapshot
                .as_ref()
                .as_ref()
                .and_then(|doc| doc.body_facet_at(position, side))
                == Some(self.data_facet())
        })
    }

    pub(super) fn find_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        if active_lr_viewport(&state.context())
            .is_some_and(|config| config.language() == self.config.language())
        {
            return std::iter::once(0..state.text().len()).collect();
        }
        if let Some(doc) = language_document(state) {
            return doc.regions_with_facet(self.config.grammar.language(), self.data_facet());
        }
        YamlFrontmatterDocument::state_snapshot(state)
            .and_then(|snapshot| {
                let doc = snapshot.as_ref().as_ref()?;
                let body = doc.body_range();
                (doc.body_facet_at(body.start, Assoc::After) == Some(self.data_facet()))
                    .then_some(body)
            })
            .into_iter()
            .collect()
    }

    pub(super) fn parse_for_editor(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, ParseError> {
        self.parse_for_editor_with_lines(text, settings, true)
    }

    pub(super) fn parse_for_editor_with_lines(
        &self,
        text: Text,
        settings: StreamSettings,
        lone_cr_breaks: bool,
    ) -> Result<SupportedDocument, ParseError> {
        self.config.parse(text, settings, lone_cr_breaks)
    }

    pub(super) fn parse(&self, source: &str) -> Result<SyntaxTree, ParseError> {
        match self.config.grammar {
            LrGrammar::Cpp => cpp::parse_raw(source, self.config.strict),
            LrGrammar::Go => go::parse_raw(source, self.config.strict),
            LrGrammar::Java(top) => java::parse_raw(top, source, self.config.strict),
            LrGrammar::Json => json::parse_raw(source, self.config.strict),
            LrGrammar::Lezer => lezer_grammar::parse_raw(source, self.config.strict),
            LrGrammar::Rust => rust::parse_raw(source, self.config.strict),
            LrGrammar::Xml => xml::parse_raw(source, self.config.strict),
            LrGrammar::Yaml => yaml::parse_raw(source, self.config.strict),
        }
        .map(|tree| {
            tree.with_node_types(
                self.config.grammar.language(),
                self.config.node_types.clone(),
            )
        })
    }
}

fn language_document(state: &EditorState) -> Option<Arc<SupportedDocument>> {
    if active_support(&state.context())
        .expect("typed attached parser")
        .is_some()
    {
        attached_language_snapshot(state)
    } else {
        markdown_snapshot(state)
    }
}
