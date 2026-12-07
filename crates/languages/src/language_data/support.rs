//! Composition of the native services installed by catalog entries.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{
    Assoc, EditorState, Extension, Text,
    language::{
        HighlightContext, HighlightSpan, IndentContext, LanguageData, StreamSettings, angular, cpp,
        css, go, html,
        html::{HtmlEmbeddedDocument, HtmlEmbeddedLanguage},
        java, javascript, jinja, json, language_data_provider, less,
        lezer::{LanguageFacet, LrSyntaxNode, ParseError},
        lezer_grammar,
        line_projection::splits_crlf,
        liquid,
        markdown::{
            self, MarkdownCodeLanguages, MarkdownCodeParser, MarkdownDocument, MarkdownMount,
            MarkdownParserConfig,
        },
        php, python, rust, sass,
        sql::SqlDialect,
        wast::WastLinePolicy,
        xml,
    },
    legacy_modes::{LegacyMode, asn1},
    stream_parser::TokenizeError,
};

use super::{LanguageDescription, NativeLanguage, NativeSyntax};
use route::HtmlHost;

mod catalog;
mod completion;

pub use catalog::{CatalogInstallation, CatalogLanguageInfo};
mod go_install;
mod html_base;
mod html_install;
mod indent_input;
pub use indent_input::{reindent_json_viewport_input, reindent_lr_viewport_input};
mod input;
mod javascript_regions;
mod jinja_liquid_install;
mod lr_data;
mod markdown_install;
mod php_install;
mod projection;
pub(crate) use projection::HtmlProjection;
mod route;
mod script_install;
mod selection;
mod sql_install;
mod stylesheet_install;
mod template_install;
mod tracked;
mod update;
mod xml_install;

pub use go_install::{GoCompletionSource, go_extension, go_language_extension};
pub use html_install::html_with_base;
pub use jinja_liquid_install::{
    JinjaSupportConfig, LiquidSupportConfig, TemplatePropertySource, jinja_configured,
    jinja_language_extension, jinja_with_html_base, liquid_configured, liquid_language_extension,
    liquid_with_html_base,
};
pub use lr_data::LrDataFacet;
pub use markdown_install::plan_markup as plan_catalog_markdown_markup;
pub use php_install::{PhpBase, PhpSupportConfig, php_configured, php_language_extension};
pub use script_install::ScriptCompletionSource;
pub use sql_install::SqlCompletionSource;
pub use stylesheet_install::StylesheetCompletionSource;
pub use template_install::{
    angular_extension, angular_language_extension, angular_with_html_base,
    angular_with_html_options, vue_extension, vue_language_extension, vue_with_html_base,
};
pub use tracked::{
    CppLanguage, GoLanguage, JavaLanguage, JsonLanguage, LezerLanguage, RustLanguage, WastLanguage,
    XmlLanguage, YamlLanguage, attached_language_snapshot, cpp_language, go_language,
    java_language, json_language, lezer_language, parse_attached_language, rust_language,
    wast_language, xml_language, yaml_language,
};
pub(crate) use tracked::{
    LrConfig, WastConfig, active_lr_viewport, active_wast_viewport, independent_parser,
};
pub use update::SyntaxUpdateError;
pub use xml_install::{
    XmlCompletionSource, xml_auto_close_tags_extension, xml_extension, xml_language_extension,
    xml_schema_source,
};

/// The bundled parser configuration and the native default language services.
/// Embedded syntax reuses the same defaults. This does not install a UI or
/// require a JavaScript module loader.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeLanguageSupport {
    language: NativeLanguage,
    catalog_bundle: Option<CatalogBundle>,
    catalog_language: Option<CatalogLanguageInfo>,
    catalog_installation: Option<&'static CatalogInstallation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CatalogBundle {
    Stream(StreamBundle),
    Angular,
    Cpp,
    Go,
    Html,
    Java,
    Javascript,
    Jinja,
    Json,
    Liquid,
    Markdown,
    Php,
    Python,
    Rust,
    Sql(SqlDialect),
    Stylesheet,
    Vue,
    Wast,
    Xml,
    Yaml,
}

#[derive(Clone, Copy)]
struct StreamBundle(&'static OnceLock<(Extension, LanguageFacet)>);

impl std::fmt::Debug for StreamBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("StreamBundle")
            .field(&std::ptr::from_ref(self.0))
            .finish()
    }
}

impl StreamBundle {
    fn get(self, support: NativeLanguageSupport) -> &'static (Extension, LanguageFacet) {
        self.0.get_or_init(|| {
            (
                support.tracked_syntax_extension(),
                catalog_stream_facet(support.language),
            )
        })
    }
}

fn catalog_stream_facet(language: NativeLanguage) -> LanguageFacet {
    use LegacyMode::*;
    use NativeLanguage::Legacy;

    // Each of these exports backs multiple descriptions. Share its default
    // row, but keep the parser and facet in the per-description bundle.
    static CLOJURE: OnceLock<Arc<LanguageData>> = OnceLock::new();
    static STEX: OnceLock<Arc<LanguageData>> = OnceLock::new();
    static VERILOG: OnceLock<Arc<LanguageData>> = OnceLock::new();
    let shared = match language {
        Legacy(Clojure) => &CLOJURE,
        Legacy(Stex) => &STEX,
        Legacy(Verilog) => &VERILOG,
        // These exports omit `languageData`. That is not an empty row.
        Legacy(
            Apl | AsciiArmor | Brainfuck | Cobol | CMake | Cypher | Diff | Ebnf | Forth | Fortran
            | Gherkin | Http | LiveScript | Mirc | Mumps | NTriples | Properties | Pug | Puppet
            | RpmChanges | RpmSpec | Solr | Spreadsheet | Textile | TiddlyWiki | Tiki | Troff
            | VbScript | Z80,
        ) => return LanguageFacet::new(None),
        _ => return LanguageFacet::new(Some(metadata(language))),
    };
    LanguageFacet::with_shared_default(shared.get_or_init(|| Arc::new(metadata(language))).clone())
}

impl PartialEq for StreamBundle {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for StreamBundle {}

impl NativeLanguageSupport {
    pub(super) fn new(language: NativeLanguage) -> Self {
        Self {
            language,
            catalog_bundle: None,
            catalog_language: None,
            catalog_installation: None,
        }
    }

    #[doc(hidden)]
    pub fn for_catalog(
        language: NativeLanguage,
        cache: &'static OnceLock<(Extension, LanguageFacet)>,
    ) -> Self {
        let catalog_bundle = match language {
            NativeLanguage::Legacy(_) | NativeLanguage::Asn1 => {
                Some(CatalogBundle::Stream(StreamBundle(cache)))
            }
            NativeLanguage::Angular => Some(CatalogBundle::Angular),
            NativeLanguage::Cpp => Some(CatalogBundle::Cpp),
            NativeLanguage::Go => Some(CatalogBundle::Go),
            NativeLanguage::Html => Some(CatalogBundle::Html),
            NativeLanguage::Java => Some(CatalogBundle::Java),
            NativeLanguage::Javascript(_) => Some(CatalogBundle::Javascript),
            NativeLanguage::Jinja => Some(CatalogBundle::Jinja),
            NativeLanguage::Json => Some(CatalogBundle::Json),
            NativeLanguage::Liquid => Some(CatalogBundle::Liquid),
            NativeLanguage::Markdown => Some(CatalogBundle::Markdown),
            NativeLanguage::Php => Some(CatalogBundle::Php),
            NativeLanguage::Python => Some(CatalogBundle::Python),
            NativeLanguage::Rust => Some(CatalogBundle::Rust),
            NativeLanguage::Sql(dialect) => Some(CatalogBundle::Sql(dialect)),
            NativeLanguage::Css | NativeLanguage::Less | NativeLanguage::Sass(_) => {
                Some(CatalogBundle::Stylesheet)
            }
            NativeLanguage::Vue => Some(CatalogBundle::Vue),
            NativeLanguage::Wast => Some(CatalogBundle::Wast),
            NativeLanguage::Xml => Some(CatalogBundle::Xml),
            NativeLanguage::Yaml => Some(CatalogBundle::Yaml),
            _ => None,
        };
        Self {
            language,
            catalog_bundle,
            catalog_language: None,
            catalog_installation: None,
        }
    }

    /// Get the root metadata facet for a loaded legacy catalog stream mode.
    /// Each catalog description has its own facet, even if it uses the same
    /// mode as another description. Data installed with [`LanguageFacet::of`]
    /// precedes the stock row when the bundle is active or mounted in a
    /// deferred Markdown fence. A mode without stock data still has a facet.
    /// Standalone parses and eager Markdown fence resolution do not use it.
    /// Return `None` for other support, including modern catalog entries.
    pub fn stream_data_facet(&self) -> Option<&'static LanguageFacet> {
        let CatalogBundle::Stream(bundle) = self.catalog_bundle? else {
            return None;
        };
        Some(&bundle.get(*self).1)
    }

    pub fn language(self) -> NativeLanguage {
        self.language
    }

    /// The maximum number of default source slots at any document position.
    /// A mounted language can have fewer active sources than the host limit.
    pub fn completion_source_capacity(self) -> usize {
        use NativeLanguage::*;
        match self.language {
            Angular | Go | Html | Javascript(_) | Jinja | Liquid | Markdown | Php | Python
            | Vue => 2,
            Css | Less | Sass(_) | Sql(_) | Xml => 1,
            _ => 0,
        }
    }

    /// Parse with the default services. Markdown mounts HTML, but by default
    /// does not select a language for code fences.
    pub fn parse(self, text: Text) -> Result<SupportedDocument, TokenizeError> {
        self.parse_with_code_languages(text, StreamSettings::default(), &[])
    }

    /// Parse a native snapshot and optionally find Markdown fence languages
    /// by name or alias in the given catalog. Other parsers ignore `catalog`.
    pub fn parse_with_code_languages(
        self,
        text: Text,
        settings: StreamSettings,
        catalog: &[LanguageDescription],
    ) -> Result<SupportedDocument, TokenizeError> {
        if self.language == NativeLanguage::Markdown {
            return Ok(SupportedDocument::parse_markdown(
                text,
                settings,
                Arc::new(MarkdownParserConfig {
                    code_languages: (!catalog.is_empty())
                        .then(|| MarkdownCodeLanguages::Catalog(catalog.into())),
                    ..MarkdownParserConfig::default()
                }),
            )
            .expect("catalog mounts do not use strict parsers"));
        }
        self.parse_with_stream_line_policy(text, settings, true)
    }

    pub(crate) fn parse_with_stream_line_policy(
        self,
        text: Text,
        settings: StreamSettings,
        lone_cr_breaks: bool,
    ) -> Result<SupportedDocument, TokenizeError> {
        Ok(SupportedDocument {
            language: self.language,
            syntax: self
                .language
                .parse_with_stream_line_policy(text, settings, lone_cr_breaks)?,
            settings,
            markdown_parser: None,
            markdown_mounts: Vec::new(),
            strict_parser: None,
            html_base: None,
        })
    }
}

pub use crate::autocomplete::brackets::CloseBracketData;

/// Native parser output and the installed services for one immutable document.
pub struct SupportedDocument {
    language: NativeLanguage,
    syntax: NativeSyntax,
    settings: StreamSettings,
    markdown_parser: Option<Arc<MarkdownParserConfig>>,
    markdown_mounts: Vec<MarkdownMount>,
    strict_parser: Option<StrictParser>,
    html_base: Option<Arc<crate::language::html::HtmlBase>>,
}

#[derive(Clone)]
enum StrictParser {
    Lr(LrGrammar),
    Wast(Arc<WastConfig>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LrGrammar {
    Cpp,
    Go,
    Java(java::JavaTop),
    Json,
    Lezer,
    Rust,
    Xml,
    Yaml,
}

impl SupportedDocument {
    /// The outer parser selected for this snapshot, without entering mounts.
    pub fn root_language(&self) -> NativeLanguage {
        self.language
    }

    pub(crate) fn staged_lezer_body(document: lezer_grammar::LezerDocument) -> Self {
        Self {
            language: NativeLanguage::LezerGrammar,
            syntax: NativeSyntax::LezerGrammar(document),
            settings: StreamSettings::default(),
            markdown_parser: None,
            markdown_mounts: Vec::new(),
            strict_parser: None,
            html_base: None,
        }
    }

    pub(crate) fn parse_stylesheet_for_editor(
        language: NativeLanguage,
        text: Text,
        settings: StreamSettings,
        lone_cr_breaks: bool,
    ) -> Self {
        let syntax = match language {
            NativeLanguage::Css => {
                NativeSyntax::Css(css::CssDocument::parse_in_editor(text, lone_cr_breaks))
            }
            NativeLanguage::Less => {
                NativeSyntax::Less(less::LessDocument::parse_in_editor(text, lone_cr_breaks))
            }
            NativeLanguage::Sass(dialect) => NativeSyntax::Sass(
                sass::SassDocument::parse_in_editor(text, dialect, lone_cr_breaks),
            ),
            _ => unreachable!("stylesheet with editor line policy"),
        };
        Self {
            language,
            syntax,
            settings,
            markdown_parser: None,
            markdown_mounts: Vec::new(),
            strict_parser: None,
            html_base: None,
        }
    }

    pub(crate) fn parse_markdown(
        text: Text,
        settings: StreamSettings,
        parser: Arc<MarkdownParserConfig>,
    ) -> Result<Self, ParseError> {
        Self::parse_markdown_with_mount_lines(text, settings, parser, WastLinePolicy::Default)
    }

    pub(crate) fn parse_markdown_with_mount_lines(
        text: Text,
        settings: StreamSettings,
        parser: Arc<MarkdownParserConfig>,
        mount_line_policy: WastLinePolicy,
    ) -> Result<Self, ParseError> {
        let mut syntax = NativeSyntax::Markdown(
            MarkdownDocument::parse_with_dialect(text, parser.base)
                .with_mounted_line_policy(mount_line_policy),
        );
        let markdown_mounts = markdown_mounts(&mut syntax, settings, Some(&parser))?;
        Ok(Self {
            language: NativeLanguage::Markdown,
            syntax,
            settings,
            markdown_parser: Some(parser),
            markdown_mounts,
            strict_parser: None,
            html_base: None,
        })
    }

    pub(crate) fn refresh_markdown_mounts(
        &self,
        policy: WastLinePolicy,
    ) -> Result<Option<Self>, ParseError> {
        let NativeSyntax::Markdown(doc) = &self.syntax else {
            return Ok(None);
        };
        let Some((doc, mut mounts)) = doc
            .clone()
            .with_mounted_line_policy(policy)
            .refresh_mounts(self.settings)?
        else {
            return Ok(None);
        };
        mounts.extend(self.markdown_mounts.iter().cloned());
        mounts.sort_by_key(|mount| mount.source_map().bounds().start);
        Ok(Some(Self {
            language: self.language,
            syntax: NativeSyntax::Markdown(doc),
            settings: self.settings,
            markdown_parser: self.markdown_parser.clone(),
            markdown_mounts: mounts,
            strict_parser: self.strict_parser.clone(),
            html_base: None,
        }))
    }

    pub fn text(&self) -> &Text {
        self.syntax.text()
    }

    pub fn syntax(&self) -> &NativeSyntax {
        &self.syntax
    }

    pub(crate) fn into_syntax(self) -> NativeSyntax {
        self.syntax
    }

    /// The language at a byte offset, including native mounts. Boundary
    /// association determines which region to use at a shared endpoint.
    pub fn language_at(&self, position: usize, side: Assoc) -> Option<NativeLanguage> {
        self.site(position, side).map(|site| site.language)
    }

    /// Like [`Self::language_at`], but in Markdown also report a mounted fence
    /// language at a nonempty segment endpoint when `side` reaches its fence.
    /// UTF-8 interiors and, in Markdown, CRLF midpoints return `None`.
    /// This reports a grammar, not facet identity or edit ownership. Nested
    /// mount routing is unchanged; a newly included endpoint reports the fence
    /// language.
    pub fn markdown_language_presence_at(
        &self,
        position: usize,
        side: Assoc,
    ) -> Option<NativeLanguage> {
        self.markdown_presence_site(position, side)
            .map(|site| site.language)
    }

    pub(crate) fn markdown_mounted_data_at(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Option<Vec<Arc<LanguageData>>> {
        let NativeSyntax::Markdown(markdown) = &self.syntax else {
            return None;
        };
        let site = self.markdown_presence_site(position, side)?;
        let mount = site.markdown_mount?;
        if let Some(data) = site.catalog_markdown_fence_data(side, |facet| facet.read(state)) {
            return Some(data);
        }
        if let Some(data) =
            site.catalog_template_fence_data(position, side, |facet| facet.read(state))
        {
            return Some(data);
        }
        if let Some(data) =
            self.markdown_catalog_jsx_data_at(mount, position, side, |facet| facet.read(state))
        {
            return Some(data);
        }
        if let Some(facet) = site.catalog_fence_data_facet() {
            return Some(facet.read(state));
        }
        if let Some(wast) = site.wast() {
            let map = mount.source_map();
            return Some(wast.configured_data_in_markdown(
                state,
                map,
                || markdown.mounted_sublanguage_position(position, map.bounds().start),
                side,
            ));
        }
        if let Some(facet) = site.language.stylesheet_data_facet() {
            return Some(facet.read(state));
        }
        let row = site.data_root_type()?;
        Some(
            row.data_facet()
                .map_or_else(Vec::new, |facet| facet.read(state)),
        )
    }

    fn markdown_catalog_jsx_data_at(
        &self,
        mount: &MarkdownMount,
        position: usize,
        side: Assoc,
        read: impl FnOnce(&LanguageFacet) -> Vec<Arc<LanguageData>>,
    ) -> Option<Vec<Arc<LanguageData>>> {
        let NativeSyntax::Markdown(markdown) = self.syntax() else {
            return None;
        };
        mount.catalog_root_data_facet()?;
        let is_jsx = route::catalog_mounted_jsx(markdown, mount, position, side)?;
        if self.text().splits_raw_crlf(position) {
            return Some(Vec::new());
        }
        let mut data = read(&script_install::JAVASCRIPT_DATA);
        if is_jsx {
            data.insert(0, script_install::jsx_comment_data());
        }
        Some(data)
    }

    pub(crate) fn markdown_code_fold(
        &self,
        state: &EditorState,
        start: usize,
        end: usize,
    ) -> Option<Range<usize>> {
        let source = self.text().as_str();
        let splits_raw = splits_crlf(source, start) || splits_crlf(source, end);
        self.markdown_mounts.iter().find_map(|mount| {
            let map = mount.source_map();
            match mount.syntax() {
                NativeSyntax::Python(doc) => doc.foldable_in_markdown(self.text(), map, start..end),
                syntax @ NativeSyntax::Xml(_) if mount.has_mounted_folds() && !splits_raw => {
                    let inner = syntax.foldable_in_markdown(state, map, start..end)?;
                    let NativeSyntax::Markdown(markdown) = self.syntax() else {
                        return Some(inner);
                    };
                    markdown.block_fold_with_inner(start, end, inner)
                }
                NativeSyntax::Markdown(doc) if !splits_raw => {
                    let inner = mount.stock_markdown()?;
                    let (segment, local) = map.segment_at(end, Assoc::Before)?;
                    let line_start = map.local_at_or_after(start)?;
                    let line_end = local + (end - segment.start);
                    let fold = doc
                        .block_fold(line_start, line_end)
                        .or_else(|| inner.markdown_html_fold(line_start, line_end))?;
                    let from = map.source_offset(fold.start);
                    let to = map.source_offset(fold.end);
                    (start <= from && from <= end && end < to).then_some(from..to)
                }
                syntax if !splits_raw && mount.has_mounted_folds() => {
                    syntax.foldable_in_markdown(state, map, start..end)
                }
                _ => None,
            }
        })
    }

    /// Return the published parser for an exact Markdown code block source range.
    /// A pending or unmounted block has no parser, even if its load is ready.
    /// This query does not run the resolver or grant edit access to the block.
    pub fn published_markdown_code_parser(
        &self,
        block: &Range<usize>,
    ) -> Option<&MarkdownCodeParser> {
        let NativeSyntax::Markdown(markdown) = self.syntax() else {
            return None;
        };
        let ranges = markdown.code_block_ranges(block)?;
        self.markdown_mounts.iter().find_map(|mount| {
            let parser = mount.code_parser()?;
            let ranges = ranges.clone().map(|range| {
                let language = parser.language();
                if matches!(
                    language,
                    NativeLanguage::LezerGrammar | NativeLanguage::Python
                ) {
                    markdown.code_mount_range(range, Some(language))
                } else {
                    range
                }
            });
            mount.source_ranges().eq(ranges).then_some(parser)
        })
    }

    pub(crate) fn markdown_code_body(
        &self,
        body: &Range<usize>,
        parser: &MarkdownCodeParser,
    ) -> Option<&MarkdownMount> {
        self.markdown_mounts.iter().find(|mount| {
            let map = mount.source_map();
            mount.uses_parser(parser) && map.is_contiguous() && &map.bounds() == body
        })
    }

    pub(crate) fn markdown_mounts(&self) -> impl Iterator<Item = &MarkdownMount> {
        self.markdown_mounts.iter()
    }

    pub(crate) fn has_markdown_bracket_mounts(&self) -> bool {
        self.markdown_mounts.iter().any(|mount| {
            matches!(
                mount.syntax(),
                NativeSyntax::Json(_) | NativeSyntax::LezerGrammar(_) | NativeSyntax::Python(_)
            ) || matches!(
                mount.code_parser(),
                Some(
                    MarkdownCodeParser::Cpp(_)
                        | MarkdownCodeParser::Go(_)
                        | MarkdownCodeParser::Java(_)
                        | MarkdownCodeParser::Rust(_)
                        | MarkdownCodeParser::Wast(_)
                        | MarkdownCodeParser::Xml(_)
                        | MarkdownCodeParser::Yaml(_)
                )
            )
        })
    }

    pub(crate) fn markdown_lr_bracket_node(
        &self,
        position: usize,
        side: Assoc,
    ) -> Option<LrSyntaxNode<'_>> {
        let site = self.site(position, side)?;
        site.markdown_mount?.lr_bracket_node(site.position.at, side)
    }

    pub(crate) fn markdown_code_indentation(
        &self,
        state: &EditorState,
        lines: &IndentContext<'_>,
    ) -> Option<usize> {
        let position = lines.position();
        if let NativeSyntax::Markdown(markdown) = self.syntax() {
            for mount in self.markdown_mounts() {
                if !matches!(mount.syntax(), NativeSyntax::Python(_))
                    && !matches!(mount.code_parser(), Some(MarkdownCodeParser::Xml(_)))
                {
                    continue;
                }
                let map = mount.source_map();
                let bounds = map.bounds();
                if !(bounds.start..=bounds.end).contains(&position) {
                    continue;
                }
                // Only a left-biased entry can recover an unfinished node.
                // At a segment start or inside a gap, use the host's stack fallback.
                let from_left = map.segment_at(position, Assoc::Before).is_some();
                if from_left || markdown.indent_overlay_at(position, bounds) {
                    return match mount.syntax() {
                        NativeSyntax::Python(python) => {
                            python.indentation_in_markdown(state, map, lines, from_left)
                        }
                        NativeSyntax::Xml(_) => mount.code_indentation(state, lines),
                        _ => unreachable!(),
                    };
                }
            }
        }
        if splits_crlf(self.text().as_str(), position) {
            return None;
        }
        let at = |position, side| self.site(position, side)?.markdown_mount;
        let run = |mount: &MarkdownMount| {
            let map = mount.source_map();
            if let Some(inner) = mount.stock_markdown() {
                return inner.nested_markdown_html_indentation(lines, map);
            }
            let in_overlay = map
                .segment_at(position, Assoc::After)
                .is_some_and(|(segment, _)| position > segment.start);
            // The indentation walk can also enter from the left, through
            // the end of a segment that is followed by another segment.
            let from_left =
                position < map.bounds().end && map.segment_at(position, Assoc::Before).is_some();
            if mount.accepts_prefix_indent()
                && !in_overlay
                && !from_left
                && let NativeSyntax::Markdown(markdown) = self.syntax()
                && !markdown.indent_overlay_at(position, map.bounds())
            {
                return None;
            }
            mount.code_indentation(state, lines)
        };
        let mount = at(position, Assoc::Before).or_else(|| {
            let mount = at(position, Assoc::After)?;
            // A mounted indentation query can start just after a Markdown prefix.
            (mount.accepts_prefix_indent()
                || (mount.has_rust_indentation() && position > mount.source_map().bounds().start))
                .then_some(mount)
        });
        if let Some(mount) = mount {
            let map = mount.source_map();
            if map.segment_at(position, Assoc::After).is_some()
                || (mount.accepts_prefix_indent()
                    && position < map.bounds().end
                    && map.segment_at(position, Assoc::Before).is_some())
            {
                return run(mount);
            }
        }
        if let NativeSyntax::Markdown(markdown) = &self.syntax
            && let Some(mount) = self.markdown_mounts().find(|mount| {
                if mount.language() != NativeLanguage::Json {
                    return false;
                }
                let map = mount.source_map();
                let bounds = map.bounds();
                // The left-biased walk can reach an unfinished JSON node
                // even at the final segment end. Starting in an overlay gap
                // instead requires the host's resolveStack fallback.
                !map.is_contiguous()
                    && (map.segment_at(position, Assoc::Before).is_some()
                        || (position < bounds.end && markdown.indent_overlay_at(position, bounds)))
            })
        {
            return mount.code_indentation(state, lines);
        }
        // Some mounted indentation rules also see the host's blockquote prefix.
        let end = lines.text().line_at(position)?.range.end;
        let mount = at(end, Assoc::Before)?;
        let (segment, _) = mount.source_map().segment_at(end, Assoc::Before)?;
        if position < segment.start && mount.accepts_prefix_indent() {
            return run(mount);
        }
        None
    }

    /// Return WAST regions in original UTF-8 bytes and source order. A WAST
    /// document returns its whole range, even when empty. Markdown mounts
    /// with the stock WAST facet contribute one range per source segment.
    /// This query does not grant permission to edit those ranges.
    pub fn wast_regions(&self) -> Vec<Range<usize>> {
        self.regions_with_facet(
            NativeLanguage::Wast,
            crate::language::wast::stock_data_facet(),
        )
    }

    /// Typed metadata for the deepest supported language, with sublanguage
    /// data before the base data. For WAST, native LR roots, typed HTML JSON
    /// mounts, and deferred catalog mounts with facet routing, return only
    /// default rows from the effective facets. Positions must be UTF-8 boundaries.
    pub fn data_at(&self, position: usize, side: Assoc) -> Vec<Arc<LanguageData>> {
        if let Some(facet) = self.html_json_facet_at(position, side) {
            return facet.base().cloned().into_iter().collect();
        }
        let Some(site) = self.site(position, side) else {
            return Vec::new();
        };
        if matches!(site.grammar, route::Grammar::Json(_)) && self.text().splits_raw_crlf(position)
        {
            return Vec::new();
        }
        if let Some(data) = site
            .catalog_markdown_fence_data(side, |facet| facet.base().cloned().into_iter().collect())
        {
            return data;
        }
        if let Some(data) = site.catalog_template_fence_data(position, side, |facet| {
            facet.base().cloned().into_iter().collect()
        }) {
            return data;
        }
        if matches!(self.syntax(), NativeSyntax::Markdown(_))
            && let Some(mount) = site
                .markdown_mount
                .or_else(|| self.markdown_presence_site(position, side)?.markdown_mount)
            && let Some(data) = self.markdown_catalog_jsx_data_at(mount, position, side, |facet| {
                facet.base().cloned().into_iter().collect()
            })
        {
            return data;
        }
        if let Some(facet) = site.catalog_fence_data_facet() {
            return facet.base().cloned().into_iter().collect();
        }
        if let Some(row) = site.data_root_type() {
            return row
                .data_facet()
                .and_then(LrDataFacet::base)
                .cloned()
                .into_iter()
                .collect();
        }
        let mut values = Vec::new();
        if route::in_jsx(&site) {
            values.push(script_install::jsx_comment_data());
        }
        let outer_brackets: Option<&[_]> = match site.html_host {
            HtmlHost::Plain => None,
            HtmlHost::Angular => Some(&["[", "{", "\""]),
            HtmlHost::Vue => Some(&["{", "\""]),
            HtmlHost::Template => Some(&["{"]),
        };
        if let Some(brackets) = outer_brackets {
            let mut overlay = LanguageData::default().with(
                "closeBrackets",
                CloseBracketData {
                    brackets: Some(brackets),
                    ..Default::default()
                },
            );
            if site.html_host == HtmlHost::Angular {
                overlay = overlay.with(
                    "indentOnInput",
                    angular::template_indent_on_input as fn(&str) -> bool,
                );
            }
            values.push(Arc::new(overlay));
        }
        values.push(Arc::new(metadata(site.language)));
        values
    }

    /// Attach positional language data to the matching editor snapshot. The
    /// provider returns no values if the editor text differs. For an extension
    /// that follows edits, use
    /// [`NativeLanguageSupport::tracked_language_data_extension`].
    pub fn language_data_extension(self: &Arc<Self>) -> Extension {
        self.language_data_extension_in(self.text(), 0..self.text().len())
            .expect("the document matches itself")
    }

    /// Install snapshot data for a matching byte range in a larger source.
    /// Return `None` if the source range is invalid or differs from this snapshot.
    pub fn language_data_extension_in(
        self: &Arc<Self>,
        source: &Text,
        scope: Range<usize>,
    ) -> Option<Extension> {
        if source.slice(scope.clone())? != self.text().as_str() {
            return None;
        }
        let document = Arc::clone(self);
        let source = source.clone();
        Some(language_data_provider(move |state, position, side| {
            if (scope.start..=scope.end).contains(&position) && *state.text() == source {
                document.data_at(position - scope.start, side)
            } else {
                Vec::new()
            }
        }))
    }

    /// Return the exact bundled language configuration for a highlight span
    /// from this snapshot. `range` is a nonempty UTF-8 byte range. In HTML, a
    /// span must lie wholly inside one supported mount or wholly outside all
    /// mounts. Unknown or mixed origins, including template-language and
    /// Markdown projections, have no scope. This is not a caret language query.
    pub fn highlight_scope(&self, range: &Range<usize>) -> Option<NativeLanguage> {
        if range.is_empty() || !self.text().is_valid_range(range.clone()) {
            return None;
        }
        match &self.syntax {
            NativeSyntax::Html(doc) => {
                // Host highlights are cut at each mount. Child highlights are
                // generated inside it and shifted to the same byte coordinates.
                let mounts = doc.mounts();
                let index = mounts.partition_point(|mount| mount.range().end <= range.start);
                let Some(mount) = mounts
                    .get(index)
                    .filter(|mount| mount.range().start < range.end)
                else {
                    return Some(NativeLanguage::Html);
                };
                let mounted = mount.range();
                if range.start < mounted.start || range.end > mounted.end {
                    return None;
                }
                use HtmlEmbeddedLanguage::*;
                match (mount.language(), mount.document()) {
                    (Css, HtmlEmbeddedDocument::Css(_)) => Some(NativeLanguage::Css),
                    (
                        kind @ (JavaScript | TypeScript | Jsx | Tsx),
                        HtmlEmbeddedDocument::Javascript(_),
                    ) => Some(NativeLanguage::Javascript(javascript::JavascriptOptions {
                        jsx: matches!(kind, Jsx | Tsx),
                        typescript: matches!(kind, TypeScript | Tsx),
                    })),
                    // The CSS Styles and JS SingleExpression roots are different
                    // native parser configurations, as are user-defined routes.
                    _ => None,
                }
            }
            NativeSyntax::Asn1(_)
            | NativeSyntax::Cpp(_)
            | NativeSyntax::Css(_)
            | NativeSyntax::Go(_)
            | NativeSyntax::Java(_)
            | NativeSyntax::Javascript(_)
            | NativeSyntax::Json(_)
            | NativeSyntax::Legacy(_)
            | NativeSyntax::Less(_)
            | NativeSyntax::LezerGrammar(_)
            | NativeSyntax::Python(_)
            | NativeSyntax::Rust(_)
            | NativeSyntax::Sass(_)
            | NativeSyntax::Sql(_)
            | NativeSyntax::Wast(_)
            | NativeSyntax::Xml(_)
            | NativeSyntax::Yaml(_) => Some(self.language),
            NativeSyntax::Angular(_)
            | NativeSyntax::Jinja(_)
            | NativeSyntax::Liquid(_)
            | NativeSyntax::Markdown(_)
            | NativeSyntax::Php(_)
            | NativeSyntax::Vue(_) => None,
        }
    }

    /// Return the scope for a nonempty highlight range in original UTF-8
    /// bytes. Native LR roots include the actual root row and its
    /// effective facet. A direct Markdown mount of one of these languages
    /// supplies that context within one source segment, not across gaps.
    pub fn highlight_context(&self, range: &Range<usize>) -> Option<HighlightContext> {
        if matches!(&self.syntax, NativeSyntax::Markdown(_)) {
            if range.is_empty() || !self.text().is_valid_range(range.clone()) {
                return None;
            }
            return self.markdown_mounts.iter().find_map(|mount| {
                let root = mount.syntax().lr_root_type()?;
                mount
                    .source_ranges()
                    .find(|segment| segment.start <= range.start && range.end <= segment.end)?;
                crate::language::root_highlight_context(mount.language(), root)
            });
        }
        let language = self.highlight_scope(range)?;
        match self.syntax.lr_root_type() {
            Some(root) => crate::language::root_highlight_context(language, root),
            None => Some(HighlightContext::new(language.highlight_id())),
        }
    }

    /// Return syntax highlights. Markdown mounts replace the host highlights
    /// in their source segments. Pending fences suppress them in those segments.
    pub fn highlights(&self, range: Range<usize>) -> Option<Vec<HighlightSpan<'_>>> {
        let base = self.syntax.highlights(range.clone())?;
        let pending = match &self.syntax {
            NativeSyntax::Markdown(doc) => doc.pending_code_ranges(),
            _ => None,
        };
        if self.markdown_mounts.is_empty() && pending.is_none() {
            return Some(base.collect());
        }
        let mut covered: Vec<_> = self
            .markdown_mounts
            .iter()
            .flat_map(MarkdownMount::source_ranges)
            .chain(pending.into_iter().flatten())
            .collect();
        covered.sort_by_key(|range| range.start);
        let mut spans = Vec::new();
        for span in base {
            let mut from = span.range.start;
            let first = covered.partition_point(|range| range.end <= from);
            for hole in covered[first..]
                .iter()
                .take_while(|range| range.start < span.range.end)
            {
                if from < hole.start {
                    spans.push(HighlightSpan {
                        range: from..hole.start,
                        tags: span.tags,
                    });
                }
                from = from.max(hole.end);
            }
            if from < span.range.end {
                spans.push(HighlightSpan {
                    range: from..span.range.end,
                    tags: span.tags,
                });
            }
        }
        for span in self
            .markdown_mounts
            .iter()
            .flat_map(MarkdownMount::highlights)
        {
            let start = range.start.max(span.range.start);
            let end = range.end.min(span.range.end);
            if start < end {
                spans.push(HighlightSpan {
                    range: start..end,
                    tags: span.tags,
                });
            }
        }
        spans.sort_by_key(|span| span.range.start);
        Some(spans)
    }
}

fn markdown_mounts(
    syntax: &mut NativeSyntax,
    settings: StreamSettings,
    parser: Option<&MarkdownParserConfig>,
) -> Result<Vec<MarkdownMount>, ParseError> {
    let (NativeSyntax::Markdown(doc), Some(parser)) = (syntax, parser) else {
        return Ok(Vec::new());
    };
    doc.configure_mounts(parser, settings)
}

fn metadata(language: NativeLanguage) -> LanguageData {
    use NativeLanguage::*;
    let mut data = match language {
        Html => html::language_data(),
        Jinja => jinja::language_data(),
        Liquid => liquid::language_data(),
        Php => php::language_data(),
        LezerGrammar => lezer_grammar::language_data(),
        Markdown => markdown::language_data(),
        Asn1 => asn1::language_data(),
        Json => json::editor_language_data(),
        Cpp => return cpp::language_data(),
        Go => return go::language_data(),
        Java => return java::language_data(),
        Rust => return rust::language_data(),
        Xml => return xml::language_data(),
        Legacy(mode) => mode.language().language_data().clone(),
        _ => LanguageData::default(),
    };
    const JS_BRACKETS: &[&str] = &["(", "[", "{", "'", "\"", "`"];
    let brackets = match language {
        Javascript(_) | Sql(_) => Some((Some(JS_BRACKETS), [].as_slice())),
        Legacy(_) => data
            .get::<&[&str]>("closeBrackets")
            .copied()
            .map(|items| (Some(items), [].as_slice())),
        Php => Some((None, php::STRING_PREFIXES.as_slice())),
        Python => Some((
            Some(python::CLOSE_BRACKETS.as_slice()),
            python::STRING_PREFIXES.as_slice(),
        )),
        _ => None,
    };
    if let Some((brackets, string_prefixes)) = brackets {
        data = data.with(
            "closeBrackets",
            CloseBracketData {
                brackets,
                string_prefixes,
                ..Default::default()
            },
        );
    }
    let indent: Option<fn(&str) -> bool> = match language {
        Css => Some(css::indent_on_input),
        Javascript(_) => Some(javascript::indent_on_input),
        Less => Some(less::indent_on_input),
        Python => Some(python::indent_on_input),
        Sass(_) => Some(sass::indent_on_input),
        _ => None,
    };
    if let Some(indent) = indent {
        data = data.with("indentOnInput", indent);
    }
    let tokens = language.comment_tokens();
    if tokens.line.is_some() || tokens.block.is_some() {
        data = data.with("commentTokens", tokens);
    }
    if let Some(chars) = language.word_characters() {
        data = data.with("wordChars", chars);
    }
    data
}
