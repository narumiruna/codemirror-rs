use std::ops::Range;

use crate::{
    Assoc,
    language::{
        cpp, go,
        html::HtmlDocument,
        java, json,
        lezer::{NodeType, NodeTypes},
        lezer_grammar, rust, xml, yaml,
    },
};

use super::{
    LrGrammar, NativeLanguage, NativeSyntax, SupportedDocument,
    projection::HtmlProjection,
    route::{Grammar, Site},
};

pub use crate::language::lezer::LanguageFacet as LrDataFacet;

impl LrGrammar {
    pub(super) fn language(self) -> NativeLanguage {
        match self {
            Self::Cpp => NativeLanguage::Cpp,
            Self::Go => NativeLanguage::Go,
            Self::Java(_) => NativeLanguage::Java,
            Self::Json => NativeLanguage::Json,
            Self::Lezer => NativeLanguage::LezerGrammar,
            Self::Rust => NativeLanguage::Rust,
            Self::Xml => NativeLanguage::Xml,
            Self::Yaml => NativeLanguage::Yaml,
        }
    }

    pub(super) fn data_facet(self) -> &'static LrDataFacet {
        match self {
            Self::Cpp => cpp::stock_data_facet(),
            Self::Go => go::stock_data_facet(),
            Self::Java(_) => java::stock_data_facet(),
            Self::Json => json::stock_data_facet(),
            Self::Lezer => lezer_grammar::stock_data_facet(),
            Self::Rust => rust::stock_data_facet(),
            Self::Xml => xml::stock_data_facet(),
            Self::Yaml => yaml::stock_data_facet(),
        }
    }

    pub(super) fn node_types(self) -> &'static NodeTypes {
        match self {
            Self::Cpp => cpp::stock_node_types(),
            Self::Go => go::stock_node_types(),
            Self::Java(_) => java::stock_node_types(),
            Self::Json => json::stock_node_types(),
            Self::Lezer => lezer_grammar::stock_node_types(),
            Self::Rust => rust::stock_node_types(),
            Self::Xml => xml::stock_node_types(),
            Self::Yaml => yaml::stock_node_types(),
        }
    }
}

impl NativeSyntax {
    pub(super) fn lr_root_type(&self) -> Option<&NodeType> {
        match self {
            Self::Cpp(doc) => Some(doc.root().node_type()),
            Self::Java(doc) => doc.node_type(doc.root().term()),
            Self::Json(doc) => Some(doc.root().node_type()),
            Self::LezerGrammar(doc) => doc.root().node_type(),
            Self::Rust(doc) => doc.root().node_type(),
            Self::Wast(doc) => Some(doc.root().node_type()),
            Self::Xml(doc) => doc.root().node_type(),
            Self::Yaml(doc) => Some(doc.data_root_type()),
            _ => None,
        }
    }

    fn data_root_type(&self) -> Option<&NodeType> {
        // Go uses its configured row when present and the stock row otherwise.
        // Keep this separate from syntax-service routing.
        match self {
            Self::Go(doc) => Some(doc.root().node_type()),
            _ => self.lr_root_type(),
        }
    }
}

impl<'a> Site<'a> {
    pub(super) fn data_root_type(&self) -> Option<&'a NodeType> {
        match self.grammar {
            Grammar::Native(syntax) => syntax.data_root_type(),
            Grammar::Json(doc) => Some(doc.root().node_type()),
            _ => None,
        }
    }
}

impl SupportedDocument {
    pub(crate) fn root_facet_at(&self, position: usize, side: Assoc) -> Option<&LrDataFacet> {
        if let Some(facet) = self.html_json_facet_at(position, side) {
            return Some(facet);
        }
        let site = self.markdown_presence_site(position, side)?;
        if let Some(facet) = site.language.stylesheet_data_facet() {
            return (!self.text().splits_raw_crlf(position)).then_some(facet);
        }
        if (matches!(site.grammar, Grammar::Json(_))
            || matches!(
                site.language,
                NativeLanguage::Cpp
                    | NativeLanguage::Java
                    | NativeLanguage::Rust
                    | NativeLanguage::Xml
                    | NativeLanguage::Yaml
            ))
            && self.text().splits_raw_crlf(position)
        {
            return None;
        }
        site.data_root_type()?.data_facet()
    }

    pub(super) fn projected_json_envelopes(
        &self,
        facet: &LrDataFacet,
    ) -> Option<Vec<Range<usize>>> {
        let html = HtmlProjection::new(self.syntax())?;
        Some(
            html_json_ranges(html.document, facet)
                .map(|range| {
                    if range.is_empty() {
                        let at = html.source_boundary(range.start, Assoc::Before);
                        at..at
                    } else {
                        html.source_boundary(range.start, Assoc::After)
                            ..html.source_boundary(range.end, Assoc::After)
                    }
                })
                .collect(),
        )
    }

    pub(super) fn regions_with_facet(
        &self,
        language: NativeLanguage,
        facet: &LrDataFacet,
    ) -> Vec<Range<usize>> {
        if self.language == language {
            return std::iter::once(0..self.text().len()).collect();
        }
        if let NativeSyntax::Html(doc) = self.syntax() {
            return html_json_ranges(doc, facet).collect();
        }
        if let Some(html) = HtmlProjection::new(self.syntax()) {
            return html_json_ranges(html.document, facet)
                .flat_map(|range| html.source_ranges(range))
                .collect();
        }
        self.markdown_mounts
            .iter()
            .filter(|mount| {
                mount
                    .syntax()
                    .data_root_type()
                    .and_then(NodeType::data_facet)
                    == Some(facet)
            })
            .flat_map(super::MarkdownMount::source_ranges)
            .collect()
    }
}

fn html_json_ranges<'a>(
    doc: &'a HtmlDocument,
    facet: &'a LrDataFacet,
) -> impl Iterator<Item = Range<usize>> + 'a {
    doc.mounts()
        .iter()
        .filter(move |mount| mount.json_data_facet() == Some(facet))
        .map(|mount| mount.range())
}
