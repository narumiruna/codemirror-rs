use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, EditError,
    language::{
        angular::{AngularUnitSyntax, angular_syntax_utf16},
        brackets::{BracketDirection, BracketMates, named_sibling},
        cpp::CppUnitSyntax,
        css::CssUnitSyntax,
        go::GoUnitSyntax,
        html::HtmlUnitSyntax,
        java::JavaUnitSyntax,
        javascript::JavascriptUnitSyntax,
        less::LessUnitSyntax,
        lezer_grammar::LezerUnitSyntax,
        markdown::MarkdownUnitSyntax,
        php::PhpUnitSyntax,
        python::PythonUnitSyntax,
        rust::RustUnitSyntax,
        sass::SassUnitSyntax,
        sql::SqlUnitSyntax,
        template_units::TemplateUnitSyntax,
        unit_language::{self, UnitSyntax},
        utf16::{
            BracketConfig, BracketMatch, BracketSyntax, bracket_syntax_provider,
            match_brackets_with,
        },
        vue::VueUnitSyntax,
        wast::WastUnitSyntax,
        xml::XmlUnitSyntax,
        yaml::{
            YamlUnitSyntax,
            frontmatter_language::utf16::{YamlUnitFrontmatter, yaml_frontmatter_syntax_utf16},
        },
    },
    utf16::{EditorState, Extension},
};

use super::{CLOSED_BY, NodeProp, NodeType, OPENED_BY, SyntaxNode, SyntaxTree, UnitNode};

/// Select the part of a lossless LR delimiter to test and highlight.
pub type LrUnitBracketHandle =
    Arc<dyn for<'a> Fn(SyntaxNode<'a>) -> Option<SyntaxNode<'a>> + Send + Sync>;

/// Optional handle for an LR delimiter in a lossless editor, including direct
/// YAML front matter mounts. In a mount, selectors see mount-local positions.
/// The selector can omit the handle. Its result must belong to the current tree.
/// Without either handle property, use the full node range. Standalone JSON
/// uses its [own property](crate::language::json::UNIT_BRACKET_MATCHING_HANDLE).
/// Byte matching is unchanged.
pub static UNIT_BRACKET_MATCHING_HANDLE: LazyLock<NodeProp<Option<LrUnitBracketHandle>>> =
    LazyLock::new(NodeProp::new);

/// A delimiter and its borrowed ancestor path in the active unit tree.
#[derive(Clone, Copy)]
pub struct LrUnitBracketContext<'tree, 'path> {
    node: SyntaxNode<'tree>,
    ancestors: &'path [SyntaxNode<'tree>],
}

impl<'tree, 'path> LrUnitBracketContext<'tree, 'path> {
    pub fn node(self) -> SyntaxNode<'tree> {
        self.node
    }

    pub fn parent(self) -> Option<SyntaxNode<'tree>> {
        self.ancestors.last().copied()
    }

    /// Ancestors in root-to-parent order. In a mount, the path starts at the
    /// mounted root. The delimiter is not included.
    pub fn ancestors(self) -> &'path [SyntaxNode<'tree>] {
        self.ancestors
    }
}

/// Select a delimiter handle with access to its ancestors.
pub type LrUnitBracketContextHandle = Arc<
    dyn for<'tree, 'path> Fn(LrUnitBracketContext<'tree, 'path>) -> Option<SyntaxNode<'tree>>
        + Send
        + Sync,
>;

/// Optional context-aware selector for a lossless LR delimiter. When set,
/// this takes priority over [`UNIT_BRACKET_MATCHING_HANDLE`]. A selector can
/// omit the handle. Its result must belong to the current tree.
pub static UNIT_BRACKET_MATCHING_CONTEXT_HANDLE: LazyLock<
    NodeProp<Option<LrUnitBracketContextHandle>>,
> = LazyLock::new(NodeProp::new);

pub(in crate::language) fn unit_bracket_provider() -> Extension {
    static PROVIDER: LazyLock<Extension> = LazyLock::new(|| {
        bracket_syntax_provider(|state| {
            if let Some(wrapper) =
                yaml_frontmatter_syntax_utf16(state).expect("resolved front matter syntax")
            {
                return Some(wrapper as Arc<dyn BracketSyntax>);
            }
            if let Some(angular) =
                angular_syntax_utf16(state).expect("resolved Angular unit syntax")
            {
                return Some(angular as Arc<dyn BracketSyntax>);
            }
            match unit_language::syntax(state).expect("resolved LR unit syntax") {
                Some(UnitSyntax::Cpp(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Css(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Go(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Html(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Java(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Javascript(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Less(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Lezer(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Php(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Python(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Rust(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Sass(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Sql(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Vue(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Wast(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Xml(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Yaml(syntax)) => Some(syntax as Arc<dyn BracketSyntax>),
                Some(UnitSyntax::Template(syntax)) if syntax.has_html_services() => {
                    Some(syntax as Arc<dyn BracketSyntax>)
                }
                // JSON has its own provider. Bare templates use the plain scan.
                Some(UnitSyntax::Json(_) | UnitSyntax::Template(_)) | None => None,
            }
        })
    });
    PROVIDER.clone()
}

impl BracketSyntax for AngularUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_root(UnitNode::angular(self), state, pos, side, config)
    }
}

impl BracketSyntax for CppUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for CssUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for GoUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for HtmlUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_root(UnitNode::html(self), state, pos, side, config)
    }
}

impl BracketSyntax for JavaUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for JavascriptUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for LessUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for LezerUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for PhpUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_root(UnitNode::php(self), state, pos, side, config)
    }
}

impl BracketSyntax for PythonUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for RustUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for SassUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for SqlUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for TemplateUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_root(UnitNode::template(self), state, pos, side, config)
    }
}

impl BracketSyntax for VueUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_root(UnitNode::vue(self), state, pos, side, config)
    }
}

impl BracketSyntax for WastUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for XmlUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for YamlUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_tree(self.tree(), state, pos, side, config)
    }
}

impl BracketSyntax for YamlUnitFrontmatter {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        match_unit_root(UnitNode::frontmatter(self), state, pos, side, config)
    }
}

impl BracketSyntax for MarkdownUnitSyntax {
    fn match_brackets(
        &self,
        state: &EditorState,
        pos: usize,
        side: Assoc,
        config: BracketConfig<'_>,
    ) -> Result<Option<BracketMatch>, EditError> {
        let mounted = |at, side| self.mounted_root_at(at, Some(side));
        if let Some(root) = mounted(pos, side) {
            return match_unit_root_with(root, state, pos, side, config, |at| {
                mounted(at, Assoc::After).map(|root| plain_candidate(root, at))
            });
        }
        // A gap belongs to Markdown, even when a node in an overlay spans it.
        let start = self.path(pos, side).last();
        match_brackets_with(state, pos, side, config, |at| {
            mounted(at, Assoc::After).is_none() && self.path(at, Assoc::After).last() == start
        })
    }
}

fn match_unit_tree(
    tree: &SyntaxTree,
    state: &EditorState,
    pos: usize,
    side: Assoc,
    config: BracketConfig<'_>,
) -> Result<Option<BracketMatch>, EditError> {
    // A whole-document attachment owns its unparsed tail. Resolve there to
    // the published root row for the plain scan, without parsing more text.
    match_root_in_document(UnitNode::unmounted(tree.root()), state, pos, side, config)
}

fn match_unit_root(
    root: UnitNode<'_>,
    state: &EditorState,
    pos: usize,
    side: Assoc,
    config: BracketConfig<'_>,
) -> Result<Option<BracketMatch>, EditError> {
    if pos > root.range().end {
        return Ok(None);
    }
    match_root_in_document(root, state, pos, side, config)
}

fn match_root_in_document(
    root: UnitNode<'_>,
    state: &EditorState,
    pos: usize,
    side: Assoc,
    config: BracketConfig<'_>,
) -> Result<Option<BracketMatch>, EditError> {
    match_unit_root_with(root, state, pos, side, config, |at| {
        Some(plain_candidate(root, at))
    })
}

fn match_unit_root_with<'a>(
    root: UnitNode<'a>,
    state: &EditorState,
    pos: usize,
    side: Assoc,
    config: BracketConfig<'_>,
    mut candidate: impl FnMut(usize) -> Option<SyntaxNode<'a>>,
) -> Result<Option<BracketMatch>, EditError> {
    let direction = match side {
        Assoc::After => BracketDirection::Forward,
        Assoc::Before => BracketDirection::Backward,
    };
    let pairs = if config.brackets.is_empty() {
        BracketConfig::default().brackets
    } else {
        config.brackets
    };

    // Unit nodes have no parent links. Save just the path for the marked scan.
    let mut path =
        std::iter::successors(Some(root), |&node| node.enter(pos, Some(side))).collect::<Vec<_>>();
    let start_node = path.last().expect("path starts at root").syntax();
    while let Some(token) = path.pop() {
        let range = token.range();
        let Some(expected) = mates(token.syntax(), direction, pairs).filter(|_| !range.is_empty())
        else {
            continue;
        };
        let Some(start) = handle(token, &path).filter(|handle| contains(handle, pos, side)) else {
            continue;
        };
        let found = named_sibling(
            &range,
            direction,
            expected,
            path.last().into_iter().flat_map(|node| node.children()),
            |sibling| {
                (
                    sibling.range(),
                    sibling.syntax().node_type().map_or("", NodeType::name),
                )
            },
            |sibling, scan| mates(sibling.syntax(), scan, pairs).is_some(),
        );
        return Ok(Some(BracketMatch {
            start,
            end: found.and_then(|(node, matched)| {
                handle(node, &path).filter(|range| matched || !range.is_empty())
            }),
            matched: found.is_some_and(|(_, matched)| matched),
        }));
    }
    match_brackets_with(state, pos, side, config, |at| {
        let Some(candidate) = candidate(at) else {
            return false;
        };
        // The pin compares row identity, so separate mounts can share a type.
        match (start_node.node_type(), candidate.node_type()) {
            (Some(start), Some(next)) => std::ptr::eq(start, next),
            (None, None) => {
                start_node.same_tree(candidate) && start_node.term() == candidate.term()
            }
            _ => false,
        }
    })
}

fn plain_candidate(mut root: UnitNode<'_>, at: usize) -> SyntaxNode<'_> {
    // Resolve candidates forward, even in a backward scan.
    while let Some(child) = root.enter(at, Some(Assoc::After)) {
        root = child;
    }
    root.syntax()
}

fn handle<'tree>(token: UnitNode<'tree>, ancestors: &[UnitNode<'tree>]) -> Option<Range<usize>> {
    let node = token.syntax();
    let selected = if let Some(Some(select)) = node.prop(&UNIT_BRACKET_MATCHING_CONTEXT_HANDLE) {
        let ancestors: Vec<_> = ancestors
            .iter()
            .map(|ancestor| ancestor.syntax())
            .filter(|ancestor| node.same_tree(*ancestor))
            .collect();
        select(LrUnitBracketContext {
            node,
            ancestors: &ancestors,
        })?
    } else if let Some(Some(select)) = node.prop(&UNIT_BRACKET_MATCHING_HANDLE) {
        select(node)?
    } else {
        node
    };
    node.same_tree(selected)
        .then(|| token.project(selected.range()))
}

fn contains(range: &Range<usize>, pos: usize, side: Assoc) -> bool {
    match side {
        Assoc::After => range.contains(&pos),
        Assoc::Before => range.start < pos && pos <= range.end,
    }
}

fn mates<'a>(
    node: SyntaxNode<'a>,
    direction: BracketDirection,
    pairs: &[u16],
) -> Option<BracketMates<'a>> {
    let forward = direction == BracketDirection::Forward;
    let key = if forward { &*CLOSED_BY } else { &*OPENED_BY };
    if let Some(names) = node.prop(key) {
        return Some(BracketMates::Configured(names));
    }
    let mut units = node.name().encode_utf16();
    let unit = units.next()?;
    if units.next().is_some() {
        return None;
    }
    let index = pairs.iter().position(|&pair| pair == unit)?;
    (index.is_multiple_of(2) == forward).then(|| BracketMates::Unit(pairs.get(index ^ 1).copied()))
}
