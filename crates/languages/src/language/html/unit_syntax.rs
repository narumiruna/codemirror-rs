use codemirror_syntax::ColdMountLookup;
use std::{
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        UnitMountParser,
        lezer::{
            LanguageFacet, NodePropSource, NodeType, NodeTypes, ParseError, SyntaxNode, SyntaxTree,
            UnitNode, fold_unit_node, unit_bracket_provider, unit_indent, unit_quote_provider,
        },
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        },
    },
    language_data::{JsonLanguage, NativeLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateField, Text},
};

use super::{
    HtmlOptions, HtmlRawBody, HtmlUnitAttributes, HtmlUnitMount, parse_raw_utf16,
    parse_raw_utf16_ranges, tables,
    unit_mounts::{self, Mounts, Route, SparseHtml},
    unit_rows,
};

const KIND: NativeLanguage = NativeLanguage::Html;

/// An HTML Document parser for a lossless editor. Stock mounts are opt-in.
/// Clones share one attachment identity.
#[derive(Clone, Debug)]
pub struct HtmlLanguage {
    options: HtmlOptions,
    strict: bool,
    mounts: Mounts,
    routes: Vec<Route>,
    rows: NodeTypes,
    // Clones share a provider and its identity; configurations get a new one.
    metadata: Extension,
}

/// The stock permissive HTML language, without nested parsers or input handlers.
pub fn html_language() -> &'static HtmlLanguage {
    static LANGUAGE: LazyLock<HtmlLanguage> = LazyLock::new(|| HtmlLanguage {
        options: HtmlOptions::default(),
        strict: false,
        mounts: Mounts::None,
        routes: Vec::new(),
        rows: unit_rows::stock_rows(),
        metadata: unit_language::metadata_provider(),
    });
    &LANGUAGE
}

impl HtmlLanguage {
    /// Select the HTML dialect and strict policy. `None` keeps that setting.
    pub fn configure(&self, options: Option<HtmlOptions>, strict: Option<bool>) -> Self {
        Self {
            options: options.unwrap_or(self.options),
            strict: strict.unwrap_or(self.strict),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Mount the stock CSS parsers on accepted `<style>` bodies and `style`
    /// attribute values in the lossless attachment. This does not enable stock
    /// script routes. Direct `parse_utf16` still returns the host grammar alone.
    /// The attachment publishes the child trees through [`HtmlUnitSyntax::mounts`].
    pub fn with_css_mounts(&self) -> Self {
        Self {
            mounts: Mounts::Css,
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Mount the stock CSS and JavaScript-family parsers in the lossless
    /// attachment. Script body routes include TypeScript, JSX, TSX, and
    /// JSON-like JavaScript expressions. Supported event attributes use
    /// JavaScript `Script` syntax. Direct `parse_utf16` still parses bare HTML.
    pub fn with_stock_mounts(&self) -> Self {
        // html() without parser options returns the shared htmlLanguage.
        static STOCK: LazyLock<HtmlLanguage> = LazyLock::new(|| html_language().stock_routes());
        if self.same_configuration(html_language()) {
            return STOCK.clone();
        }
        self.stock_routes()
    }

    fn stock_routes(&self) -> Self {
        Self {
            mounts: Mounts::Stock,
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Add a lossless JSON parser for `<script>` bodies accepted by `accepts`.
    /// Rules run in registration order before any enabled stock script routes.
    /// The first match uses its JSON handle's node properties, root facet, and
    /// strict policy. A parse failure does not fall through to the next rule.
    /// This does not enable stock mounts, install JSON extensions, or change
    /// the host-only result of [`Self::parse_utf16`]. The trusted predicate
    /// must be deterministic and must not perform I/O.
    pub fn with_json_script_mount(
        &self,
        accepts: impl Fn(&HtmlUnitAttributes<'_>) -> bool + Send + Sync + 'static,
        language: JsonLanguage,
    ) -> Self {
        self.with_raw_body_mount(
            HtmlRawBody::Script,
            accepts,
            UnitMountParser::json(&language),
        )
    }

    /// Add an ordered raw body parser before the stock routes. The predicate
    /// reads the opening tag's exact attribute names and unescaped source values.
    pub fn with_raw_body_mount(
        &self,
        body: HtmlRawBody,
        accepts: impl Fn(&HtmlUnitAttributes<'_>) -> bool + Send + Sync + 'static,
        parser: UnitMountParser,
    ) -> Self {
        self.with_route(Route::Raw {
            body,
            accepts: Arc::new(accepts),
            parser,
        })
    }

    /// Add an ordered element body parser. Ordinary names match the exact
    /// source spelling. The grammar treats script, style, and textarea as raw
    /// bodies, with bracketed edges rather than an element overlay.
    pub fn with_tag_mount(
        &self,
        tag: Vec<u16>,
        accepts: impl Fn(&HtmlUnitAttributes<'_>) -> bool + Send + Sync + 'static,
        parser: UnitMountParser,
    ) -> Self {
        let raw = match tag.as_slice() {
            [115, 99, 114, 105, 112, 116] => Some(HtmlRawBody::Script),
            [115, 116, 121, 108, 101] => Some(HtmlRawBody::Style),
            [116, 101, 120, 116, 97, 114, 101, 97] => Some(HtmlRawBody::Textarea),
            _ => None,
        };
        if let Some(body) = raw {
            return self.with_raw_body_mount(body, accepts, parser);
        }
        self.with_route(Route::Element {
            tag,
            accepts: Arc::new(accepts),
            parser,
        })
    }

    /// Add an ordered attribute parser. Names and optional tag names are
    /// case-sensitive source units. Quoted values exclude their delimiters.
    pub fn with_attribute_mount(
        &self,
        name: Vec<u16>,
        tag: Option<Vec<u16>>,
        parser: UnitMountParser,
    ) -> Self {
        // An empty tagName is falsy in configureNesting.
        self.with_route(Route::Attribute {
            name,
            tag: tag.filter(|t| !t.is_empty()),
            parser,
        })
    }

    fn with_route(&self, route: Route) -> Self {
        let mut result = self.clone();
        result.routes.push(route);
        result.metadata = unit_language::metadata_provider();
        result
    }

    /// Override typed node properties without changing tokenization or recovery.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self {
            rows: self.rows.extend(sources),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Read the HTML grammar rows in term order, including anonymous repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.rows.iter()
    }

    /// The stock HTML data facet. A configured root row can select a different facet.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        &unit_rows::HTML_DATA
    }

    /// Install a typed data row on the stock HTML facet in a lossless editor.
    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test whether the active root uses the stock facet at this UTF-16 position,
    /// including in Markdown, PHP, Jinja, and Liquid overlays.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole UTF-16 document when direct HTML wins, even if its root
    /// facet changed or was removed. For a Markdown, PHP, Jinja, or Liquid
    /// overlay, return the selected ranges if its root uses the stock facet.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, KIND, self.data_facet())
    }

    /// Parse exact UTF-16 units using this dialect and attach its typed rows.
    /// See [`parse_raw_utf16`] for offset and recovery rules.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16(source, self.options, self.strict).map(|tree| self.with_tree_rows(tree))
    }

    pub(in crate::language) fn stock_script_routes(&self) -> bool {
        matches!(self.mounts, Mounts::Stock) && self.routes.is_empty()
    }

    pub(in crate::language) fn bounded_routes(&self) -> bool {
        self.routes.iter().all(|route| match route {
            Route::Raw { parser, .. }
            | Route::Element { parser, .. }
            | Route::Attribute { parser, .. } => parser.is_bounded(),
        })
    }

    pub(in crate::language) fn mixed_children(
        &self,
        root: SyntaxNode<'_>,
        units: &[u16],
        included: &[Range<usize>],
        cutoff: usize,
        replaces: fn(&[u16]) -> bool,
    ) -> Vec<crate::language::template_mixed::Child> {
        unit_mounts::mixed_children(
            root,
            units,
            self.mounts,
            &self.routes,
            included,
            cutoff,
            replaces,
        )
    }

    pub(in crate::language) fn mixed_grammar(&self) -> crate::language::template_mixed::Grammar {
        (
            super::lr::raw_parser(self.options).raw(),
            self.rows.clone(),
            KIND,
            self.strict,
        )
    }

    pub(in crate::language) fn parse_sparse(
        &self,
        text: &Text,
        source: &[u16],
        ranges: Vec<Range<usize>>,
    ) -> Result<Option<SparseHtml>, ParseError> {
        let Some(first) = ranges.first() else {
            return Ok(None);
        };
        let tree = self.with_tree_rows(parse_raw_utf16_ranges(
            source,
            &ranges,
            self.options,
            self.strict,
        )?);
        let root = tree
            .root_at(first.start)
            .expect("overlay ranges fit the source");
        let mounts = unit_mounts::collect_inner(
            root,
            text,
            source,
            self.mounts,
            &self.routes,
            unit_mounts::MountRouting {
                previous: None,
                replaces_attribute: |_| false,
                on_mount: |_| (),
                retain_jsx_layout: false,
            },
            Some(&ranges),
        )?;
        Ok(Some(SparseHtml {
            ranges,
            tree: Arc::new(tree),
            mounts,
        }))
    }

    pub(in crate::language) fn same_configuration(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }

    fn with_tree_rows(&self, tree: SyntaxTree) -> SyntaxTree {
        tree.with_node_types(KIND.highlight_id(), self.rows.clone())
    }

    /// Attach synchronous HTML base syntax to a lossless editor. Only the
    /// winning unit language parses. Edits reparse the full document in exact
    /// units, with one LF per stored break. Parser failure rejects the state change.
    ///
    /// The tree supplies language data, highlighting, syntax motion and parent
    /// selection, bracket matching, indentation, folding, and opt-in bidi
    /// marks. Use [`Self::with_css_mounts`] for CSS only, or
    /// [`Self::with_stock_mounts`] for CSS and JavaScript-family mounts. Use
    /// [`Self::with_json_script_mount`] for configured JSON script routes.
    /// Bidi traversal enters body mounts but not attribute overlays.
    /// This extension does not install completion sources or tag input handlers.
    pub fn utf16_extension(&self) -> Extension {
        static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
            fold_syntax_provider(|state| {
                html_syntax_utf16(state)
                    .expect("resolved HTML unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            })
        });
        static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
            indent_syntax_provider(|state| {
                html_syntax_utf16(state)
                    .expect("resolved HTML unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            })
        });
        let root_data = self
            .rows
            .get(tables::TOP_RULE[1])
            .and_then(NodeType::data_facet);
        Extension::group([
            unit_language::register(KIND, root_data, ACTIVE.of(self.clone())),
            self.metadata.clone(),
            FOLDS.clone(),
            INDENTATION.clone(),
            unit_bracket_provider(),
            unit_quote_provider(),
        ])
    }
}

static ACTIVE: LazyLock<Facet<HtmlLanguage, Option<HtmlLanguage>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&HtmlLanguage]| inputs.first().map(|value| (**value).clone()))
});

fn active(state: &StateContext<'_>) -> Result<Option<HtmlLanguage>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

static SYNTAX: LazyLock<StateField<Option<Arc<HtmlUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|language| HtmlUnitSyntax::parse(language, state.text(), None))
                .transpose()
        },
        |previous: &Option<Arc<HtmlUnitSyntax>>, update| {
            let state = update.state();
            let Some(language) = active(state)? else {
                return Ok(None);
            };
            if update.changes().is_empty()
                && let Some(previous) = previous
                && previous.language.same_configuration(&language)
            {
                return Ok(Some(previous.clone()));
            }
            let donors = previous
                .as_ref()
                .filter(|p| p.language.same_configuration(&language))
                .map(|p| (p.mounts(), update.changes()));
            HtmlUnitSyntax::parse(language, state.text(), donors).map(Some)
        },
    )
});

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

/// HTML syntax and its mounts for one immutable lossless editor snapshot.
pub struct HtmlUnitSyntax {
    language: HtmlLanguage,
    text: Text,
    tree: SyntaxTree,
    mounts: Vec<HtmlUnitMount>,
    completion_quote: Mutex<Option<Range<usize>>>,
    cold_lookup: Option<ColdMountLookup>,
}

#[derive(Clone, Copy)]
enum ColdLayout {
    Disabled,
    Direct,
    RetainForTemplate,
}

impl HtmlUnitSyntax {
    pub(in crate::language) fn from_template_layers(
        language: HtmlLanguage,
        text: &Text,
        tree: SyntaxTree,
        mounts: Vec<HtmlUnitMount>,
    ) -> Self {
        Self {
            language,
            text: text.clone(),
            tree,
            mounts,
            cold_lookup: None,
            completion_quote: Mutex::default(),
        }
    }

    fn parse(
        language: HtmlLanguage,
        text: &Text,
        previous: Option<super::PreviousStyles<'_>>,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let cold = if !matches!(language.mounts, Mounts::None) || !language.routes.is_empty() {
            ColdLayout::Direct
        } else {
            ColdLayout::Disabled
        };
        Self::parse_attachment(language, text, &text.to_units(), |_| false, cold, previous)
            .map(Arc::new)
    }

    // Retain the HTML layout for the template wrapper. Do not parse HTML
    // attribute overlays that the template replaces.
    pub(in crate::language) fn parse_units_retaining_layout(
        language: HtmlLanguage,
        text: &Text,
        units: &[u16],
        replaces_attribute: fn(&[u16]) -> bool,
        previous: Option<super::PreviousStyles<'_>>,
    ) -> Result<Self, ConfigurationError> {
        Self::parse_attachment(
            language,
            text,
            units,
            replaces_attribute,
            ColdLayout::RetainForTemplate,
            previous,
        )
    }

    pub(in crate::language) fn discard_cold_layout(&mut self) {
        self.tree.discard_cold_layout();
    }

    /// Hide HTML descendants inside a configured element body, but keep
    /// attributes on the opener available to template replacements.
    pub(in crate::language) fn covered_by_element(&self, range: &Range<usize>) -> bool {
        let index = self
            .mounts
            .partition_point(|mount| mount.range().end <= range.start);
        self.mounts.get(index).is_some_and(|mount| {
            mount.is_element_body()
                && mount.range().start <= range.start
                && range.end <= mount.range().end
        })
    }

    pub(in crate::language) fn has_attribute_overlay(
        &self,
        node: SyntaxNode<'_>,
        parent: Option<SyntaxNode<'_>>,
        units: &[u16],
    ) -> bool {
        unit_mounts::has_attribute_overlay(
            node,
            parent,
            units,
            self.language.mounts,
            &self.language.routes,
        )
    }

    fn parse_attachment(
        language: HtmlLanguage,
        text: &Text,
        units: &[u16],
        replaces_attribute: fn(&[u16]) -> bool,
        cold: ColdLayout,
        previous: Option<super::PreviousStyles<'_>>,
    ) -> Result<Self, ConfigurationError> {
        let mut tree = if !matches!(cold, ColdLayout::Disabled) {
            super::lr::parse_cold_stock_utf16(units, language.options, language.strict)
                .map(|tree| language.with_tree_rows(tree))
        } else {
            language.parse_utf16(units)
        }
        .map_err(ConfigurationError::StrictSyntax)?;
        let mut anchors = Vec::new();
        let mounts = unit_mounts::collect(
            &tree,
            text,
            units,
            language.mounts,
            &language.routes,
            unit_mounts::MountRouting {
                previous,
                replaces_attribute,
                on_mount: |node| {
                    if matches!(cold, ColdLayout::Direct) {
                        anchors.push(node);
                    }
                },
                retain_jsx_layout: matches!(cold, ColdLayout::Direct),
            },
        )
        .map_err(ConfigurationError::StrictSyntax)?;
        // An element mount can enclose another anchor on its opener. The
        // projection expects independent anchors in mount index order.
        let cold_lookup = if matches!(cold, ColdLayout::Direct)
            && anchors
                .iter()
                .zip(&mounts)
                .all(|(n, m)| n.range() == *m.anchor())
        {
            mounts
                .iter()
                .any(HtmlUnitMount::is_jsx)
                .then(|| tree.cold_mount_lookup_with_after(&anchors))
                .flatten()
                .or_else(|| tree.cold_mount_lookup(&anchors))
        } else {
            None
        };
        if !matches!(cold, ColdLayout::RetainForTemplate) {
            tree.discard_cold_layout();
        }
        Ok(Self {
            language,
            text: text.clone(),
            tree,
            mounts,
            completion_quote: Mutex::new(None),
            cold_lookup,
        })
    }

    /// The active handle and its configured rows.
    pub fn language(&self) -> &HtmlLanguage {
        &self.language
    }

    /// The structured source text, including all stored content units.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The unmounted HTML tree in document UTF-16 coordinates.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }

    /// The mounts in source order, including zero-width bodies.
    pub fn mounts(&self) -> &[HtmlUnitMount] {
        &self.mounts
    }

    /// Find the mounted root that supplies data at this position and side.
    /// This visibility rule includes bracketed edges and is not an edit rule.
    pub fn mount_at(&self, position: usize, side: Assoc) -> Option<&HtmlUnitMount> {
        self.mount_at_side(position, Some(side))
    }

    pub(in crate::language) fn mount_at_side(
        &self,
        position: usize,
        side: Option<Assoc>,
    ) -> Option<&HtmlUnitMount> {
        let first = self
            .mounts
            .partition_point(|mount| mount.range().end < position);
        self.mounts[first..]
            .iter()
            .take_while(|mount| mount.range().start <= position)
            .find(|mount| mount.visible_at(position, side, self.text.len()))
    }

    pub(in crate::language) fn completion_mount_at(
        &self,
        position: usize,
    ) -> Option<&HtmlUnitMount> {
        let mut cached = self
            .completion_quote
            .lock()
            .expect("HTML completion lookup");
        // resolveInner(pos, -1) can retain the outer AttributeValue leaf
        // after a lookup at either quote. That leaf does not enter its mount.
        if cached
            .as_ref()
            .is_some_and(|span| span.start < position && position <= span.end)
        {
            return None;
        }
        let first = self
            .mounts
            .partition_point(|mount| mount.range().end.saturating_add(1) < position);
        *cached = self.mounts[first..]
            .iter()
            .take_while(|mount| mount.range().start <= position)
            .filter_map(HtmlUnitMount::quoted_value)
            .find(|span| position == span.start + 1 || position == span.end);
        self.mount_at(position, Assoc::Before)
            .filter(|mount| mount.range().start < position)
    }

    pub(in crate::language) fn mount_parent(
        &self,
        mount: &HtmlUnitMount,
    ) -> Option<SyntaxNode<'_>> {
        unit_mounts::mount_parent(self.tree.root(), &self.mounts, mount)
    }

    pub(in crate::language) fn mount_on(&self, node: SyntaxNode<'_>) -> Option<&HtmlUnitMount> {
        unit_mounts::mount_on(&self.mounts, node)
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
        numeric_side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        // An unsupported selector cannot enter an HTML Document child. Stock
        // bracketed mounts sit below the child, not directly on it.
        if let Some(lookup) = &self.cold_lookup {
            if let Some(index) = lookup.find(position, numeric_side, 0, |index| {
                self.mounts[index].cold_mount_boundary()
            }) {
                return self.mounts[index].data_at_numeric(
                    UnitNode::html(self),
                    state,
                    position,
                    side,
                    Some(numeric_side),
                    |probe, side| {
                        match side {
                            2.0 => lookup
                                .resolve_after(index, probe, |index| {
                                    self.mounts[index].is_overlay()
                                })?
                                .map_or(Some(false), |target| {
                                    self.mounts[target].jsx_enter_after(probe)
                                }),
                            // A forward scan that admits children before the probe
                            // can reach the opener but not its script after climbing.
                            -2.0 | 4.0 => Some(false),
                            _ => None,
                        }
                    },
                );
            }
        } else if matches!(numeric_side, -2.0 | -1.0 | 0.0 | 1.0 | 2.0 | 4.0)
            && let Some(mount) = self.mount_at_side(position, side)
        {
            return mount.data_at_numeric(
                UnitNode::html(self),
                state,
                position,
                side,
                Some(numeric_side),
                |_, _| None,
            );
        }
        if let Some(facet) = self.tree.root().node_type().and_then(NodeType::data_facet) {
            facet.read_utf16(state)
        } else {
            Ok(Vec::new())
        }
    }
}

impl FoldSyntax for HtmlUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_node(UnitNode::html(self), state, line, true, self.text.len())
    }
}

impl IndentSyntax for HtmlUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indent_node(UnitNode::html(self), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::node_bracket_gap(UnitNode::html(self), position)
    }
}

/// Read the current HTML snapshot without parsing.
/// Return `None` if direct HTML is not the active unit language.
pub fn html_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<HtmlUnitSyntax>>, ConfigurationError> {
    syntax_in_context(&state.context())
}

pub(in crate::language) fn syntax_in_context(
    state: &StateContext<'_>,
) -> Result<Option<Arc<HtmlUnitSyntax>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}
