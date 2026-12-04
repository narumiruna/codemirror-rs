use std::sync::{Arc, LazyLock};

use codemirror_commands::utf16::CommentTokens as UnitCommentTokens;

use crate::{
    Assoc, EditorState,
    commands::CommentTokens,
    language::{LanguageData, lezer::SyntaxTree},
    language_data::CloseBracketData,
};

use super::{
    BLOCK_COMMENT, CLOSE_BRACKETS, LINE_COMMENT, Node, SUBLANGUAGES, WastDocument, WastNode,
    WastNodeType, WastNodeTypes, parser,
};

pub use crate::language::lezer::LanguageFacet as WastDataFacet;

pub(crate) fn stock_data_facet() -> &'static WastDataFacet {
    static STOCK: LazyLock<WastDataFacet> = LazyLock::new(|| {
        WastDataFacet::with_utf16_default(Some(stock_data()), Some(stock_unit_data()))
    });
    &STOCK
}

/// How a matched sublanguage contributes its data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WastSublanguageMode {
    /// Put the sublanguage entries before the root entries.
    Extend,
    /// Return only the sublanguage entries, even if the facet is empty.
    Replace,
}

type SublanguageTest = dyn Fn(WastNode<'_>, &EditorState) -> bool + Send + Sync;

/// One positional data rule for a WAST root. The predicate receives the
/// resolved WAST node and the current state. Markdown uses CodeMirror's
/// mounted query offset and exposes node ranges in host bytes. This changes
/// data, not syntax, presence, edit ownership, or mounts.
#[derive(Clone)]
pub struct WastSublanguage {
    mode: WastSublanguageMode,
    facet: WastDataFacet,
    test: Arc<SublanguageTest>,
}

impl WastSublanguage {
    pub fn new(
        mode: WastSublanguageMode,
        facet: WastDataFacet,
        test: impl Fn(WastNode<'_>, &EditorState) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            mode,
            facet,
            test: Arc::new(test),
        }
    }
}

impl WastDocument {
    pub(crate) fn configured_data_at(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Vec<Arc<LanguageData>> {
        let root = self.root();
        root.node_type()
            .configured_data_at(state, || Some(root.resolve_at(position, Some(side))))
    }

    pub(in crate::language) fn configured_data_in_body(
        &self,
        state: &EditorState,
        origin: usize,
        side: Assoc,
        position: impl FnOnce() -> Option<usize>,
    ) -> Vec<Arc<LanguageData>> {
        let root = WastNode {
            coordinates: super::Coordinates::Linear(origin),
            ..self.root()
        };
        root.node_type()
            .configured_data_at(state, || Some(root.resolve_at(position()?, Some(side))))
    }

    pub(crate) fn configured_data_in_markdown(
        &self,
        state: &EditorState,
        map: super::MarkdownSourceMap<'_>,
        position: impl FnOnce() -> usize,
        side: Assoc,
    ) -> Vec<Arc<LanguageData>> {
        let root = self.root().in_markdown(map);
        root.node_type()
            .configured_data_at(state, || Some(root.resolve_at(position(), Some(side))))
    }
}

pub(super) trait WastNodeData {
    fn configured_data_at<'a>(
        &self,
        state: &EditorState,
        resolve: impl FnOnce() -> Option<WastNode<'a>>,
    ) -> Vec<Arc<LanguageData>>;
}

impl WastNodeData for WastNodeType {
    fn configured_data_at<'a>(
        &self,
        state: &EditorState,
        resolve: impl FnOnce() -> Option<WastNode<'a>>,
    ) -> Vec<Arc<LanguageData>> {
        let Some(facet) = self.data_facet() else {
            return Vec::new();
        };
        let base = facet.read(state);
        let Some(rules) = self.prop(&SUBLANGUAGES).filter(|rules| !rules.is_empty()) else {
            return base;
        };
        let Some(node) = resolve() else {
            return base;
        };
        let Some(rule) = rules.iter().find(|rule| (rule.test)(node, state)) else {
            return base;
        };
        let mut selected = rule.facet.read(state);
        if rule.mode == WastSublanguageMode::Extend {
            selected.extend(base);
        }
        selected
    }
}

/// Indexed nodes for indentation and data callbacks on a published tree.
pub(crate) struct WastDataNodes {
    nodes: Vec<Node>,
    node_types: WastNodeTypes,
}

impl WastDataNodes {
    pub(crate) fn new(tree: &SyntaxTree) -> Self {
        Self {
            nodes: parser::convert(tree, core::convert::identity),
            node_types: WastNodeTypes(
                tree.configured_node_types()
                    .expect("viewport WAST node types")
                    .clone(),
            ),
        }
    }

    pub(super) fn root(&self) -> WastNode<'_> {
        WastNode {
            nodes: &self.nodes,
            node_types: &self.node_types,
            id: 0,
            coordinates: super::Coordinates::Linear(0),
        }
    }

    pub(crate) fn resolve_at(&self, position: usize, side: Assoc) -> WastNode<'_> {
        self.root().resolve_at(position, Some(side))
    }
}

fn stock_unit_data() -> LanguageData {
    let units = |token: &str| token.encode_utf16().collect();
    LanguageData::default()
        .with(
            "commentTokens",
            UnitCommentTokens {
                line: Some(units(LINE_COMMENT)),
                block: Some((units(BLOCK_COMMENT.0), units(BLOCK_COMMENT.1))),
            },
        )
        .with(
            "closeBrackets",
            crate::autocomplete::brackets::utf16::CloseBracketData {
                brackets: Some(CLOSE_BRACKETS.map(|ch| vec![ch as u16]).into()),
                ..Default::default()
            },
        )
}

fn stock_data() -> LanguageData {
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(LINE_COMMENT),
                block: Some(BLOCK_COMMENT),
            },
        )
        .with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(&["(", "\""]),
                ..Default::default()
            },
        )
}
