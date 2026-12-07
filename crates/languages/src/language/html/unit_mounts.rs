//! Body and attribute routes for the lossless HTML attachment.

use std::{
    collections::BTreeMap,
    fmt,
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use codemirror_syntax::ColdMountBoundary;

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::UnitMountParser,
    language::{
        css::{CssLanguage, CssTop, css_language, utf16::Options},
        javascript::{
            JavascriptOptions, JavascriptTop, LocalScopes, javascript_language, jsx_data_utf16,
        },
        lezer::{LanguageFacet, ParseError, SyntaxNode, SyntaxTree, UnitNode, disjoint_contains},
    },
    utf16::{ChangeDesc, StateContext, Text},
};

const ELEMENT: u16 = 21;
const ATTRIBUTE: u16 = 24;
const ATTRIBUTE_NAME: u16 = 25;
const QUOTED: u16 = 27;
const UNQUOTED: u16 = 28;
const SCRIPT_TEXT: u16 = 29;
const STYLE_TEXT: u16 = 32;
const TEXTAREA_TEXT: u16 = 35;
const CLOSE_TAG: u16 = 38;
// @lezer/common's DefaultBufferLength, used by the pinned HTML parser.
const BUFFER_LENGTH: usize = 1024;

#[derive(Clone, Copy, Debug, Default)]
pub(super) enum Mounts {
    #[default]
    None,
    Css,
    Stock,
}

/// Opening tag attributes in exact UTF-16 units. Names keep their source
/// spelling. Values exclude quotes but keep entity references as written.
/// Boolean attributes have an empty value. The last duplicate name wins.
/// As in the pinned raw script route, a missing closing quote still costs
/// the last unit of the quoted value.
pub type HtmlUnitAttributes<'a> = BTreeMap<&'a [u16], &'a [u16]>;

type Predicate = dyn Fn(&HtmlUnitAttributes<'_>) -> bool + Send + Sync;

/// A raw HTML body node selected by the HTML grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HtmlRawBody {
    Script,
    Style,
    Textarea,
}

#[derive(Clone)]
pub(super) enum Route {
    Raw {
        body: HtmlRawBody,
        accepts: Arc<Predicate>,
        parser: UnitMountParser,
    },
    Element {
        tag: Vec<u16>,
        accepts: Arc<Predicate>,
        parser: UnitMountParser,
    },
    Attribute {
        name: Vec<u16>,
        tag: Option<Vec<u16>>,
        parser: UnitMountParser,
    },
}

impl fmt::Debug for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Raw { body, .. } => body.fmt(f),
            Self::Attribute { name, .. } => name.fmt(f),
            Self::Element { tag, .. } => tag.fmt(f),
        }
    }
}

#[derive(Clone, Copy)]
enum Parser<'a> {
    Css(CssTop),
    Javascript(JavascriptOptions, JavascriptTop),
    Custom(&'a UnitMountParser),
}

impl<'a> Parser<'a> {
    fn stylesheet(self) -> Option<&'a UnitMountParser> {
        static SHEET: LazyLock<UnitMountParser> =
            LazyLock::new(|| UnitMountParser::css(css_language()));
        static STYLES: LazyLock<UnitMountParser> =
            LazyLock::new(|| UnitMountParser::css(styles_language()));
        match self {
            Self::Css(CssTop::Sheet) => Some(&SHEET),
            Self::Css(CssTop::Styles) => Some(&STYLES),
            Self::Custom(parser) if parser.stylesheet_grammar().is_some() => Some(parser),
            _ => None,
        }
    }
    fn parse(self, units: &[u16], retain_jsx_layout: bool) -> Result<SyntaxTree, ParseError> {
        match self {
            Self::Css(CssTop::Sheet) => css_language().parse_utf16(units),
            Self::Css(CssTop::Styles) => styles_language().parse_utf16(units),
            Self::Javascript(options, JavascriptTop::Script)
                if options.jsx && retain_jsx_layout =>
            {
                javascript_language(options).parse_jsx_utf16_with_layout(units)
            }
            Self::Javascript(options, top) => {
                javascript_language(options).parse_top_utf16(top, units)
            }
            Self::Custom(_) => unreachable!("custom parsers receive document ranges"),
        }
    }

    fn parse_ranges(
        self,
        units: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<Arc<SyntaxTree>, ParseError> {
        match self {
            Self::Css(CssTop::Sheet) => css_language()
                .parse_utf16_ranges(units, ranges)
                .map(Arc::new),
            Self::Css(CssTop::Styles) => styles_language()
                .parse_utf16_ranges(units, ranges)
                .map(Arc::new),
            Self::Javascript(options, top) => javascript_language(options)
                .parse_top_utf16_ranges(top, units, ranges)
                .map(Arc::new),
            Self::Custom(parser) => parser.parse(units, ranges),
        }
    }
}

fn styles_language() -> &'static CssLanguage {
    static STYLES: LazyLock<CssLanguage> =
        LazyLock::new(|| css_language().configure(Some(CssTop::Styles), None));
    &STYLES
}

#[derive(Clone, Copy, Debug)]
pub(in crate::language) enum Kind {
    Body {
        blocks_left_edge: bool,
        blocks_neutral_edge: bool,
    },
    Element,
    Quoted,
    Unquoted,
}

/// The result of a body or attribute parser mounted on lossless HTML text.
#[derive(Debug)]
pub struct HtmlUnitMount {
    range: Range<usize>,
    segments: Vec<Range<usize>>,
    text: Text,
    tree: Arc<SyntaxTree>,
    kind: Kind,
    anchor: Range<usize>,
    services: ChildServices,
    stylesheet: Option<UnitMountParser>,
}

#[derive(Debug)]
pub(in crate::language) enum ChildServices {
    Css(OnceLock<Options>),
    Javascript { scopes: LocalScopes, jsx: bool },
    None,
}

impl ChildServices {
    pub(in crate::language) fn for_tree(tree: &SyntaxTree) -> Self {
        if let Some(id) = tree.root().language_id() {
            for typescript in [false, true] {
                for jsx in [false, true] {
                    let dialect = JavascriptOptions { typescript, jsx };
                    if id
                        == crate::language_data::NativeLanguage::Javascript(dialect).highlight_id()
                    {
                        return Self::Javascript {
                            scopes: LocalScopes::default(),
                            jsx,
                        };
                    }
                }
            }
        }
        if crate::language::css::utf16::is_stylesheet_tree(tree) {
            Self::Css(OnceLock::new())
        } else {
            Self::None
        }
    }
    pub(in crate::language) fn css_variables(&self) -> Option<&OnceLock<Options>> {
        match self {
            ChildServices::Css(cache) => Some(cache),
            _ => None,
        }
    }

    pub(in crate::language) fn local_scopes(&self) -> Option<&LocalScopes> {
        match self {
            ChildServices::Javascript { scopes, .. } => Some(scopes),
            _ => None,
        }
    }
}

impl HtmlUnitMount {
    pub(in crate::language) fn from_template_layer(
        layer: crate::language::TemplateLayer,
        kind: Kind,
        text: &Text,
        stylesheet: Option<UnitMountParser>,
    ) -> Self {
        let range = layer
            .overlay
            .and_then(|mut ranges| ranges.pop())
            .unwrap_or_else(|| layer.anchor.clone());
        Self {
            stylesheet,
            services: ChildServices::for_tree(&layer.tree),
            tree: Arc::new(layer.tree),
            text: text
                .slice(range.clone())
                .expect("template mount in document"),
            range,
            anchor: layer.anchor,
            segments: layer.included,
            kind,
        }
    }

    pub(in crate::language) fn is_stylesheet_donor(&self) -> bool {
        self.stylesheet.is_some()
    }

    pub(in crate::language) fn shared_tree(&self) -> Arc<SyntaxTree> {
        self.tree.clone()
    }

    pub(in crate::language) fn reused_template_body(
        tree: Arc<SyntaxTree>,
        range: Range<usize>,
        kind: Kind,
        text: &Text,
    ) -> Self {
        Self {
            stylesheet: None,
            services: ChildServices::for_tree(&tree),
            tree,
            segments: Vec::new(),
            text: text.slice(range.clone()).expect("reused body in document"),
            kind,
            anchor: range.clone(),
            range,
        }
    }

    /// The document UTF-16 range. Attribute delimiters are not included.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// The exact included ranges. An excluded gap is not parser input.
    pub fn included_ranges(&self) -> &[Range<usize>] {
        if self.segments.is_empty() {
            std::slice::from_ref(&self.range)
        } else {
            &self.segments
        }
    }

    /// A slice of source text within [`Self::range`], including any excluded gaps.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The typed child tree, with the first parsed unit at offset zero. For
    /// mounted syntax lookup, place its root at `range().start`, even when
    /// an enclosing template excludes the start of that range.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }

    /// The effective language-data facet on the child root.
    pub fn data_facet(&self) -> Option<&LanguageFacet> {
        self.tree.root().node_type()?.data_facet()
    }

    pub(in crate::language) fn is_element_body(&self) -> bool {
        matches!(self.kind, Kind::Element)
    }

    pub(in crate::language) fn is_overlay(&self) -> bool {
        !matches!(self.kind, Kind::Body { .. })
    }

    pub(in crate::language) fn css_variables(&self) -> Option<&OnceLock<Options>> {
        self.services.css_variables()
    }
    pub(in crate::language) fn local_scopes(&self) -> Option<&LocalScopes> {
        self.services.local_scopes()
    }

    pub(in crate::language) fn data_at(
        &self,
        root: UnitNode<'_>,
        state: &StateContext<'_>,
        position: usize,
        side: Option<Assoc>,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        let numeric_side = match side {
            Some(Assoc::Before) => -1.0,
            None => 0.0,
            Some(Assoc::After) => 1.0,
        };
        self.data_at_numeric(root, state, position, side, Some(numeric_side), |_, _| None)
    }

    pub(super) fn data_at_numeric(
        &self,
        mut root: UnitNode<'_>,
        state: &StateContext<'_>,
        position: usize,
        side: Option<Assoc>,
        numeric_side: Option<f64>,
        resolve_host: impl FnOnce(usize, f64) -> Option<bool>,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        let Some(facet) = self.data_facet() else {
            return Ok(Vec::new());
        };
        let mut rows = facet.read_utf16(state)?;
        if matches!(self.services, ChildServices::Javascript { jsx: true, .. })
            && let Some(probe) = position.checked_sub(self.range.start)
        {
            // The pin passes a root-relative position to SyntaxNode.resolve.
            // A negative position leaves it at the outer document root.
            let cold = numeric_side.and_then(|side| {
                let inner = UnitNode::unmounted(self.tree.root());
                let local = probe
                    .checked_sub(self.range.start)
                    .filter(|&local| inner.holds_for_numeric_resolve(local, side));
                if let Some(local) = local {
                    self.jsx_enter(local, side)
                } else if self.is_overlay() {
                    // resolve (unlike resolveInner) cannot climb out of an overlay.
                    Some(false)
                } else {
                    resolve_host(probe, side)
                }
            });
            let jsx = cold.unwrap_or_else(|| {
                while let Some(child) = root.enter_child(probe, side) {
                    root = child;
                }
                root.syntax().name().starts_with("JSX")
            });
            if jsx {
                rows.insert(0, jsx_data_utf16());
            }
        }
        Ok(rows)
    }

    pub(super) fn jsx_enter_after(&self, probe: usize) -> Option<bool> {
        if !self.is_jsx() {
            return Some(false);
        }
        match probe.checked_sub(self.range.start) {
            Some(local) => self.jsx_enter(local, 2.0),
            // After at a negative offset admits each child, like DontCare.
            None => self.jsx_enter(0, 4.0),
        }
    }

    fn jsx_enter(&self, local: usize, side: f64) -> Option<bool> {
        let inner = UnitNode::unmounted(self.tree.root());
        self.tree
            .raw()
            .cold_name_at(local, side)
            .or_else(|| {
                // Normal selectors select a containing child. Positive selectors
                // scan forward in both Trees and TreeBuffers. Do not restart
                // in the HTML host when a recovered root holds the probe.
                (side >= -1.0).then(|| inner.resolve_numeric_root(local, side).syntax().name())
            })
            .map(|name| name.starts_with("JSX"))
    }

    pub(super) fn quoted_value(&self) -> Option<Range<usize>> {
        matches!(self.kind, Kind::Quoted).then(|| self.range.start - 1..self.range.end + 1)
    }

    pub(in crate::language) fn is_jsx(&self) -> bool {
        matches!(self.services, ChildServices::Javascript { jsx: true, .. })
    }

    pub(in crate::language) fn cold_mount_boundary(&self) -> ColdMountBoundary {
        if self.is_overlay() {
            ColdMountBoundary::Overlay {
                range: self.range.clone(),
                bracketed: matches!(self.kind, Kind::Quoted),
            }
        } else {
            ColdMountBoundary::Replace { bracketed: true }
        }
    }

    pub(super) fn anchor(&self) -> &Range<usize> {
        &self.anchor
    }

    pub(in crate::language) fn visible_at(
        &self,
        at: usize,
        side: Option<Assoc>,
        text_len: usize,
    ) -> bool {
        let range = &self.range;
        match self.kind {
            Kind::Body {
                blocks_left_edge,
                blocks_neutral_edge,
            } => {
                // EnterBracketed accepts either edge, but the outer tree
                // must first admit the active side at the opening tag or EOF.
                let blocks_start = match side {
                    Some(Assoc::Before) => blocks_left_edge,
                    None => blocks_neutral_edge,
                    Some(Assoc::After) => false,
                };
                (range.start..=range.end).contains(&at)
                    && !(at == range.start && blocks_start)
                    && !(at == text_len && side != Some(Assoc::Before))
            }
            Kind::Quoted => (range.start..=range.end).contains(&at),
            Kind::Element | Kind::Unquoted => match side {
                Some(Assoc::Before) => range.start < at && at <= range.end,
                Some(Assoc::After) => range.contains(&at),
                None => range.start < at && at < range.end,
            },
        }
    }
}

pub(in crate::language) type PreviousStyles<'a> = (&'a [HtmlUnitMount], &'a ChangeDesc);

pub(in crate::language) fn stylesheet_donor<'a>(
    mounts: &'a [HtmlUnitMount],
    style: &UnitMountParser,
    old_start: usize,
) -> Option<(&'a Arc<SyntaxTree>, &'a [Range<usize>])> {
    let index = mounts.partition_point(|m| m.range.start < old_start);
    let mount = mounts.get(index)?;
    (mount.range.start == old_start && style.same_stylesheet(mount.stylesheet.as_ref()?))
        .then(|| (&mount.tree, mount.included_ranges()))
}

pub(super) struct MountRouting<'a, F> {
    pub(super) previous: Option<PreviousStyles<'a>>,
    pub(super) replaces_attribute: fn(&[u16]) -> bool,
    pub(super) on_mount: F,
    pub(super) retain_jsx_layout: bool,
}

pub(super) fn collect<'a>(
    tree: &'a SyntaxTree,
    text: &Text,
    source: &[u16],
    config: Mounts,
    routes: &[Route],
    routing: MountRouting<'_, impl FnMut(SyntaxNode<'a>)>,
) -> Result<Vec<HtmlUnitMount>, ParseError> {
    collect_inner(tree.root(), text, source, config, routes, routing, None)
}

/// A configured HTML tree over selected source ranges.
#[derive(Debug)]
pub(in crate::language) struct SparseHtml {
    pub(in crate::language) ranges: Vec<Range<usize>>,
    pub(in crate::language) tree: Arc<SyntaxTree>,
    pub(in crate::language) mounts: Vec<HtmlUnitMount>,
}

impl SparseHtml {
    pub(in crate::language) fn root(&self) -> SyntaxNode<'_> {
        self.tree
            .root_at(self.ranges[0].start)
            .expect("overlay ranges fit the source")
    }

    pub(in crate::language) fn contains(&self, position: usize, side: Option<Assoc>) -> bool {
        disjoint_contains(&self.ranges, position, side)
    }

    pub(in crate::language) fn mount_at(
        &self,
        position: usize,
        side: Assoc,
    ) -> Option<&HtmlUnitMount> {
        self.mount_at_side(position, Some(side))
    }

    fn mount_at_side(&self, position: usize, side: Option<Assoc>) -> Option<&HtmlUnitMount> {
        let end = self.ranges.last()?.end;
        let first = self
            .mounts
            .partition_point(|mount| mount.range.end < position);
        self.mounts[first..]
            .iter()
            .take_while(|mount| mount.range.start <= position)
            .find(|mount| mount.visible_at(position, side, end))
    }

    pub(in crate::language) fn data_facet_at(
        &self,
        position: usize,
        side: Assoc,
    ) -> Option<&LanguageFacet> {
        match self.mount_at(position, side) {
            Some(mount) => mount.data_facet(),
            None => self.tree.root().node_type()?.data_facet(),
        }
    }

    pub(in crate::language) fn data_at(
        &self,
        state: &StateContext<'_>,
        position: usize,
        side: Option<Assoc>,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        if let Some(mount) = self.mount_at_side(position, side) {
            return mount.data_at(UnitNode::sparse_html(self), state, position, side);
        }
        root_data(self.tree.root(), state)
    }

    pub(in crate::language) fn template_data_at(
        overlay: Option<&Self>,
        outer: SyntaxNode<'_>,
        state: &StateContext<'_>,
        position: usize,
        side: Option<Assoc>,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        // The unbracketed template overlay admits side zero only inside a
        // selected range. Test this before entering any bracketed HTML mount.
        match overlay.filter(|html| html.contains(position, side)) {
            Some(html) => html.data_at(state, position, side),
            None => root_data(outer, state),
        }
    }
}

fn root_data(
    node: SyntaxNode<'_>,
    state: &StateContext<'_>,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    match node.node_type().and_then(|row| row.data_facet()) {
        Some(facet) => facet.read_utf16(state),
        None => Ok(Vec::new()),
    }
}

struct Selection<'a, 'r> {
    node: SyntaxNode<'a>,
    parser: Parser<'r>,
    kind: Kind,
    range: Range<usize>,
    segments: Vec<Range<usize>>,
    element: Option<Range<usize>>,
    masked: bool,
}

// Use the same route order and punched input ranges for direct and staged trees.
fn scan<'a, 'r, E>(
    root: SyntaxNode<'a>,
    source: &[u16],
    config: Mounts,
    routes: &'r [Route],
    included: Option<&[Range<usize>]>,
    routing: (usize, fn(&[u16]) -> bool),
    mut visit: impl FnMut(Selection<'a, 'r>) -> Result<bool, E>,
) -> Result<(), E> {
    let (cutoff, replaces_attribute) = routing;
    let mut previous = None;
    let css = !matches!(config, Mounts::None);
    if !css && routes.is_empty() {
        return Ok(());
    }
    let scripts = matches!(config, Mounts::Stock);
    let has_elements = routes
        .iter()
        .any(|route| matches!(route, Route::Element { .. }));
    let mut pending = vec![(root, None::<SyntaxNode<'_>>)];
    while let Some((node, parent)) = pending.pop() {
        let anchor = node.range();
        if anchor.start >= cutoff {
            continue;
        }
        let masked = node.term() == ATTRIBUTE && replaces_attribute(&source[anchor.clone()]);
        let route = match node.term() {
            ELEMENT if has_elements => element_overlay(node, source, routes),
            STYLE_TEXT | SCRIPT_TEXT | TEXTAREA_TEXT => parent.and_then(|element| {
                let open = element.children().next()?;
                let body = match node.term() {
                    SCRIPT_TEXT => HtmlRawBody::Script,
                    STYLE_TEXT => HtmlRawBody::Style,
                    _ => HtmlRawBody::Textarea,
                };
                let parser =
                    raw_parser(body, open, source, routes).or_else(|| match node.term() {
                        STYLE_TEXT if css => {
                            let (mime, lang) = type_and_lang(open, source);
                            accepts_css(mime, lang).then_some(Parser::Css(CssTop::Sheet))
                        }
                        SCRIPT_TEXT => {
                            if scripts {
                                let (mime, lang) = type_and_lang(open, source);
                                script_parser(mime, lang)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    })?;
                let mut replaced_attribute = false;
                let mut masked_overlay = false;
                for child in open.children().filter(|child| {
                    child.term() == ATTRIBUTE && replaces_attribute(&source[child.range()])
                }) {
                    replaced_attribute = true;
                    masked_overlay |=
                        has_attribute_overlay(child, Some(open), source, config, routes);
                }
                let kind = body_kind(
                    element,
                    open,
                    &anchor,
                    previous.as_ref(),
                    replaced_attribute,
                    masked_overlay,
                );
                Some((parser, kind, anchor.clone()))
            }),
            ATTRIBUTE => custom_attribute(node, parent, source, routes).or_else(|| {
                (css && !masked)
                    .then(|| attribute_overlay(node, source, scripts))
                    .flatten()
            }),
            _ => None,
        };
        if let Some((parser, kind, range)) = route {
            // parseMixed intersects parser input with the enclosing overlay,
            // but keeps the original mount position and extent for tree lookup.
            // Attribute mounts on the opener are outside the body overlay.
            if matches!(kind, Kind::Element)
                && let Some(open) = node.children().next()
            {
                pending.push((open, Some(node)));
            }
            let segments = match included {
                Some(included) if !range.is_empty() => {
                    let mut segments = intersect(included, range.clone());
                    if segments.is_empty() {
                        continue;
                    }
                    if segments.as_slice() == std::slice::from_ref(&range) {
                        segments.clear();
                    }
                    segments
                }
                Some(included)
                    if !disjoint_contains(included, range.start, Some(Assoc::Before))
                        && !disjoint_contains(included, range.start, Some(Assoc::After)) =>
                {
                    continue;
                }
                _ => Vec::new(),
            };
            if visit(Selection {
                element: parent
                    .filter(|_| node.term() == SCRIPT_TEXT)
                    .map(SyntaxNode::range),
                node,
                parser,
                kind,
                range,
                segments,
                masked,
            })? {
                previous = Some(anchor);
            }
        } else {
            pending.extend(node.children().rev().map(|child| (child, Some(node))));
        }
    }
    Ok(())
}

pub(super) fn collect_inner<'a>(
    root: SyntaxNode<'a>,
    text: &Text,
    source: &[u16],
    config: Mounts,
    routes: &[Route],
    MountRouting {
        replaces_attribute,
        mut on_mount,
        retain_jsx_layout,
        previous,
    }: MountRouting<'_, impl FnMut(SyntaxNode<'a>)>,
    included: Option<&[Range<usize>]>,
) -> Result<Vec<HtmlUnitMount>, ParseError> {
    let mut mounts = Vec::new();
    let previous = previous.map(|(mounts, changes)| (mounts, changes, changes.inverted()));
    scan(
        root,
        source,
        config,
        routes,
        included,
        (usize::MAX, replaces_attribute),
        |Selection {
             node,
             parser,
             kind,
             range,
             segments,
             masked,
             ..
         }| {
            let style = parser.stylesheet();
            let parsed = if let Some(style) = style {
                let ranges = if segments.is_empty() {
                    std::slice::from_ref(&range)
                } else {
                    &segments
                };
                let donor = previous.as_ref().and_then(|(mounts, changes, inverse)| {
                    let start =
                        inverse.map_pos(range.start, Assoc::After, crate::MapMode::Simple)?;
                    let (tree, ranges) = stylesheet_donor(mounts, style, start)?;
                    Some((tree, ranges, *changes))
                });
                style.parse_with_previous(source, ranges, donor)
            } else if matches!(parser, Parser::Custom(_)) && segments.is_empty() {
                parser.parse_ranges(source, std::slice::from_ref(&range))
            } else if segments.is_empty() {
                parser
                    .parse(&source[range.clone()], retain_jsx_layout)
                    .map(Arc::new)
                    .map_err(|error| error.map_offset(|at| range.start + at))
            } else {
                parser.parse_ranges(source, &segments)
            };
            let tree = match parsed {
                Ok(tree) => tree,
                Err(_) if included.is_some() && !matches!(parser, Parser::Custom(_)) => {
                    return Ok(false);
                }
                Err(error) => return Err(error),
            };
            // The base wrapper runs first. Its configured parser can reject
            // the update even if Angular or Vue later replaces this attribute.
            if masked {
                return Ok(false);
            }
            let text = text.slice(range.clone()).expect("HTML mount in source");
            on_mount(node);
            mounts.push(HtmlUnitMount {
                stylesheet: style.cloned(),
                range,
                segments,
                text,
                kind,
                anchor: node.range(),
                services: match parser {
                    Parser::Css(_) => ChildServices::Css(OnceLock::new()),
                    Parser::Javascript(options, _) => ChildServices::Javascript {
                        scopes: LocalScopes::default(),
                        jsx: options.jsx,
                    },
                    Parser::Custom(_) => ChildServices::for_tree(&tree),
                },
                tree,
            });
            Ok(true)
        },
    )?;
    if mounts.iter().any(HtmlUnitMount::is_element_body) {
        mounts.sort_by_key(|mount| mount.range.start);
    }
    Ok(mounts)
}

pub(super) fn mixed_children(
    root: SyntaxNode<'_>,
    source: &[u16],
    config: Mounts,
    routes: &[Route],
    included: &[Range<usize>],
    cutoff: usize,
    replaces: fn(&[u16]) -> bool,
) -> Vec<crate::language::template_mixed::Child> {
    use crate::language::template_mixed::{Child, LayerParser};
    let mut children = Vec::new();
    let result: Result<_, std::convert::Infallible> = scan(
        root,
        source,
        config,
        routes,
        Some(included),
        (cutoff, replaces),
        |s| {
            let parser = match s.parser {
                Parser::Css(_) => LayerParser::Stylesheet(s.parser.stylesheet().unwrap().clone()),
                Parser::Javascript(options, top) => {
                    LayerParser::Javascript(javascript_language(options).clone(), top)
                }
                Parser::Custom(custom) => LayerParser::custom(custom),
            };
            let overlay = !matches!(s.kind, Kind::Body { .. });
            let mut child = Child::new(
                parser,
                s.node.range(),
                if s.segments.is_empty() {
                    vec![s.range.clone()]
                } else {
                    s.segments
                },
            );
            child.overlay = overlay.then(|| vec![s.range]);
            child.element = s.element;
            child.html_kind = Some(s.kind);
            child.hidden = s.masked;
            children.push(child);
            Ok(!s.masked)
        },
    );
    let Ok(()) = result;
    children
}

fn intersect(included: &[Range<usize>], span: Range<usize>) -> Vec<Range<usize>> {
    let first = included.partition_point(|part| part.end < span.start);
    included[first..]
        .iter()
        .take_while(|part| part.start <= span.end)
        .filter_map(|part| {
            let range = part.start.max(span.start)..part.end.min(span.end);
            (range.start < range.end || span.is_empty()).then_some(range)
        })
        .collect()
}

pub(in crate::language) fn mount_on<'a>(
    mounts: &'a [HtmlUnitMount],
    node: SyntaxNode<'_>,
) -> Option<&'a HtmlUnitMount> {
    let span = node.range();
    let start = match node.name() {
        "Element" => node.children().next()?.range().end,
        "ScriptText" | "StyleText" | "TextareaText" => span.start,
        "Attribute" => attribute_value(node)?.1.start,
        _ => return None,
    };
    let first = mounts.partition_point(|mount| mount.range.start < start);
    mounts[first..]
        .iter()
        .take_while(|mount| mount.range.start == start)
        .find(|mount| {
            mount.anchor == span
                && match node.name() {
                    "Element" => mount.is_element_body(),
                    "Attribute" => matches!(mount.kind, Kind::Quoted | Kind::Unquoted),
                    _ => !mount.is_overlay(),
                }
        })
}

pub(in crate::language) fn mount_regions(
    mounts: &[HtmlUnitMount],
    facet: &LanguageFacet,
) -> Vec<Range<usize>> {
    let mut regions: Vec<Range<usize>> = Vec::new();
    for mount in mounts
        .iter()
        .filter(|mount| mount.data_facet() == Some(facet))
    {
        if mount.is_element_body() {
            // findRegions stops at a matching mount on the Element; it does
            // not visit matching attribute mounts in that element's opener.
            while regions
                .last()
                .is_some_and(|range| range.start >= mount.anchor.start)
            {
                regions.pop();
            }
        }
        regions.push(mount.range());
    }
    regions
}

pub(in crate::language) fn mount_parent<'a>(
    mut parent: SyntaxNode<'a>,
    mounts: &[HtmlUnitMount],
    mount: &HtmlUnitMount,
) -> Option<SyntaxNode<'a>> {
    let anchor = mount.anchor();
    loop {
        let child = parent.children().find(|child| {
            let span = child.range();
            span.start <= anchor.start && anchor.end <= span.end
        })?;
        if child.range() == *anchor && mount_on(mounts, child).is_some() {
            return Some(if mount.is_overlay() { child } else { parent });
        }
        parent = child;
    }
}

fn body_kind(
    element: SyntaxNode<'_>,
    open: SyntaxNode<'_>,
    body: &Range<usize>,
    previous: Option<&Range<usize>>,
    replaced_attribute: bool,
    masked_overlay: bool,
) -> Kind {
    let open = open.range();
    let span = element.range();
    // Angular replaces attributes after stock nesting. A masked stock
    // overlay still affects that first pass.
    let opener_has_overlay =
        masked_overlay || previous.is_some_and(|m| open.start <= m.start && m.end <= open.end);
    // A neutral lookup skips the opener at its end. It still cannot enter
    // an anonymous tree that starts at the body edge. This wrapper comes
    // from splitting the shared buffer at an attribute overlay, or from
    // materializing the body in a separate buffer that also holds the close.
    let blocks_neutral_edge = if span.len() <= BUFFER_LENGTH {
        opener_has_overlay
    } else {
        span.end > body.end && span.end - body.start <= BUFFER_LENGTH
    };
    Kind::Body {
        // Unlike a neutral lookup, a left lookup enters a standalone opener
        // (including one materialized by an Angular-only replacement).
        blocks_left_edge: blocks_neutral_edge
            || open.len() > BUFFER_LENGTH
            || opener_has_overlay
            || replaced_attribute,
        blocks_neutral_edge,
    }
}

fn eq_ascii(units: &[u16], ascii: &[u8]) -> bool {
    units.len() == ascii.len()
        && units
            .iter()
            .copied()
            .eq(ascii.iter().copied().map(u16::from))
}

fn named_attributes<'a, 'node>(
    open: SyntaxNode<'node>,
    source: &'a [u16],
) -> impl Iterator<Item = (&'a [u16], SyntaxNode<'node>)> {
    open.children()
        .filter(|node| node.term() == ATTRIBUTE)
        .filter_map(move |attr| {
            let name = attr.children().find(|node| node.term() == ATTRIBUTE_NAME)?;
            Some((&source[name.range()], attr))
        })
}

fn route_attribute_value<'a>(attr: SyntaxNode<'_>, source: &'a [u16]) -> &'a [u16] {
    attr.children()
        .find_map(|node| {
            let range = node.range();
            match node.term() {
                // This is not the attribute overlay rule.
                QUOTED if range.len() >= 2 => Some(&source[range.start + 1..range.end - 1]),
                QUOTED => Some(&[][..]),
                UNQUOTED => Some(&source[range]),
                _ => None,
            }
        })
        .unwrap_or(&[])
}

fn type_and_lang<'a>(open: SyntaxNode<'_>, source: &'a [u16]) -> (&'a [u16], &'a [u16]) {
    let (mut lang, mut mime) = (&[][..], &[][..]);
    for (name, attr) in named_attributes(open, source) {
        if eq_ascii(name, b"lang") {
            lang = route_attribute_value(attr, source);
        } else if eq_ascii(name, b"type") {
            mime = route_attribute_value(attr, source);
        }
    }
    (mime, lang)
}

fn element_overlay<'a>(
    element: SyntaxNode<'_>,
    source: &[u16],
    routes: &'a [Route],
) -> Option<(Parser<'a>, Kind, Range<usize>)> {
    let open = element.children().next()?;
    let tag = source_tag(open, source);
    let close = element.children().next_back()?;
    // Raw and noMatch closers have the same name, not the same term.
    let range = open.range().end..if close.term() == CLOSE_TAG {
        close.range().start
    } else {
        element.range().end
    };
    if range.is_empty() {
        return None;
    }
    let mut attrs = None;
    routes.iter().find_map(|route| match route {
        Route::Element {
            tag: target,
            accepts,
            parser,
        } if tag == target
            && accepts(attrs.get_or_insert_with(|| {
                named_attributes(open, source)
                    .map(|(name, attr)| (name, route_attribute_value(attr, source)))
                    .collect()
            })) =>
        {
            Some((Parser::Custom(parser), Kind::Element, range.clone()))
        }
        _ => None,
    })
}

fn raw_parser<'a>(
    body: HtmlRawBody,
    open: SyntaxNode<'_>,
    source: &[u16],
    routes: &'a [Route],
) -> Option<Parser<'a>> {
    let mut attrs = None;
    routes.iter().find_map(|route| match route {
        Route::Raw {
            body: target,
            accepts,
            parser,
        } if *target == body
            && accepts(attrs.get_or_insert_with(|| {
                named_attributes(open, source)
                    .map(|(name, attr)| (name, route_attribute_value(attr, source)))
                    .collect()
            })) =>
        {
            Some(Parser::Custom(parser))
        }
        _ => None,
    })
}

// The pin returns a space, not the empty string, for a missing TagName.
fn source_tag<'a>(open: SyntaxNode<'_>, source: &'a [u16]) -> &'a [u16] {
    open.children()
        .find(|n| n.name() == "TagName")
        .map_or(&[32], |n| &source[n.range()])
}

fn custom_attribute<'a>(
    node: SyntaxNode<'_>,
    open: Option<SyntaxNode<'_>>,
    source: &[u16],
    routes: &'a [Route],
) -> Option<(Parser<'a>, Kind, Range<usize>)> {
    let name = &source[node.children().next()?.range()];
    let (kind, range) = attribute_value(node)?;
    let parser = routes.iter().find_map(|route| match route {
        Route::Attribute {
            name: target,
            tag,
            parser,
        } if name == target
            && tag
                .as_ref()
                .is_none_or(|tag| open.is_some_and(|open| source_tag(open, source) == tag)) =>
        {
            Some(parser)
        }
        _ => None,
    })?;
    Some((Parser::Custom(parser), kind, range))
}

// The pins use case-insensitive regexps without Unicode folding. No space
// trimming or HTML entity decoding applies.
fn strip_prefix<'a>(value: &'a [u16], prefix: &[u8]) -> Option<&'a [u16]> {
    let (start, tail) = value.split_at_checked(prefix.len())?;
    eq_ascii_caseless(start, prefix).then_some(tail)
}

fn eq_ascii_caseless(value: &[u16], ascii: &[u8]) -> bool {
    value.len() == ascii.len()
        && value.iter().zip(ascii).all(|(&unit, &byte)| {
            u8::try_from(unit).is_ok_and(|unit| unit.eq_ignore_ascii_case(&byte))
        })
}

fn accepts_css(mime: &[u16], lang: &[u16]) -> bool {
    if !lang.is_empty() && !eq_ascii(lang, b"css") {
        return false;
    }
    if mime.is_empty() {
        return true;
    }
    let mime = strip_prefix(mime, b"text/").unwrap_or(mime);
    let mime = strip_prefix(mime, b"x-").unwrap_or(mime);
    eq_ascii_caseless(mime, b"css") || eq_ascii_caseless(mime, b"stylesheet")
}

fn script_parser(mime: &[u16], lang: &[u16]) -> Option<Parser<'static>> {
    // Match the first pinned route. Only the regex-based routes ignore case.
    let js = JavascriptOptions::default();
    let application = strip_prefix(mime, b"application/");
    let options = if eq_ascii(mime, b"text/typescript") || eq_ascii(lang, b"ts") {
        JavascriptOptions {
            typescript: true,
            ..js
        }
    } else if eq_ascii(mime, b"text/babel") || eq_ascii(mime, b"text/jsx") {
        JavascriptOptions { jsx: true, ..js }
    } else if eq_ascii(mime, b"text/typescript-jsx") {
        JavascriptOptions {
            typescript: true,
            jsx: true,
        }
    } else if eq_ascii_caseless(mime, b"importmap")
        || eq_ascii_caseless(mime, b"speculationrules")
        || application.is_some_and(is_json_type)
    {
        return Some(Parser::Javascript(js, JavascriptTop::SingleExpression));
    } else {
        if !mime.is_empty() && !eq_ascii_caseless(mime, b"module") {
            let subtype = strip_prefix(mime, b"text/").or(application)?;
            let subtype = strip_prefix(subtype, b"x-").unwrap_or(subtype);
            if !eq_ascii_caseless(subtype, b"javascript")
                && !eq_ascii_caseless(subtype, b"ecmascript")
            {
                return None;
            }
        }
        js
    };
    Some(Parser::Javascript(options, JavascriptTop::Script))
}

fn is_json_type(subtype: &[u16]) -> bool {
    eq_ascii_caseless(subtype, b"json")
        || (subtype.len() > 5 && {
            let (prefix, suffix) = subtype.split_at(subtype.len() - 5);
            eq_ascii_caseless(suffix, b"+json")
                && prefix
                    .iter()
                    .all(|unit| !matches!(unit, 10 | 13 | 0x2028 | 0x2029))
        })
}

pub(super) fn has_attribute_overlay(
    node: SyntaxNode<'_>,
    parent: Option<SyntaxNode<'_>>,
    source: &[u16],
    mounts: Mounts,
    routes: &[Route],
) -> bool {
    custom_attribute(node, parent, source, routes).is_some()
        || (!matches!(mounts, Mounts::None)
            && attribute_overlay(node, source, matches!(mounts, Mounts::Stock)).is_some())
}

fn attribute_overlay(
    node: SyntaxNode<'_>,
    source: &[u16],
    scripts: bool,
) -> Option<(Parser<'static>, Kind, Range<usize>)> {
    let parser = attribute_parser(node, source, scripts)?;
    let (kind, range) = attribute_value(node)?;
    Some((parser, kind, range))
}

fn attribute_parser(
    node: SyntaxNode<'_>,
    source: &[u16],
    scripts: bool,
) -> Option<Parser<'static>> {
    let name = &source[node.children().next()?.range()];
    if eq_ascii(name, b"style") {
        return Some(Parser::Css(CssTop::Styles));
    }
    // The pin matches this fixed list, not arbitrary `on*` names.
    const EVENTS: &str = "onbeforeunload oncopy oncut ondragstart ondragover ondragleave \
        ondragenter ondragend ondrag onpaste onfocus onblur onchange onclick onload \
        onmousedown onmouseenter onmouseleave onmouseup onkeydown onkeyup onresize onscroll onunload";
    (scripts
        && EVENTS
            .split_ascii_whitespace()
            .any(|event| eq_ascii(name, event.as_bytes())))
    .then(|| Parser::Javascript(JavascriptOptions::default(), JavascriptTop::Script))
}

fn attribute_value(node: SyntaxNode<'_>) -> Option<(Kind, Range<usize>)> {
    let value = node.children().next_back()?;
    let mut range = value.range();
    let kind = match value.term() {
        QUOTED => {
            // The pin checks `last.isError` on a SyntaxNode, not on its
            // NodeType. It always drops the last unit, also in recovery.
            range.start += 1;
            range.end = range.end.checked_sub(1)?;
            Kind::Quoted
        }
        UNQUOTED => Kind::Unquoted,
        _ => return None,
    };
    (!range.is_empty()).then_some((kind, range))
}
