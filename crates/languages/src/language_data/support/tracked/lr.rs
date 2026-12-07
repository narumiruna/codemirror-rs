use std::{ops::Range, sync::Arc};

use crate::{
    Assoc, ChangeDesc, EditorState, Extension, Text,
    language::{
        LanguageData, StreamSettings, cpp,
        editor_line_policy::EditorLinePolicy,
        go, java, json,
        lezer::{LrParseJob, NodePropSource, NodeType, NodeTypes, ParseError, SyntaxTree},
        lezer_grammar,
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
        line_policy: EditorLinePolicy,
    ) -> Result<NativeSyntax, ParseError> {
        use {
            cpp::CppDocument, go::GoDocument, java::JavaDocument, json::JsonDocument,
            lezer_grammar::LezerDocument, rust::RustDocument, xml::XmlDocument, yaml::YamlDocument,
        };
        let lone_cr_breaks = line_policy.lone_cr_breaks();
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
                LezerDocument::parse_editor(text, strict, line_policy)?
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
    line_policy: EditorLinePolicy,
}

impl LrConfig {
    pub(crate) fn language(&self) -> crate::language_data::NativeLanguage {
        self.grammar.language()
    }

    pub(crate) fn line_policy(&self) -> EditorLinePolicy {
        self.line_policy
    }

    pub(crate) fn lone_cr_breaks(&self) -> bool {
        self.line_policy.lone_cr_breaks()
    }

    pub(crate) fn rebind_viewport_job(
        &self,
        job: &mut LrParseJob,
        text: &Text,
        changes: &ChangeDesc,
    ) -> bool {
        match self.grammar {
            LrGrammar::Yaml => yaml::YamlParseJob::rebind_viewport_tail(job, text, changes),
            _ => job.rebind_unread_editor_tail(text, changes),
        }
    }

    pub(crate) fn viewport_job(&self, text: Text) -> LrParseJob {
        let rows = self.node_types.clone();
        let lone_cr_breaks = self.lone_cr_breaks();
        match self.grammar {
            LrGrammar::Json => {
                json::JsonParseJob::with_config(text, rows, self.strict, lone_cr_breaks).0
            }
            LrGrammar::Lezer => {
                lezer_grammar::LezerParseJob::viewport(text, rows, self.strict, self.line_policy)
            }
            LrGrammar::Xml => xml::XmlParseJob::viewport(text, rows, self.strict, self.line_policy),
            LrGrammar::Yaml => {
                yaml::YamlParseJob::configured(text, rows, self.strict, lone_cr_breaks).0
            }
            LrGrammar::Rust => {
                rust::RustParseJob::viewport(text, rows, self.strict, self.line_policy)
            }
            LrGrammar::Go => go::GoParseJob::configured(text, rows, self.strict, lone_cr_breaks).0,
            LrGrammar::Cpp => {
                cpp::CppParseJob::configured(text, rows, self.strict, lone_cr_breaks).0
            }
            LrGrammar::Java(top) => {
                java::JavaParseJob::viewport(text, top, rows, self.strict, self.line_policy)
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
        if !state.text().is_char_boundary(at) || state.text().splits_raw_crlf(at) {
            return Vec::new();
        }
        self.root_data_facet()
            .map_or_else(Vec::new, |facet| facet.read(state))
    }

    pub(super) fn parse(
        &self,
        text: Text,
        settings: StreamSettings,
        line_policy: EditorLinePolicy,
    ) -> Result<SupportedDocument, ParseError> {
        let syntax = self
            .grammar
            .parse_editor(text, self.strict, &self.node_types, line_policy)?;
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
    explicit_lf_viewport: Option<Arc<LrConfig>>,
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
            line_policy: EditorLinePolicy::Default,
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
                line_policy: EditorLinePolicy::Explicit,
                ..config.clone()
            })
        });
        let explicit_lf_viewport = (config.grammar == LrGrammar::Lezer).then(|| {
            Arc::new(LrConfig {
                line_policy: EditorLinePolicy::ExplicitLf,
                ..config.clone()
            })
        });
        let config = Arc::new(config);
        let extension = install_attachment(Attachment::Lr(Arc::clone(&config)));
        Self {
            config,
            explicit_viewport,
            explicit_lf_viewport,
            extension,
        }
    }

    pub(super) fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        self.configure_grammar(self.grammar(), strict, name)
    }

    pub(super) fn is_strict(&self) -> bool {
        self.config.strict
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

    pub(super) fn json_unit_parse_job(&self, units: Vec<u16>) -> json::JsonUnitParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Json);
        json::JsonUnitParseJob::with_config(
            units,
            self.config.node_types.clone(),
            self.config.strict,
        )
    }

    pub(super) fn json_unit_ranged_job(
        &self,
        source: Vec<u16>,
        ranges: &[Range<usize>],
    ) -> Result<json::JsonUnitParseJob, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Json);
        json::JsonUnitParseJob::with_ranges(
            source,
            ranges,
            self.config.node_types.clone(),
            self.config.strict,
        )
    }

    pub(super) fn lezer_parse_job(&self, text: Text) -> Option<lezer_grammar::LezerParseJob> {
        debug_assert!(self.config.grammar == LrGrammar::Lezer);
        Some(lezer_grammar::LezerParseJob::with_config(
            text,
            self.config.node_types.clone(),
            self.config.strict,
            self.config.line_policy,
        ))
    }

    pub(super) fn mount_rows(&self) -> NodeTypes {
        self.config.node_types.clone()
    }

    pub(super) fn go_mounted_job(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
        fragments: &[crate::language::BodyFragment<'_>],
    ) -> Result<crate::language::lezer::LrUnitParseJob, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Go);
        go::GoUnitParseJob::mounted(
            source,
            ranges,
            self.config.node_types.clone(),
            self.config.strict,
            fragments,
        )
    }

    pub(super) fn lezer_unit_parse_job(
        &self,
        source: Vec<u16>,
    ) -> lezer_grammar::LezerUnitParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Lezer);
        lezer_grammar::LezerUnitParseJob::with_config(
            source,
            self.config.node_types.clone(),
            self.config.strict,
        )
    }

    pub(super) fn xml_parse_job(&self, text: Text) -> xml::XmlParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Xml);
        xml::XmlParseJob::configured(
            text,
            self.config.node_types.clone(),
            self.config.strict,
            self.config.lone_cr_breaks(),
        )
    }

    pub(super) fn xml_mount_config(&self) -> (NodeTypes, bool) {
        (self.config.node_types.clone(), self.config.strict)
    }

    pub(super) fn xml_unit_parse_job(&self, source: Vec<u16>) -> xml::XmlUnitParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Xml);
        xml::XmlUnitParseJob::configured(source, self.config.node_types.clone(), self.config.strict)
    }

    pub(super) fn yaml_parse_job(&self, text: Text) -> yaml::YamlParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Yaml);
        yaml::YamlParseJob(self.config.viewport_job(text))
    }

    pub(super) fn yaml_unit_parse_job(&self, source: Vec<u16>) -> yaml::YamlUnitParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Yaml);
        yaml::YamlUnitParseJob::configured(
            source,
            self.config.node_types.clone(),
            self.config.strict,
        )
    }

    pub(super) fn rust_parse_job(&self, text: Text) -> rust::RustParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Rust);
        rust::RustParseJob::configured(
            text,
            self.config.node_types.clone(),
            self.config.strict,
            self.config.lone_cr_breaks(),
        )
    }

    pub(super) fn rust_job_rows(&self) -> NodeTypes {
        debug_assert!(self.config.grammar == LrGrammar::Rust);
        self.config.node_types.clone()
    }

    pub(super) fn go_parse_job(&self, text: Text) -> go::GoParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Go);
        go::GoParseJob(self.config.viewport_job(text))
    }

    pub(super) fn go_unit_parse_job(&self, source: Vec<u16>) -> go::GoUnitParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Go);
        go::GoUnitParseJob::configured(source, self.config.node_types.clone(), self.config.strict)
    }

    pub(super) fn cpp_parse_job(&self, text: Text) -> cpp::CppParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Cpp);
        cpp::CppParseJob(self.config.viewport_job(text))
    }

    pub(super) fn cpp_unit_parse_job(&self, source: Vec<u16>) -> cpp::CppUnitParseJob {
        debug_assert!(self.config.grammar == LrGrammar::Cpp);
        cpp::CppUnitParseJob::configured(source, self.config.node_types.clone(), self.config.strict)
    }

    pub(super) fn java_parse_job(&self, text: Text) -> java::JavaParseJob {
        debug_assert!(matches!(self.config.grammar, LrGrammar::Java(_)));
        java::JavaParseJob(self.config.viewport_job(text))
    }

    pub(super) fn java_unit_parse_job(&self, source: Vec<u16>) -> java::JavaUnitParseJob {
        let LrGrammar::Java(top) = self.config.grammar else {
            unreachable!("Java handle")
        };
        java::JavaUnitParseJob::configured(
            source,
            top,
            self.config.node_types.clone(),
            self.config.strict,
        )
    }

    pub(super) fn viewport_extension(&self) -> Extension {
        install_attachment(Attachment::LrViewport {
            default: self.config.clone(),
            explicit: self.explicit_viewport.clone(),
            explicit_lf: self.explicit_lf_viewport.clone(),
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
                && !state.text().splits_raw_crlf(position)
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

    pub(super) fn find_pinned_json_regions(&self, state: &EditorState) -> Vec<Range<usize>> {
        debug_assert!(self.config.grammar == LrGrammar::Json);
        language_document(state)
            .and_then(|doc| doc.projected_json_envelopes(self.data_facet()))
            .unwrap_or_else(|| self.find_regions(state))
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
        self.parse_for_editor_with_policy(
            text,
            settings,
            EditorLinePolicy::from_lone_cr_breaks(lone_cr_breaks),
        )
    }

    pub(super) fn parse_for_editor_with_policy(
        &self,
        text: Text,
        settings: StreamSettings,
        line_policy: EditorLinePolicy,
    ) -> Result<SupportedDocument, ParseError> {
        self.config.parse(text, settings, line_policy)
    }

    pub(super) fn parse_json_units(
        &self,
        source: &[u16],
        ranges: Option<&[Range<usize>]>,
    ) -> Result<SyntaxTree, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Json);
        let tree = match ranges {
            Some(ranges) => json::parse_raw_utf16_ranges(source, ranges, self.config.strict),
            None => json::parse_raw_utf16(source, self.config.strict),
        };
        tree.map(|tree| self.configure_tree(tree))
    }

    pub(super) fn parse_cpp_units(
        &self,
        source: &[u16],
        ranges: Option<&[Range<usize>]>,
    ) -> Result<SyntaxTree, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Cpp);
        let tree = match ranges {
            Some(ranges) => cpp::parse_raw_utf16_ranges(source, ranges, self.config.strict),
            None => cpp::parse_raw_utf16(source, self.config.strict),
        };
        tree.map(|tree| self.configure_tree(tree))
    }

    pub(super) fn parse_go_units(
        &self,
        source: &[u16],
        ranges: Option<&[Range<usize>]>,
    ) -> Result<SyntaxTree, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Go);
        let tree = match ranges {
            Some(ranges) => go::parse_raw_utf16_ranges(source, ranges, self.config.strict),
            None => go::parse_raw_utf16(source, self.config.strict),
        };
        tree.map(|tree| self.configure_tree(tree))
    }

    pub(super) fn parse_java_units(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        let LrGrammar::Java(top) = self.config.grammar else {
            unreachable!("a Java handle always selects a Java top rule");
        };
        java::parse_raw_utf16(top, source, self.config.strict).map(|tree| self.configure_tree(tree))
    }

    pub(super) fn parse_lezer_units(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Lezer);
        lezer_grammar::parse_raw_utf16(source, self.config.strict)
            .map(|tree| self.configure_tree(tree))
    }

    pub(super) fn parse_rust_units(
        &self,
        source: &[u16],
        ranges: Option<&[Range<usize>]>,
    ) -> Result<SyntaxTree, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Rust);
        let tree = match ranges {
            Some(ranges) => rust::parse_raw_utf16_ranges(source, ranges, self.config.strict),
            None => rust::parse_raw_utf16(source, self.config.strict),
        };
        tree.map(|tree| self.configure_tree(tree))
    }

    pub(super) fn parse_xml_units(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Xml);
        xml::parse_raw_utf16(source, self.config.strict).map(|tree| self.configure_tree(tree))
    }

    pub(super) fn parse_yaml_units(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        debug_assert!(self.config.grammar == LrGrammar::Yaml);
        yaml::parse_raw_utf16(source, self.config.strict).map(|tree| self.configure_tree(tree))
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
        .map(|tree| self.configure_tree(tree))
    }

    pub(super) fn configure_tree(&self, tree: SyntaxTree) -> SyntaxTree {
        tree.with_node_types(
            self.config.grammar.language(),
            self.config.node_types.clone(),
        )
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
