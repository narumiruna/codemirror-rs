use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_syntax::{ColdMountBoundary, ColdMountLookup};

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
        template_mixed::attachment::{self, Config, Snapshot, Stage},
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        },
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, StateContext, Text},
};

use super::{CLOSE_BRACKETS, VueExpressionKind, VueTop, tables, template_parser};

const KIND: NativeLanguage = NativeLanguage::Vue;

/// Attach stock Vue syntax. Initial work targets 3000 UTF-16 units. Drive
/// [`crate::language::template_view_worker_utf16`] to publish later coverage.
/// Edits start a new parser revision. Stored breaks contribute one LF each.
/// The mounted tree supplies positional language data, highlights, indentation,
/// folding, bracket matching and syntax selection. Neutral language-data queries
/// enter Vue replacements and their expressions only in the interior of their ranges.
/// This extension does not install completion sources or input handlers.
pub fn vue_utf16_extension() -> Extension {
    Extension::group([vue_language_utf16_extension(), input_data()])
}

/// The pinned `vueLanguage`: stock mixed syntax without the bundle's bracket settings.
/// Adding or removing stock support keeps this parser identity.
pub fn vue_language_utf16_extension() -> Extension {
    static LANGUAGE: LazyLock<Extension> =
        LazyLock::new(|| install(&html_language().with_stock_mounts(), true));
    LANGUAGE.clone()
}

fn input_data() -> Extension {
    html_language().utf16_data(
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
}

/// Attach Vue over the configured HTML parser and install the supplied base support.
/// Vue replaces the base dialect with self-closing syntax.
pub fn vue_utf16_with_html_base(base: &HtmlLanguage, base_support: Extension) -> Extension {
    let parser = if base.same_configuration(&html_language().with_stock_mounts()) {
        vue_language_utf16_extension()
    } else {
        install(base, false)
    };
    Extension::group([parser, base_support, input_data()])
}

fn install(base: &HtmlLanguage, stock: bool) -> Extension {
    let base = base.configure(
        Some(HtmlOptions {
            self_closing_tags: true,
            ..HtmlOptions::default()
        }),
        None,
    );
    Extension::group([
        attachment::register(Config::Vue(base), stock, Some(html_language().data_facet())),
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
    Ok(match attachment::snapshot(state)? {
        Some(Snapshot::Vue(syntax)) => Some(syntax),
        _ => None,
    })
}

/// The HTML host and its Vue template mounts for one immutable lossless state.
pub struct VueUnitSyntax {
    host: Arc<HtmlUnitSyntax>,
    templates: Vec<VueUnitTemplate>,
    cold_lookup: Option<ColdMountLookup>,
}

impl VueUnitSyntax {
    pub(in crate::language) fn build(
        base: HtmlLanguage,
        text: &Text,
        stage: Option<Stage>,
        previous: Option<crate::language::html::PreviousStyles<'_>>,
    ) -> Result<Self, ConfigurationError> {
        let units = text.to_units();
        let (mut host, mut staged) = match stage {
            Some(stage) => {
                let (host, regions) = stage.html_host(base, text);
                (host, Some(regions.into_iter()))
            }
            None => (
                HtmlUnitSyntax::parse_units_retaining_layout(
                    base,
                    text,
                    &units,
                    is_directive,
                    previous,
                )?,
                None,
            ),
        };
        let mut templates = Vec::new();
        let mut html_anchors = Vec::new();
        let mut template_anchors = Vec::new();
        let mut pending = vec![host.tree().root()];
        while let Some(node) = pending.pop() {
            if host.mount_on(node).is_some() {
                html_anchors.push(node);
            }
            let range = node.range();
            if host.covered_by_element(&range) {
                continue;
            }
            let source = &units[range.clone()];
            let Some(top) = region_top(node, source) else {
                pending.extend(node.children().rev());
                continue;
            };
            let layer = match &mut staged {
                Some(layers)
                    if layers
                        .as_slice()
                        .first()
                        .is_some_and(|s| s.layer.anchor == range) =>
                {
                    layers.next()
                }
                Some(_) => continue,
                None => None,
            };
            template_anchors.push(node);
            templates.push(
                VueUnitTemplate::build(top, source, range, layer)
                    .map_err(ConfigurationError::StrictSyntax)?,
            );
        }
        let cold_lookup = if html_anchors.len() == host.mounts().len()
            && !host
                .mounts()
                .iter()
                .any(|mount| mount.is_jsx() || mount.is_element_body())
        {
            let second_phase = html_anchors.len();
            html_anchors.extend(template_anchors);
            host.tree()
                .cold_mount_lookup_in_phases(&html_anchors, second_phase)
        } else {
            None
        };
        host.discard_cold_layout();
        Ok(Self {
            host: Arc::new(host),
            templates,
            cold_lookup,
        })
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
        self.template_at_side(at, Some(side))
    }

    fn template_at_side(&self, at: usize, side: Option<Assoc>) -> Option<&VueUnitTemplate> {
        let index = self.templates.partition_point(|t| {
            t.range.end < at || t.range.end == at && side != Some(Assoc::Before)
        });
        let template = self.templates.get(index)?;
        UnitNode::vue_template(template)
            .contains(at, side)
            .then_some(template)
    }

    fn template_top_at(&self, at: usize, side: Option<Assoc>) -> Option<SyntaxNode<'_>> {
        Some(self.template_at_side(at, side)?.top_at(at, side))
    }

    fn html_mount_at(&self, at: usize, side: Option<Assoc>) -> Option<&HtmlUnitMount> {
        let mount = self.host.mount_at_side(at, side)?;
        // A Vue mount forces a full opener tree, which intercepts the
        // left lookup at the start of a bracketed body mount.
        if side == Some(Assoc::Before)
            && !mount.is_overlay()
            && at == mount.range().start
            && let Some(open) =
                std::iter::successors(Some(UnitNode::vue(self)), |node| node.enter_child(at, side))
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
        if let Some(top) = self.template_top_at(at, Some(side)) {
            top.node_type()?.data_facet()
        } else if let Some(mount) = self.html_mount_at(at, Some(side)) {
            mount.data_facet()
        } else {
            self.host.tree().root().node_type()?.data_facet()
        }
    }

    pub(in crate::language) fn data_at(
        &self,
        state: &StateContext<'_>,
        at: usize,
        side: Option<Assoc>,
        numeric_side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        // For an unsupported selector the HTML Document cannot enter a
        // child: no stock mount attaches directly to one of its children.
        if matches!(numeric_side, -2.0 | -1.0 | 0.0 | 1.0 | 2.0 | 4.0) {
            if let Some(lookup) = &self.cold_lookup {
                let mounts = self.host.mounts();
                if let Some(index) = lookup.find(at, numeric_side, 0, |index| {
                    mounts.get(index).map_or(
                        ColdMountBoundary::Replace { bracketed: false },
                        HtmlUnitMount::cold_mount_boundary,
                    )
                }) {
                    return match mounts.get(index) {
                        Some(mount) => mount.data_at(UnitNode::vue(self), state, at, side),
                        None => self.templates[index - mounts.len()].data_at(
                            state,
                            at,
                            side,
                            numeric_side,
                        ),
                    };
                }
            } else {
                if let Some(top) = self.template_top_at(at, side) {
                    return template_data(top, state);
                }
                if let Some(mount) = self.html_mount_at(at, side) {
                    return mount.data_at(UnitNode::vue(self), state, at, side);
                }
            }
        }
        let Some(facet) = self
            .host
            .tree()
            .root()
            .node_type()
            .and_then(|ty| ty.data_facet())
        else {
            return Ok(Vec::new());
        };
        facet.read_utf16(state)
    }
}

impl FoldSyntax for VueUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_node(
            UnitNode::vue(self),
            state,
            line,
            self.host.tree().root().range().end == self.host.text().len(),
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

fn template_data(
    top: SyntaxNode<'_>,
    state: &StateContext<'_>,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    // A top without its own facet masks HTML data; it does not fall back.
    match top.node_type().and_then(|ty| ty.data_facet()) {
        Some(facet) => facet.read_utf16(state),
        None => Ok(Vec::new()),
    }
}

pub(in crate::language) fn region_top(node: SyntaxNode<'_>, source: &[u16]) -> Option<VueTop> {
    match node.name() {
        "Text" => Some(VueTop::Content),
        "Attribute" if is_directive(source) => Some(VueTop::Attribute),
        _ => None,
    }
}

pub(in crate::language) fn expression_kind(node: SyntaxNode<'_>) -> Option<VueExpressionKind> {
    match node.name() {
        "InterpolationContent" => Some(VueExpressionKind::Interpolation),
        "AttributeScript" => Some(VueExpressionKind::Directive),
        _ => None,
    }
}

pub(in crate::language) fn region_grammar(top: VueTop) -> crate::language::template_mixed::Grammar {
    (template_parser(top).raw(), rows().clone(), KIND, false)
}

pub(in crate::language) fn is_directive(source: &[u16]) -> bool {
    matches!(source, [58 | 64, ..] | [118, 45, ..]) // `:`, `@`, or `v-`
}

/// A Vue `Content` or `Attribute` tree mounted on an HTML node.
#[derive(Debug)]
pub struct VueUnitTemplate {
    range: Range<usize>,
    tree: SyntaxTree,
    expressions: Vec<VueUnitExpression>,
    cold_lookup: Option<ColdMountLookup>,
}

impl VueUnitTemplate {
    fn build(
        top: VueTop,
        source: &[u16],
        range: Range<usize>,
        layer: Option<Stage>,
    ) -> Result<Self, ParseError> {
        let (mut tree, mut staged) = match layer {
            Some(stage) => (stage.layer.tree, Some(stage.children.into_iter())),
            None => (
                template_parser(top)
                    .raw()
                    .parse_lr_utf16_retaining_cold_layout(source, false)
                    .map(SyntaxTree::from_raw)
                    .map_err(|error| error.map_offset(|at| range.start + at))?
                    .with_node_types(KIND.highlight_id(), rows().clone()),
                None,
            ),
        };
        let mut expressions = Vec::new();
        let mut anchors = Vec::new();
        let mut pending = vec![tree.root()];
        while let Some(node) = pending.pop() {
            let Some(kind) = expression_kind(node) else {
                pending.extend(node.children().rev());
                continue;
            };
            let local = node.range();
            let range = range.start + local.start..range.start + local.end;
            let tree = match &mut staged {
                Some(layers)
                    if layers
                        .as_slice()
                        .first()
                        .is_some_and(|s| s.layer.anchor == range) =>
                {
                    layers.next().unwrap().layer.tree
                }
                Some(_) => continue,
                None => javascript_language(Default::default())
                    .parse_top_utf16(JavascriptTop::SingleExpression, &source[local])
                    .map_err(|error| error.map_offset(|at| range.start + at))?,
            };
            anchors.push(node);
            expressions.push(VueUnitExpression {
                kind,
                range,
                tree,
                local_scopes: LocalScopes::default(),
            });
        }
        let cold_lookup = tree.cold_mount_lookup(&anchors);
        tree.discard_cold_layout();
        Ok(Self {
            range,
            tree,
            expressions,
            cold_lookup,
        })
    }

    fn top_at(&self, at: usize, side: Option<Assoc>) -> SyntaxNode<'_> {
        let mut node = UnitNode::vue_template(self);
        let mut top = node.syntax();
        while let Some(child) = node.enter_child(at, side) {
            node = child;
            if node.syntax().node_type().is_some_and(|ty| ty.is_top()) {
                top = node.syntax();
            }
        }
        top
    }

    fn data_at(
        &self,
        state: &StateContext<'_>,
        at: usize,
        side: Option<Assoc>,
        numeric_side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        if let Some(lookup) = &self.cold_lookup {
            let Some(index) = lookup.find(at, numeric_side, self.range.start, |_| {
                ColdMountBoundary::Replace { bracketed: false }
            }) else {
                return Ok(Vec::new());
            };
            return template_data(self.expressions[index].tree.root(), state);
        }
        if self.expressions.is_empty() || !UnitNode::vue_template(self).contains(at, side) {
            return Ok(Vec::new());
        }
        template_data(self.top_at(at, side), state)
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
