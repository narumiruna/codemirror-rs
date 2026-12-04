use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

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
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
            is_indent_whitespace,
        },
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, StateContext, StateField, Text},
};

use super::{AngularRegionKind, CLOSE_BRACKETS, parse_raw_utf16, tables};

const KIND: NativeLanguage = NativeLanguage::Angular;

/// Attach stock Angular syntax to a lossless editor. Only the winning unit
/// language parses. Edits reparse synchronously with one LF per stored break.
/// Content units are unchanged. The native parsers use bounded recovery and
/// can reject a state update on parser failure.
/// The mounted tree supplies positional data, highlights, folds, indentation,
/// and bracket queries. This extension does not install completion sources
/// or input handlers.
pub fn angular_utf16_extension() -> Extension {
    static EXTENSION: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            unit_language::register(KIND, Some(html_language().data_facet())),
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
    });
    EXTENSION.clone()
}

static SYNTAX: LazyLock<StateField<Option<Arc<AngularUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        parse_active,
        |previous: &Option<Arc<AngularUnitSyntax>>, update| {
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
) -> Result<Option<Arc<AngularUnitSyntax>>, ConfigurationError> {
    if !unit_language::is_active(state, KIND)? {
        return Ok(None);
    }
    AngularUnitSyntax::parse(state.text())
        .map(Arc::new)
        .map(Some)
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
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

impl FoldSyntax for AngularUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_node(
            UnitNode::angular(self),
            state,
            line,
            true,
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
}

impl AngularUnitSyntax {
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
        let host = HtmlUnitSyntax::parse_units_with_attribute_replacements(
            HTML.clone(),
            text,
            &units,
            is_angular_attribute,
        )?;
        let mut regions = Vec::new();
        let mut pending = vec![host.tree().root()];
        while let Some(node) = pending.pop() {
            let range = node.range();
            let source = &units[range.clone()];
            let kind = match node.name() {
                "Text" => AngularRegionKind::Content,
                "Attribute" if is_angular_attribute(source) => AngularRegionKind::Attribute,
                _ => {
                    pending.extend(node.children().rev());
                    continue;
                }
            };
            regions.push(
                AngularUnitRegion::parse(kind, source, range)
                    .map_err(ConfigurationError::StrictSyntax)?,
            );
        }
        Ok(Self { host, regions })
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
        let index = self.regions.partition_point(|region| match side {
            Assoc::Before => region.range.end < at,
            Assoc::After => region.range.end <= at,
        });
        let region = self.regions.get(index)?;
        UnitNode::angular_region(region)
            .contains(at, Some(side))
            .then_some(region)
    }

    fn region_top_at(&self, at: usize, side: Assoc) -> Option<SyntaxNode<'_>> {
        let mut node = UnitNode::angular_region(self.region_at(at, side)?);
        let mut top = node.syntax();
        while let Some(child) = node.enter_child(at, Some(side)) {
            node = child;
            if node.syntax().node_type().is_some_and(|ty| ty.is_top()) {
                top = node.syntax();
            }
        }
        Some(top)
    }

    pub(in crate::language) fn data_facet_at(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<&LanguageFacet> {
        match self.region_top_at(at, side) {
            // Angular tops without a facet mask HTML. They are not HTML fallbacks.
            Some(top) => top.node_type()?.data_facet(),
            None => self.host.data_facet_at(at, side),
        }
    }

    pub(in crate::language) fn data_at(
        &self,
        state: &StateContext<'_>,
        at: usize,
        side: Assoc,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        if let Some(top) = self.region_top_at(at, side) {
            return match top.node_type().and_then(|ty| ty.data_facet()) {
                Some(facet) => facet.read_utf16(state),
                None => Ok(Vec::new()),
            };
        }
        if let Some(mount) = self.host.mount_at(at, side) {
            return mount.data_at(UnitNode::angular(self), state, at, side);
        }
        static DATA: LazyLock<Arc<LanguageData>> = LazyLock::new(|| {
            Arc::new(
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
        });
        let mut rows = self.host.language().data_facet().read_utf16(state)?;
        // The stock HTML facet ends with its base row. Angular's support row
        // goes before that default, and is visible only while Angular wins.
        rows.insert(rows.len() - 1, DATA.clone());
        Ok(rows)
    }
}

fn indent_on_input(prefix: &[u16]) -> bool {
    let mut rest = prefix
        .iter()
        .copied()
        .skip_while(|&unit| is_indent_whitespace(unit));
    matches!(rest.next(), Some(93 | 125)) && rest.next().is_none()
}

fn is_angular_attribute(source: &[u16]) -> bool {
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
}

impl AngularUnitRegion {
    fn parse(
        kind: AngularRegionKind,
        source: &[u16],
        range: Range<usize>,
    ) -> Result<Self, ParseError> {
        let tree = parse_raw_utf16(kind, source, false)
            .map_err(|error| error.map_offset(|at| range.start + at))?
            .with_node_types(KIND.highlight_id(), rows().clone());
        let mut scripts = Vec::new();
        let mut pending = vec![(tree.root(), JavascriptTop::SingleExpression)];
        while let Some((node, parent_top)) = pending.pop() {
            let top = match node.name() {
                "InterpolationContent" => JavascriptTop::SingleExpression,
                "AttributeInterpolation" => parent_top,
                _ => {
                    let top = if node.name() == "StatementAttributeValue" {
                        JavascriptTop::Script
                    } else {
                        JavascriptTop::SingleExpression
                    };
                    pending.extend(node.children().rev().map(|child| (child, top)));
                    continue;
                }
            };
            let local = node.range();
            let range = range.start + local.start..range.start + local.end;
            let tree = javascript_language(Default::default())
                .parse_top_utf16(top, &source[local])
                .map_err(|error| error.map_offset(|at| range.start + at))?;
            scripts.push(AngularUnitScript {
                range,
                tree,
                local_scopes: LocalScopes::default(),
            });
        }
        Ok(Self {
            kind,
            range,
            tree,
            scripts,
        })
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
