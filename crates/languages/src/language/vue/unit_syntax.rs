use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        HighlightTag,
        html::{HtmlLanguage, HtmlOptions, HtmlUnitMount, HtmlUnitSyntax, html_language},
        javascript::{JavascriptTop, LocalScopes, javascript_language},
        lezer::{
            ISOLATE, Isolation, LanguageFacet, NodeTypes, ParseError, SyntaxNode, SyntaxTree,
            UnitNode, fold_unit_node, style_tags, unit_bracket_provider, unit_indent,
        },
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        },
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, StateContext, StateField, Text},
};

use super::{CLOSE_BRACKETS, VueExpressionKind, VueTop, parse_raw_utf16, tables};

const KIND: NativeLanguage = NativeLanguage::Vue;

/// Attach synchronous stock Vue syntax. Only the winning unit language parses.
/// Edits reparse from scratch. Stored line breaks contribute one LF each.
/// The mounted tree supplies positional language data, highlights, indentation,
/// folding, bracket matching and syntax selection.
/// It does not install completion sources or input handlers.
pub fn vue_utf16_extension() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            unit_language::register(KIND, Some(html_language().data_facet())),
            unit_language::metadata_provider(),
            fold_syntax_provider(|state| {
                vue_syntax_utf16(state)
                    .expect("resolved Vue unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            }),
            indent_syntax_provider(|state| {
                vue_syntax_utf16(state)
                    .expect("resolved Vue unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            }),
            unit_bracket_provider(),
        ])
    });
    EXTENSION.clone()
}

static SYNTAX: LazyLock<StateField<Option<Arc<VueUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        parse_active,
        |previous: &Option<Arc<VueUnitSyntax>>, update| {
            let state = update.state();
            if update.changes().is_empty()
                && unit_language::is_active(state, KIND)?
                && let Some(previous) = previous
            {
                return Ok(Some(previous.clone()));
            }
            parse_active(state)
        },
    )
});

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

fn parse_active(
    state: &StateContext<'_>,
) -> Result<Option<Arc<VueUnitSyntax>>, ConfigurationError> {
    if !unit_language::is_active(state, KIND)? {
        return Ok(None);
    }
    VueUnitSyntax::parse(state.text()).map(Arc::new).map(Some)
}

/// Read the published Vue snapshot without parsing. Return `None` if Vue is inactive.
pub fn vue_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<VueUnitSyntax>>, ConfigurationError> {
    syntax_in_context(&state.context())
}

pub(in crate::language) fn syntax_in_context(
    state: &StateContext<'_>,
) -> Result<Option<Arc<VueUnitSyntax>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

/// The HTML host and its Vue template mounts for one immutable lossless state.
pub struct VueUnitSyntax {
    host: Arc<HtmlUnitSyntax>,
    templates: Vec<VueUnitTemplate>,
}

impl VueUnitSyntax {
    fn parse(text: &Text) -> Result<Self, ConfigurationError> {
        static HTML: LazyLock<HtmlLanguage> = LazyLock::new(|| {
            html_language().with_stock_mounts().configure(
                Some(HtmlOptions {
                    self_closing_tags: true,
                    ..HtmlOptions::default()
                }),
                None,
            )
        });
        let units = text.to_units();
        let host = HtmlUnitSyntax::parse_units(HTML.clone(), text, &units)?;
        let mut templates = Vec::new();
        let mut pending = vec![host.tree().root()];
        while let Some(node) = pending.pop() {
            let range = node.range();
            let source = &units[range.clone()];
            let top = match node.name() {
                "Text" => VueTop::Content,
                "Attribute" if is_directive(source) => VueTop::Attribute,
                _ => {
                    pending.extend(node.children().rev());
                    continue;
                }
            };
            templates.push(
                VueUnitTemplate::parse(top, source, range)
                    .map_err(ConfigurationError::StrictSyntax)?,
            );
        }
        Ok(Self { host, templates })
    }

    /// The typed HTML tree and stock CSS and JavaScript-family mounts.
    pub fn host(&self) -> &HtmlUnitSyntax {
        &self.host
    }

    /// Vue replacements of HTML text and directive attributes, in document order.
    pub fn templates(&self) -> &[VueUnitTemplate] {
        &self.templates
    }

    pub(in crate::language) fn template_on(
        &self,
        node: SyntaxNode<'_>,
    ) -> Option<&VueUnitTemplate> {
        if !matches!(node.name(), "Text" | "Attribute") {
            return None;
        }
        let range = node.range();
        let index = self
            .templates
            .binary_search_by_key(&range.start, |t| t.range.start)
            .ok()?;
        let template = &self.templates[index];
        (template.range == range).then_some(template)
    }

    pub(in crate::language) fn template_at(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<&VueUnitTemplate> {
        let index = self.templates.partition_point(|t| match side {
            Assoc::Before => t.range.end < at,
            Assoc::After => t.range.end <= at,
        });
        let template = self.templates.get(index)?;
        UnitNode::vue_template(template)
            .contains(at, Some(side))
            .then_some(template)
    }

    fn template_top_at(&self, at: usize, side: Assoc) -> Option<SyntaxNode<'_>> {
        let mut node = UnitNode::vue_template(self.template_at(at, side)?);
        let mut top = node.syntax();
        while let Some(child) = node.enter_child(at, Some(side)) {
            node = child;
            if node.syntax().node_type().is_some_and(|ty| ty.is_top()) {
                top = node.syntax();
            }
        }
        Some(top)
    }

    fn html_mount_at(&self, at: usize, side: Assoc) -> Option<&HtmlUnitMount> {
        let mount = self.host.mount_at(at, side)?;
        // A Vue mount forces a full opener tree, which intercepts the
        // left lookup at the start of a bracketed body mount.
        if side == Assoc::Before
            && !mount.is_overlay()
            && at == mount.range().start
            && let Some(open) = std::iter::successors(Some(UnitNode::vue(self)), |node| {
                node.enter_child(at, Some(side))
            })
            .find(|node| node.syntax().name() == "OpenTag" && node.range().end == at)
        {
            let range = open.range();
            let first = self
                .templates
                .partition_point(|t| t.range.start < range.start);
            if self
                .templates
                .get(first)
                .is_some_and(|t| t.range.end <= range.end)
            {
                return None;
            }
        }
        Some(mount)
    }

    pub(in crate::language) fn data_facet_at(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<&LanguageFacet> {
        if let Some(top) = self.template_top_at(at, side) {
            top.node_type()?.data_facet()
        } else if let Some(mount) = self.html_mount_at(at, side) {
            mount.data_facet()
        } else {
            Some(self.host.language().data_facet())
        }
    }

    pub(in crate::language) fn data_at(
        &self,
        state: &StateContext<'_>,
        at: usize,
        side: Assoc,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        if let Some(top) = self.template_top_at(at, side) {
            // A top without its own facet masks HTML data; it does not fall back.
            return match top.node_type().and_then(|ty| ty.data_facet()) {
                Some(facet) => facet.read_utf16(state),
                None => Ok(Vec::new()),
            };
        }
        if let Some(mount) = self.html_mount_at(at, side) {
            return mount.data_at(UnitNode::vue(self), state, at, side);
        }
        static BRACKETS: LazyLock<Arc<LanguageData>> = LazyLock::new(|| {
            Arc::new(
                LanguageData::default().with(
                    "closeBrackets",
                    CloseBracketData {
                        brackets: Some(
                            CLOSE_BRACKETS
                                .map(|token| token.encode_utf16().collect())
                                .into(),
                        ),
                        ..Default::default()
                    },
                ),
            )
        });
        let mut rows = self.host.language().data_facet().read_utf16(state)?;
        rows.push(BRACKETS.clone());
        Ok(rows)
    }
}

impl FoldSyntax for VueUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_node(
            UnitNode::vue(self),
            state,
            line,
            true,
            self.host.text().len(),
        )
    }
}

impl IndentSyntax for VueUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indent_node(UnitNode::vue(self), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::node_bracket_gap(UnitNode::vue(self), position)
    }
}

fn is_directive(source: &[u16]) -> bool {
    matches!(source, [58 | 64, ..] | [118, 45, ..]) // `:`, `@`, or `v-`
}

/// A Vue `Content` or `Attribute` tree mounted on an HTML node.
#[derive(Debug)]
pub struct VueUnitTemplate {
    range: Range<usize>,
    tree: SyntaxTree,
    expressions: Vec<VueUnitExpression>,
}

impl VueUnitTemplate {
    fn parse(top: VueTop, source: &[u16], range: Range<usize>) -> Result<Self, ParseError> {
        let tree = parse_raw_utf16(top, source, false)
            .map_err(|error| error.map_offset(|at| range.start + at))?
            .with_node_types(KIND.highlight_id(), rows().clone());
        let mut expressions = Vec::new();
        let mut pending = vec![tree.root()];
        while let Some(node) = pending.pop() {
            let kind = match node.name() {
                "InterpolationContent" => VueExpressionKind::Interpolation,
                "AttributeScript" => VueExpressionKind::Directive,
                _ => {
                    pending.extend(node.children().rev());
                    continue;
                }
            };
            let local = node.range();
            let range = range.start + local.start..range.start + local.end;
            let tree = javascript_language(Default::default())
                .parse_top_utf16(JavascriptTop::SingleExpression, &source[local])
                .map_err(|error| error.map_offset(|at| range.start + at))?;
            expressions.push(VueUnitExpression {
                kind,
                range,
                tree,
                local_scopes: LocalScopes::default(),
            });
        }
        Ok(Self {
            range,
            tree,
            expressions,
        })
    }

    /// The document range of the replaced HTML node.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The typed Vue tree. Its UTF-16 ranges are relative to the mount start.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }

    /// The expression mounts in source order.
    pub fn expressions(&self) -> &[VueUnitExpression] {
        &self.expressions
    }

    pub(in crate::language) fn expression_before(&self, at: usize) -> Option<&VueUnitExpression> {
        let index = self.expressions.partition_point(|expr| expr.range.end < at);
        self.expressions
            .get(index)
            .filter(|expr| expr.range.start < at)
    }

    pub(in crate::language) fn expression_on(
        &self,
        node: SyntaxNode<'_>,
    ) -> Option<&VueUnitExpression> {
        if !matches!(node.name(), "InterpolationContent" | "AttributeScript") {
            return None;
        }
        let local = node.range();
        let start = self.range.start + local.start;
        let index = self
            .expressions
            .binary_search_by_key(&start, |expr| expr.range.start)
            .ok()?;
        let expression = &self.expressions[index];
        (expression.range.end == self.range.start + local.end).then_some(expression)
    }
}

/// A typed JavaScript `SingleExpression` tree. No script is evaluated.
#[derive(Debug)]
pub struct VueUnitExpression {
    kind: VueExpressionKind,
    range: Range<usize>,
    tree: SyntaxTree,
    pub(in crate::language) local_scopes: LocalScopes,
}

impl VueUnitExpression {
    pub fn kind(&self) -> VueExpressionKind {
        self.kind
    }

    /// The document UTF-16 range, excluding delimiters.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The typed child tree with local UTF-16 ranges.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

fn rows() -> &'static NodeTypes {
    static ROWS: LazyLock<NodeTypes> = LazyLock::new(|| {
        NodeTypes::with_tops(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            &[tables::CONTENT_TOP[1], tables::ATTRIBUTE_TOP[1]],
            &[0],
            |term, _, props| {
                if matches!(term, 3 | 13 | 17) {
                    props.insert(&ISOLATE, Some(Isolation::Auto));
                }
            },
        )
        .extend(&[style_tags(
            [
                ("Text", "content"),
                ("Is", "definitionOperator"),
                ("AttributeName", "attributeName"),
                ("VueAttributeName", "keyword"),
                ("Identifier", "variableName"),
                ("AttributeValue ScriptAttributeValue", "attributeValue"),
                ("Entity", "character"),
                ("{{ }}", "brace"),
                ("@ :", "punctuation"),
            ]
            .map(|(selector, tag)| (selector, vec![HighlightTag::new(tag)])),
        )
        .expect("stock Vue style selectors")])
    });
    &ROWS
}
