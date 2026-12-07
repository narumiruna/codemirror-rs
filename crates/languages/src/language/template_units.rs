use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    autocomplete::utf16::CompletionSource,
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, StateContext, Text},
};

use super::{
    html::{HtmlLanguage, SparseHtml, html_language},
    jinja,
    lezer::{
        LanguageFacet, LrUnitIndent, LrUnitIndentContext, NodePropSource, NodeType, NodeTypes,
        ParseError, SyntaxNode, SyntaxTree, UnitNode, fold_unit_node, unit_bracket_provider,
        unit_indent,
    },
    liquid,
    template_html_overlay::{TemplateBase, TemplateHtmlOverlay, UnitMountParser},
    template_mixed::attachment::{self, Snapshot, Stage},
    unit_language,
    utf16::{
        FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        is_indent_whitespace,
    },
};

/// An installable Jinja or Liquid grammar for exact UTF-16 units.
/// Clones share one configuration and attachment identity. Use
/// [`Self::with_html_overlay`] to add HTML syntax to the typed snapshot.
#[derive(Clone, Debug)]
pub struct TemplateLanguage {
    config: Arc<Config>,
    extension: Extension,
}

#[derive(Clone, Debug)]
pub(super) struct Config {
    pub(super) kind: NativeLanguage,
    name: Arc<str>,
    strict: bool,
    rows: NodeTypes,
    html_base: Option<TemplateBase>,
}

/// The stock permissive Jinja outer grammar, without HTML mounts.
pub fn jinja_language() -> &'static TemplateLanguage {
    static LANGUAGE: LazyLock<TemplateLanguage> = LazyLock::new(|| {
        TemplateLanguage::new(Config {
            kind: NativeLanguage::Jinja,
            name: jinja::NAME.into(),
            strict: false,
            rows: jinja::unit_rows::stock_rows(),
            html_base: None,
        })
    });
    &LANGUAGE
}

/// The stock permissive Liquid outer grammar, without HTML mounts.
pub fn liquid_language() -> &'static TemplateLanguage {
    static LANGUAGE: LazyLock<TemplateLanguage> = LazyLock::new(|| {
        TemplateLanguage::new(Config {
            kind: NativeLanguage::Liquid,
            name: liquid::NAME.into(),
            strict: false,
            rows: liquid::unit_rows::stock_rows(),
            html_base: None,
        })
    });
    &LANGUAGE
}

impl TemplateLanguage {
    fn new(config: Config) -> Self {
        Self::build(config, false)
    }

    fn build(config: Config, stock: bool) -> Self {
        static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
            fold_syntax_provider(|state| {
                syntax_utf16(state)
                    .expect("resolved template unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            })
        });
        static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
            indent_syntax_provider(|state| {
                syntax_utf16(state)
                    .expect("resolved template unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            })
        });
        let config = Arc::new(config);
        let extension = Extension::group([
            attachment::register(attachment::Config::Template(config.clone()), stock, None),
            unit_language::metadata_provider(),
            FOLDS.clone(),
            INDENTATION.clone(),
            if config.html_base.is_some() {
                unit_bracket_provider()
            } else {
                Extension::default()
            },
        ]);
        Self { config, extension }
    }

    /// Create a distinct identity. `None` keeps the setting; an empty name also keeps the name.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self::new(Config {
            name: name
                .filter(|name| !name.is_empty())
                .map_or_else(|| self.config.name.clone(), Arc::from),
            strict: strict.unwrap_or(self.config.strict),
            ..self.config.as_ref().clone()
        })
    }

    /// Create a distinct identity with updated node rows. Parse rules do not change.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self::new(Config {
            rows: self.config.rows.extend(sources),
            ..self.config.as_ref().clone()
        })
    }

    /// Add the stock permissive HTML base and its stock CSS and script mounts.
    /// This does not install completion or input handlers. For a stock outer
    /// handle, return the mixed parser identity used by the stock bundle.
    pub fn with_html_overlay(&self) -> Self {
        static JINJA: LazyLock<TemplateLanguage> = LazyLock::new(|| {
            jinja_language().html_parser(&html_language().with_stock_mounts(), true)
        });
        static LIQUID: LazyLock<TemplateLanguage> = LazyLock::new(|| {
            liquid_language().html_parser(&html_language().with_stock_mounts(), true)
        });
        match self.config.kind {
            NativeLanguage::Jinja if Arc::ptr_eq(&self.config, &jinja_language().config) => {
                JINJA.clone()
            }
            NativeLanguage::Liquid if Arc::ptr_eq(&self.config, &liquid_language().config) => {
                LIQUID.clone()
            }
            _ => self.html_parser(&html_language().with_stock_mounts(), false),
        }
    }

    /// Parse the template's `Text` and `RawText` ranges with the given HTML
    /// dialect, root rows, strict policy, and nested routes. A strict base or
    /// configured JSON child error rejects the state change. This does not
    /// install the base's support extensions or change direct parsing.
    pub fn with_html_base(&self, base: &HtmlLanguage) -> Self {
        if base.same_configuration(&html_language().with_stock_mounts()) {
            return self.with_html_overlay();
        }
        self.html_parser(base, false)
    }

    fn html_parser(&self, base: &HtmlLanguage, stock: bool) -> Self {
        Self::build(
            Config {
                html_base: Some(TemplateBase::Html(base.clone())),
                ..self.config.as_ref().clone()
            },
            stock,
        )
    }

    /// Parse all selected template ranges together with a caller-supplied parser.
    pub fn with_base_parser(&self, parser: UnitMountParser) -> Self {
        Self::new(Config {
            html_base: Some(TemplateBase::Parser(parser)),
            ..self.config.as_ref().clone()
        })
    }

    pub fn name(&self) -> &str {
        &self.config.name
    }

    /// Grammar rows in term order, including skipped and anonymous rows.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.config.rows.iter()
    }

    /// Parse only the outer template grammar, without line normalization.
    /// Native parse limits apply in both modes; permissive parsing uses bounded LR recovery.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        self.config.parse(source)
    }

    /// Parser for a caller-driven mixed job using this configuration.
    pub fn mixed_parser(&self) -> super::TemplateMixedParser {
        self.config.mixed_parser()
    }

    /// Start a bounded outer parse. A staged tree can be used to find the
    /// disjoint selections for a mounted base at the same viewport cutoff.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> super::TemplateUnitParseJob {
        super::TemplateUnitParseJob::new(
            source,
            self.config.parser(),
            self.config.rows.clone(),
            self.config.kind,
            self.config.strict,
        )
    }

    /// Attach syntax and root metadata. The stock HTML overlay uses
    /// [`super::template_view_worker_utf16`]. Other configurations parse
    /// synchronously and preserve strict validation. The winner parses the
    /// accepted text with one LF per stored break and unchanged line content.
    /// Parse errors reject state changes. A first install into a state without
    /// a registered unit language also checks the starting text.
    /// This does not install completion sources or input handlers.
    pub fn utf16_extension(&self) -> Extension {
        self.extension.clone()
    }

    /// Attach this parser and register a source on its stock outer data facet.
    /// For Jinja, use its stock or configured UTF-16 completion source.
    /// This does not add HTML support, input handlers, or a completion session.
    pub fn utf16_extension_with_completion(&self, source: CompletionSource) -> Extension {
        Extension::group([
            self.utf16_extension(),
            self.utf16_data(LanguageData::default().with("autocomplete", source)),
        ])
    }

    /// The stock outer grammar facet shared by all configurations of this language.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        match self.config.kind {
            NativeLanguage::Jinja => jinja::unit_rows::stock_facet(),
            NativeLanguage::Liquid => liquid::unit_rows::stock_facet(),
            _ => unreachable!("outer template language"),
        }
    }

    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock facet, including at positions inside surrogate pairs.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Return the whole document when this grammar wins, even if its root facet changed.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, self.config.kind, self.data_facet())
    }
}

impl Config {
    fn parser(&self) -> &'static super::lezer::Parser {
        match self.kind {
            NativeLanguage::Jinja => &jinja::PARSER,
            NativeLanguage::Liquid => &liquid::PARSER,
            _ => unreachable!("outer template language"),
        }
    }

    pub(super) fn mixed_parser(&self) -> super::TemplateMixedParser {
        super::TemplateMixedParser::outer(
            (
                self.parser().raw(),
                self.rows.clone(),
                self.kind,
                self.strict,
            ),
            self.html_base.clone(),
        )
    }

    fn parse(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        let parse = match self.kind {
            NativeLanguage::Jinja => jinja::parse_raw_utf16,
            NativeLanguage::Liquid => liquid::parse_raw_utf16,
            _ => unreachable!("outer template language"),
        };
        parse(source, self.strict)
            .map(|tree| tree.with_node_types(self.kind.highlight_id(), self.rows.clone()))
    }
}

pub(super) fn syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<TemplateUnitSyntax>>, ConfigurationError> {
    syntax_in_context(&state.context())
}

pub(super) fn syntax_in_context(
    state: &StateContext<'_>,
) -> Result<Option<Arc<TemplateUnitSyntax>>, ConfigurationError> {
    Ok(match attachment::snapshot(state)? {
        Some(Snapshot::Template(syntax)) => Some(syntax),
        _ => None,
    })
}

/// Read the published Jinja snapshot without parsing. Returns `None` if Jinja did not win.
pub fn jinja_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<TemplateUnitSyntax>>, ConfigurationError> {
    Ok(syntax_utf16(state)?.filter(|syntax| syntax.config.kind == NativeLanguage::Jinja))
}

/// Read the published Liquid snapshot without parsing. Returns `None` if Liquid did not win.
pub fn liquid_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<TemplateUnitSyntax>>, ConfigurationError> {
    Ok(syntax_utf16(state)?.filter(|syntax| syntax.config.kind == NativeLanguage::Liquid))
}

/// An adopted template snapshot with exact UTF-16 positions.
pub struct TemplateUnitSyntax {
    config: Arc<Config>,
    text: Text,
    tree: SyntaxTree,
    html_overlay: Option<TemplateHtmlOverlay>,
}

impl TemplateUnitSyntax {
    pub(in crate::language) fn from_stage(
        config: Arc<Config>,
        text: &Text,
        stage: Stage,
    ) -> Arc<Self> {
        let (tree, overlay) = stage.outer(text);
        Arc::new(Self {
            config,
            tree,
            text: text.clone(),
            html_overlay: overlay,
        })
    }

    pub(in crate::language) fn parse(
        config: Arc<Config>,
        text: &Text,
        previous: Option<(&TemplateHtmlOverlay, &crate::utf16::ChangeDesc)>,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let units = text.to_units();
        let tree = config
            .parse(&units)
            .map_err(ConfigurationError::StrictSyntax)?;
        let html_overlay = if let Some(base) = &config.html_base {
            TemplateHtmlOverlay::parse(&tree, text, &units, base, true, previous)
                .map_err(ConfigurationError::StrictSyntax)?
        } else {
            None
        };
        Ok(Arc::new(Self {
            config,
            text: text.clone(),
            tree,
            html_overlay,
        }))
    }

    /// The name of the winning parser configuration.
    pub fn name(&self) -> &str {
        &self.config.name
    }

    /// The original structured editor text.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The outer template tree. The HTML overlay does not change this tree.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }

    /// The stock HTML overlay, if enabled and at least one range was included.
    pub fn html_overlay(&self) -> Option<&TemplateHtmlOverlay> {
        self.base_overlay()
            .filter(|_| matches!(self.config.html_base, Some(TemplateBase::Html(_))))
    }

    /// The configured base tree, including non-HTML parsers.
    pub fn base_overlay(&self) -> Option<&super::TemplateBaseOverlay> {
        self.html_overlay.as_ref()
    }

    pub(super) fn has_base_services(&self) -> bool {
        self.config.html_base.is_some()
    }

    pub(super) fn data_facet_at(&self, position: usize, side: Assoc) -> Option<&LanguageFacet> {
        match self
            .base_overlay()
            .filter(|html| html.contains(position, Some(side)))
        {
            Some(html) => html.syntax.data_facet_at(position, side),
            None => self.tree.root().node_type().and_then(NodeType::data_facet),
        }
    }

    pub(super) fn data_at(
        &self,
        state: &StateContext<'_>,
        position: usize,
        side: Option<Assoc>,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        SparseHtml::template_data_at(
            self.base_overlay().map(|base| &base.syntax),
            self.tree.root(),
            state,
            position,
            side,
        )
    }
}

impl FoldSyntax for TemplateUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_node(
            UnitNode::template(self),
            state,
            line,
            self.tree.root().range().end == self.text.len(),
            self.text.len(),
        )
    }
}

impl IndentSyntax for TemplateUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indent_template(self, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::node_bracket_gap(UnitNode::template(self), position)
    }
}

fn trim_space(units: &[u16]) -> &[u16] {
    let first = units
        .iter()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count();
    &units[first..]
}

fn after_tag_start(units: &[u16]) -> Option<&[u16]> {
    let after = trim_space(units).strip_prefix(&[b'{' as u16, b'%' as u16])?;
    Some(trim_space(
        after.strip_prefix(&[b'-' as u16]).unwrap_or(after),
    ))
}

pub(super) fn indent_trigger(prefix: &[u16], words: &[&[u8]]) -> bool {
    let Some(after) = after_tag_start(prefix) else {
        return false;
    };
    words.iter().any(|word| {
        after
            .iter()
            .copied()
            .eq(word.iter().copied().map(u16::from))
    })
}

pub(super) fn tag_indent(cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
    let after = cx.context().text_after_pos(cx.position(), Assoc::After)?;
    let closed = trim_space(&after).starts_with(&[b'%' as u16, b'}' as u16]);
    let node = cx.node();
    let open = node
        .children()
        .find(|child| child.range().end > node.range().start)?;
    cx.delimited_indent(open, closed)
}

pub(super) fn block_indent(closers: &'static [&'static [u8]]) -> LrUnitIndent {
    Arc::new(move |cx| {
        let context = cx.context();
        let after = context.text_after_pos(cx.position(), Assoc::After)?;
        let after = after_tag_start(&after).unwrap_or_else(|| trim_space(&after));
        let word = |unit| {
            u8::try_from(unit).is_ok_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        };
        let starts = |token: &[u8]| {
            after.get(..token.len()).is_some_and(|head| {
                head.iter()
                    .copied()
                    .eq(token.iter().copied().map(u16::from))
            })
        };
        // A generic block uses end\w; named clauses use a word boundary.
        let closed = if closers.is_empty() {
            starts(b"end") && after.get(3).copied().is_some_and(word)
        } else {
            closers
                .iter()
                .any(|token| starts(token) && !after.get(token.len()).copied().is_some_and(word))
        };
        Some(
            context
                .line_indent(cx.node().range().start, Assoc::After)?
                .saturating_add(if closed { 0 } else { context.unit() }),
        )
    })
}

pub(super) fn block_fold(node: SyntaxNode<'_>, comment: bool) -> Option<Range<usize>> {
    let first = node.children().next()?;
    if first.name() != "Tag" && !(comment && first.name() == "{#") {
        return None;
    }
    let last = node.children().next_back()?;
    let end = if last.name() == "EndTag" || (comment && last.name() == "#}") {
        last.range().start
    } else {
        node.range().end
    };
    Some(first.range().end..end)
}
