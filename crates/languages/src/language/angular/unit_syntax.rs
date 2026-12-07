use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_syntax::{ColdMountBoundary, ColdMountLookup};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        HighlightTag, TagModifier,
        html::{HtmlLanguage, HtmlOptions, HtmlUnitSyntax, html_language},
        javascript::{JavascriptTop, LocalScopes, javascript_language},
        lezer::{
            CLOSED_BY, ISOLATE, Isolation, LanguageFacet, NodeTypes, OPENED_BY, ParseError,
            SyntaxNode, SyntaxTree, UnitNode, fold_unit_node, style_tags, unit_bracket_provider,
            unit_indent,
        },
        template_mixed::attachment::{self, Config, Snapshot, Stage},
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
            is_indent_whitespace,
        },
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, StateContext, Text},
};

use super::{AngularRegionKind, CLOSE_BRACKETS, parser::parse_units_retaining_layout, tables};

const KIND: NativeLanguage = NativeLanguage::Angular;

/// Attach stock Angular syntax to a lossless editor. Only the winning unit
/// language parses. Initial work targets 3000 UTF-16 units. Drive
/// [`crate::language::template_view_worker_utf16`] to publish later coverage.
/// Each stored break contributes one LF. Other units are unchanged.
/// The mounted tree supplies positional data, highlights, folds, indentation,
/// and bracket queries. Neutral language-data queries enter Angular replacements
/// and their scripts only in the interior of their ranges.
/// This extension does not install completion sources or input handlers.
pub fn angular_utf16_extension() -> Extension {
    Extension::group([angular_language_utf16_extension(), input_data()])
}

/// The pinned `angularLanguage`: stock mixed syntax without the bundle's input settings.
/// Adding or removing stock support keeps this parser identity.
pub fn angular_language_utf16_extension() -> Extension {
    static LANGUAGE: LazyLock<Extension> = LazyLock::new(|| {
        install(
            html_language().with_stock_mounts().configure(
                Some(HtmlOptions {
                    self_closing_tags: true,
                    ..HtmlOptions::default()
                }),
                None,
            ),
            true,
        )
    });
    LANGUAGE.clone()
}

fn input_data() -> Extension {
    html_language().utf16_data(
        LanguageData::default()
            .with(
                "closeBrackets",
                CloseBracketData {
                    brackets: Some(CLOSE_BRACKETS.map(|token| vec![token as u16]).into()),
                    ..Default::default()
                },
            )
            .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool),
    )
}

/// Attach Angular over the configured HTML parser and install the supplied base support.
/// Angular preserves the base dialect.
pub fn angular_utf16_with_html_base(base: &HtmlLanguage, base_support: Extension) -> Extension {
    // Each call wraps the base in a distinct Angular parser, even when the
    // caller supplies the same HTML handle a second time.
    Extension::group([
        install(base.configure(None, None), false),
        base_support,
        input_data(),
    ])
}

fn install(base: HtmlLanguage, stock: bool) -> Extension {
    Extension::group([
        attachment::register(
            Config::Angular(base),
            stock,
            Some(html_language().data_facet()),
        ),
        unit_language::metadata_provider(),
        fold_syntax_provider(|state| {
            angular_syntax_utf16(state)
                .expect("resolved Angular unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        }),
        indent_syntax_provider(|state| {
            angular_syntax_utf16(state)
                .expect("resolved Angular unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        }),
        unit_bracket_provider(),
    ])
}

/// Read the retained Angular snapshot without parsing. Return `None` if Angular is inactive.
pub fn angular_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<AngularUnitSyntax>>, ConfigurationError> {
    syntax_in_context(&state.context())
}

pub(in crate::language) fn syntax_in_context(
    state: &StateContext<'_>,
) -> Result<Option<Arc<AngularUnitSyntax>>, ConfigurationError> {
    Ok(match attachment::snapshot(state)? {
        Some(Snapshot::Angular(syntax)) => Some(syntax),
        _ => None,
    })
}

impl FoldSyntax for AngularUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_node(
            UnitNode::angular(self),
            state,
            line,
            self.host.tree().root().range().end == self.host.text().len(),
            self.host.text().len(),
        )
    }
}

impl IndentSyntax for AngularUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indent_node(UnitNode::angular(self), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::node_bracket_gap(UnitNode::angular(self), position)
    }
}

/// The HTML host and its Angular replacements for one immutable editor state.
pub struct AngularUnitSyntax {
    host: Arc<HtmlUnitSyntax>,
    regions: Vec<AngularUnitRegion>,
    cold_lookup: Option<AngularHostLookup>,
}

#[derive(Clone, Copy)]
enum Mount {
    Html(usize),
    Angular(usize),
}

struct AngularHostLookup {
    topology: ColdMountLookup,
    mounts: Vec<Mount>,
}

impl AngularUnitSyntax {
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
                    is_angular_attribute,
                    previous,
                )?,
                None,
            ),
        };
        let mut regions = Vec::new();
        let mut first_phase = Vec::new();
        let mut second_phase = Vec::new();
        // The host mount collector and this walk visit anchors in source order.
        let mut html_index = 0;
        let mut pending = vec![(host.tree().root(), None)];
        while let Some((node, parent)) = pending.pop() {
            if host.mount_on(node).is_some() {
                first_phase.push((node, Mount::Html(html_index)));
                html_index += 1;
            }
            let range = node.range();
            if host.covered_by_element(&range) {
                continue;
            }
            let source = &units[range.clone()];
            let Some(kind) = region_kind(node, source) else {
                pending.extend(node.children().rev().map(|child| (child, Some(node))));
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
            let entry = (node, Mount::Angular(regions.len()));
            if kind == AngularRegionKind::Attribute
                && host.has_attribute_overlay(node, parent, &units)
            {
                // HTML promoted this anchor before Angular replaced its mount.
                // Keep that phase, but use only the Angular boundary and data.
                first_phase.push(entry);
            } else {
                second_phase.push(entry);
            }
            regions.push(
                AngularUnitRegion::build(kind, source, range, layer)
                    .map_err(ConfigurationError::StrictSyntax)?,
            );
        }
        // JSX metadata can resolve back through the host. Keep that case on
        // the existing path until it can use the full mounted topology.
        let cold_lookup = if html_index == host.mounts().len()
            && !host
                .mounts()
                .iter()
                .any(|mount| mount.is_jsx() || mount.is_element_body())
        {
            let split = first_phase.len();
            let (anchors, mounts): (Vec<_>, Vec<_>) =
                first_phase.into_iter().chain(second_phase).unzip();
            host.tree()
                .cold_mount_lookup_in_phases(&anchors, split)
                .map(|topology| AngularHostLookup { topology, mounts })
        } else {
            None
        };
        host.discard_cold_layout();
        Ok(Self {
            host: Arc::new(host),
            regions,
            cold_lookup,
        })
    }

    /// The typed HTML tree and remaining stock CSS and JavaScript-family mounts.
    /// An Angular replacement of an attribute hides its HTML value overlay.
    pub fn host(&self) -> &HtmlUnitSyntax {
        &self.host
    }

    /// The Angular replacements of HTML text and attributes, in source order.
    pub fn regions(&self) -> &[AngularUnitRegion] {
        &self.regions
    }

    pub(in crate::language) fn region_on(
        &self,
        node: SyntaxNode<'_>,
    ) -> Option<&AngularUnitRegion> {
        if !matches!(node.name(), "Text" | "Attribute") {
            return None;
        }
        let range = node.range();
        let index = self
            .regions
            .binary_search_by_key(&range.start, |region| region.range.start)
            .ok()?;
        let region = &self.regions[index];
        (region.range == range).then_some(region)
    }

    pub(in crate::language) fn region_at(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<&AngularUnitRegion> {
        self.region_at_side(at, Some(side))
    }

    fn region_at_side(&self, at: usize, side: Option<Assoc>) -> Option<&AngularUnitRegion> {
        let index = self.regions.partition_point(|region| {
            region.range.end < at || region.range.end == at && side != Some(Assoc::Before)
        });
        let region = self.regions.get(index)?;
        UnitNode::angular_region(region)
            .contains(at, side)
            .then_some(region)
    }

    fn region_top_at(&self, at: usize, side: Option<Assoc>) -> Option<SyntaxNode<'_>> {
        Some(self.region_at_side(at, side)?.top_at(at, side))
    }

    pub(in crate::language) fn data_facet_at(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<&LanguageFacet> {
        match self.region_top_at(at, Some(side)) {
            // Angular tops without a facet mask HTML. They are not HTML fallbacks.
            Some(top) => top.node_type()?.data_facet(),
            None => self.host.data_facet_at(at, side),
        }
    }

    pub(in crate::language) fn data_at(
        &self,
        state: &StateContext<'_>,
        at: usize,
        side: Option<Assoc>,
        numeric_side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        // An unsupported selector cannot enter a Document child. Only
        // bracketed replacement mounts could bypass the selector, and stock
        // Angular does not mount a bracketed replacement on a direct child.
        if matches!(numeric_side, -2.0 | -1.0 | 0.0 | 1.0 | 2.0 | 4.0) {
            if let Some(lookup) = &self.cold_lookup {
                let mounts = self.host.mounts();
                if let Some(index) = lookup
                    .topology
                    .find(at, numeric_side, 0, |index| match lookup.mounts[index] {
                        Mount::Html(index) => mounts[index].cold_mount_boundary(),
                        Mount::Angular(_) => ColdMountBoundary::Replace { bracketed: false },
                    })
                {
                    return match lookup.mounts[index] {
                        Mount::Html(index) => {
                            mounts[index].data_at(UnitNode::angular(self), state, at, side)
                        }
                        Mount::Angular(index) => {
                            self.regions[index].data_at(state, at, side, numeric_side)
                        }
                    };
                }
            } else {
                if let Some(top) = self.region_top_at(at, side) {
                    return top_data(top, state);
                }
                if let Some(mount) = self.host.mount_at_side(at, side) {
                    return mount.data_at(UnitNode::angular(self), state, at, side);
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

fn top_data(
    top: SyntaxNode<'_>,
    state: &StateContext<'_>,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    // An Angular top without a facet masks HTML data.
    match top.node_type().and_then(|ty| ty.data_facet()) {
        Some(facet) => facet.read_utf16(state),
        None => Ok(Vec::new()),
    }
}

fn indent_on_input(prefix: &[u16]) -> bool {
    let mut rest = prefix
        .iter()
        .copied()
        .skip_while(|&unit| is_indent_whitespace(unit));
    matches!(rest.next(), Some(93 | 125)) && rest.next().is_none()
}

pub(in crate::language) fn region_kind(
    node: SyntaxNode<'_>,
    source: &[u16],
) -> Option<AngularRegionKind> {
    match node.name() {
        "Text" => Some(AngularRegionKind::Content),
        "Attribute" if is_angular_attribute(source) => Some(AngularRegionKind::Attribute),
        _ => None,
    }
}

pub(in crate::language) fn script_top(
    node: SyntaxNode<'_>,
    parent: Option<SyntaxNode<'_>>,
) -> Option<JavascriptTop> {
    match node.name() {
        "AttributeInterpolation"
            if parent.is_some_and(|p| p.name() == "StatementAttributeValue") =>
        {
            Some(JavascriptTop::Script)
        }
        "InterpolationContent" | "AttributeInterpolation" => Some(JavascriptTop::SingleExpression),
        _ => None,
    }
}

pub(in crate::language) fn region_grammar(
    kind: AngularRegionKind,
) -> crate::language::template_mixed::Grammar {
    (
        super::parser::parser(kind).raw(),
        rows().clone(),
        KIND,
        false,
    )
}

pub(in crate::language) fn is_angular_attribute(source: &[u16]) -> bool {
    const PREFIXES: [u16; 4] = [b'*' as u16, b'#' as u16, b'(' as u16, b'[' as u16];
    const OPEN: [u16; 2] = [b'{' as u16; 2];
    source.first().is_some_and(|unit| PREFIXES.contains(unit))
        || source.windows(2).any(|pair| pair == OPEN)
}

/// A typed Angular `Content` or `Attribute` tree on one HTML node.
#[derive(Debug)]
pub struct AngularUnitRegion {
    kind: AngularRegionKind,
    range: Range<usize>,
    tree: SyntaxTree,
    scripts: Vec<AngularUnitScript>,
    cold_lookup: Option<ColdMountLookup>,
}

impl AngularUnitRegion {
    fn build(
        kind: AngularRegionKind,
        source: &[u16],
        range: Range<usize>,
        layer: Option<Stage>,
    ) -> Result<Self, ParseError> {
        let (mut tree, mut staged) = match layer {
            Some(stage) => (stage.layer.tree, Some(stage.children.into_iter())),
            None => (
                parse_units_retaining_layout(kind, source)
                    .map_err(|error| error.map_offset(|at| range.start + at))?
                    .with_node_types(KIND.highlight_id(), rows().clone()),
                None,
            ),
        };
        let mut scripts = Vec::new();
        let mut anchors = Vec::new();
        let mut pending = vec![(tree.root(), None)];
        while let Some((node, parent)) = pending.pop() {
            let Some(top) = script_top(node, parent) else {
                pending.extend(node.children().rev().map(|child| (child, Some(node))));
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
                    .parse_top_utf16(top, &source[local])
                    .map_err(|error| error.map_offset(|at| range.start + at))?,
            };
            anchors.push(node);
            scripts.push(AngularUnitScript {
                range,
                tree,
                local_scopes: LocalScopes::default(),
            });
        }
        let cold_lookup = tree.cold_mount_lookup(&anchors);
        tree.discard_cold_layout();
        Ok(Self {
            kind,
            range,
            tree,
            scripts,
            cold_lookup,
        })
    }

    fn top_at(&self, at: usize, side: Option<Assoc>) -> SyntaxNode<'_> {
        let mut node = UnitNode::angular_region(self);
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
            return top_data(self.scripts[index].tree.root(), state);
        }
        if self.scripts.is_empty() || !UnitNode::angular_region(self).contains(at, side) {
            return Ok(Vec::new());
        }
        top_data(self.top_at(at, side), state)
    }

    pub fn kind(&self) -> AngularRegionKind {
        self.kind
    }

    /// The document UTF-16 range of the replaced HTML node.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The typed Angular tree with UTF-16 ranges relative to the mount start.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }

    /// The JavaScript mounts in source order, including zero-width mounts.
    pub fn scripts(&self) -> &[AngularUnitScript] {
        &self.scripts
    }

    pub(in crate::language) fn script_before(&self, at: usize) -> Option<&AngularUnitScript> {
        let index = self.scripts.partition_point(|script| script.range.end < at);
        self.scripts
            .get(index)
            .filter(|script| script.range.start < at)
    }

    pub(in crate::language) fn script_on(
        &self,
        node: SyntaxNode<'_>,
    ) -> Option<&AngularUnitScript> {
        if !matches!(
            node.name(),
            "InterpolationContent" | "AttributeInterpolation"
        ) {
            return None;
        }
        let local = node.range();
        let start = self.range.start + local.start;
        let index = self
            .scripts
            .binary_search_by_key(&start, |script| script.range.start)
            .ok()?;
        let script = &self.scripts[index];
        (script.range.end == self.range.start + local.end).then_some(script)
    }
}

/// A typed JavaScript `SingleExpression` or `Script` tree. Interpolations and
/// expression attributes use `SingleExpression`. Events and directives use
/// `Script`. No script is evaluated.
#[derive(Debug)]
pub struct AngularUnitScript {
    range: Range<usize>,
    tree: SyntaxTree,
    pub(in crate::language) local_scopes: LocalScopes,
}

impl AngularUnitScript {
    /// The document UTF-16 range, excluding Angular braces and attribute quotes.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The typed child tree with UTF-16 ranges relative to the script start.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

fn rows() -> &'static NodeTypes {
    static ROWS: LazyLock<NodeTypes> = LazyLock::new(|| {
        NodeTypes::with_tops(
            tables::NODE_NAMES,
            tables::REPEAT_NODE_COUNT,
            &[tables::CONTENT[1], tables::ATTRIBUTE[1]],
            &[0],
            |term, _, props| {
                match term {
                    3 => props.insert(&OPENED_BY, vec!["{{".into()]),
                    4 => props.insert(&CLOSED_BY, vec!["}}".into()]),
                    15 => props.insert(&OPENED_BY, vec!["(".into()]),
                    14 => props.insert(&CLOSED_BY, vec![")".into()]),
                    _ => (),
                }
                if matches!(term, 5 | 19 | 25 | 27) {
                    props.insert(&ISOLATE, Some(Isolation::Auto));
                }
            },
        )
        .extend(&[style_tags(
            [
                ("Text", "content"),
                ("Is", "definitionOperator"),
                (
                    "AttributeName BoundAttributeName/Identifier",
                    "attributeName",
                ),
                (
                    "AttributeValue ExpressionAttributeValue StatementAttributeValue",
                    "attributeValue",
                ),
                ("Entity", "character"),
                ("InvalidEntity", "invalid"),
                ("ReferenceName/Identifier", "variableName"),
                ("DirectiveName/Identifier", "keyword"),
                ("{{ }}", "brace"),
                ("( )", "paren"),
                ("[ ]", "bracket"),
                // The pin's single-quoted selector `'*'` does not match `*`.
                ("#", "punctuation"),
            ]
            .map(|(selector, tag)| (selector, vec![HighlightTag::new(tag)]))
            .into_iter()
            .chain([(
                "EventName/Identifier",
                vec![HighlightTag::new("attributeName").with_modifier(TagModifier::Special)],
            )]),
        )
        .expect("stock Angular style selectors")])
    });
    &ROWS
}
