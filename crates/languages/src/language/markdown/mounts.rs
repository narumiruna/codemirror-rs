use std::{collections::HashMap, fmt, ops::Range, sync::Arc};

use crate::{
    Assoc, Text,
    language::{
        HighlightSpan, StreamSettings,
        html::{HtmlDocument, HtmlOptions},
        lezer::{LanguageFacet, ParseError},
        python::PythonDocument,
        wast::{WastDocument, WastLinePolicy},
    },
    language_data::{
        CppLanguage, GoLanguage, JavaLanguage, JsonLanguage, LanguageDescription, LezerLanguage,
        NativeAsyncLanguageLoad, NativeLanguage, NativeLanguageSupport, NativeSyntax, RustLanguage,
        SupportedDocument, SyntaxUpdateError, UnavailableLanguage, WastLanguage, XmlLanguage,
        YamlLanguage, cpp_language, go_language, java_language, json_language, lezer_language,
        rust_language, wast_language, xml_language, yaml_language,
    },
};

use super::{MarkdownDialect, MarkdownDocument, MarkdownNodeKind, MarkdownOverlay};

/// Parser choices for the native Markdown language extension.
#[derive(Clone, Default)]
pub struct MarkdownParserConfig {
    pub base: MarkdownDialect,
    pub code_languages: Option<MarkdownCodeLanguages>,
    /// Use this language when neither a named parser nor a configured fallback is found.
    pub default_code_language: Option<NativeLanguage>,
}

/// Find a native parser for the first word of a nonempty code info string.
pub type MarkdownCodeResolver = dyn Fn(&str) -> Option<NativeLanguage> + Send + Sync;

/// A native code parser. Configured variants retain their parser identity and
/// strict policy rather than selecting the grammar's default parser.
#[derive(Clone, PartialEq, Eq)]
pub enum MarkdownCodeParser {
    Native(NativeLanguage),
    Cpp(CppLanguage),
    Go(GoLanguage),
    Java(JavaLanguage),
    Json(JsonLanguage),
    Lezer(LezerLanguage),
    Rust(RustLanguage),
    Wast(WastLanguage),
    Xml(XmlLanguage),
    Yaml(YamlLanguage),
}

impl MarkdownCodeParser {
    fn from_loaded_support(support: &NativeLanguageSupport) -> Self {
        let language = support.language();
        match language {
            NativeLanguage::Cpp => support.cpp_language().cloned().map(Self::Cpp),
            NativeLanguage::Go => support.go_language().cloned().map(Self::Go),
            NativeLanguage::Java => support.java_language().cloned().map(Self::Java),
            NativeLanguage::Json => support.json_language().cloned().map(Self::Json),
            NativeLanguage::Rust => support.rust_language().cloned().map(Self::Rust),
            NativeLanguage::Wast => support.wast_language().cloned().map(Self::Wast),
            NativeLanguage::Xml => support.xml_language().cloned().map(Self::Xml),
            NativeLanguage::Yaml => support.yaml_language().cloned().map(Self::Yaml),
            _ => None,
        }
        .filter(|_| support.catalog_data_facet().is_some())
        .unwrap_or(Self::Native(language))
    }

    /// Parse an editor body, retaining original UTF-8 offsets and parser policy.
    /// Errors refer to the body; the caller maps them into its host document.
    pub fn parse(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, SyntaxUpdateError> {
        match self {
            Self::Native(language) if language.is_stylesheet() => Ok(
                SupportedDocument::parse_stylesheet_for_editor(*language, text, settings, true),
            ),
            Self::Native(language) => language
                .support()
                .parse_with_code_languages(text, settings, &[])
                .map_err(SyntaxUpdateError::Tokenize),
            Self::Cpp(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Go(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Java(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Json(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Lezer(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Rust(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Wast(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Xml(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
            Self::Yaml(language) => language
                .parse_for_editor(text, settings)
                .map_err(SyntaxUpdateError::StrictSyntax),
        }
    }

    pub fn language(&self) -> NativeLanguage {
        match self {
            Self::Native(language) => *language,
            Self::Cpp(_) => NativeLanguage::Cpp,
            Self::Go(_) => NativeLanguage::Go,
            Self::Java(_) => NativeLanguage::Java,
            Self::Json(_) => NativeLanguage::Json,
            Self::Lezer(_) => NativeLanguage::LezerGrammar,
            Self::Rust(_) => NativeLanguage::Rust,
            Self::Wast(_) => NativeLanguage::Wast,
            Self::Xml(_) => NativeLanguage::Xml,
            Self::Yaml(_) => NativeLanguage::Yaml,
        }
    }
}

/// Find a parser without discarding its configuration.
pub type MarkdownCodeParserResolver = dyn Fn(&str) -> Option<MarkdownCodeParser> + Send + Sync;

/// A shared load for a Markdown fence. The host owns and polls its attempt.
pub type MarkdownCodeLoad =
    NativeAsyncLanguageLoad<'static, NativeLanguageSupport, UnavailableLanguage>;

/// A selected fence parser or an async handle for one. Neither uses the fallback.
#[derive(Clone)]
pub enum MarkdownCodeSelection {
    Ready(MarkdownCodeParser),
    Load(Arc<MarkdownCodeLoad>),
}

/// Select a parser or load handle by the first word of the code info string.
/// Return `None` for no match. Reuse the same handle for the same description.
pub type MarkdownCodeSelectionResolver =
    dyn Fn(&str) -> Option<MarkdownCodeSelection> + Send + Sync;

#[derive(Clone)]
struct MountedCodeParser {
    parser: MarkdownCodeParser,
    root_data: Option<&'static LanguageFacet>,
}

impl From<MarkdownCodeParser> for MountedCodeParser {
    fn from(parser: MarkdownCodeParser) -> Self {
        Self {
            parser,
            root_data: None,
        }
    }
}

impl MountedCodeParser {
    fn from_load(load: &MarkdownCodeLoad) -> Option<Self> {
        let support = load.support()?;
        let language = support.language();
        // Keep the stock identity for the routes that can read it without
        // replacing metadata from an inner parser.
        let root_data = if matches!(
            language,
            NativeLanguage::Python
                | NativeLanguage::Php
                | NativeLanguage::Html
                | NativeLanguage::Vue
                | NativeLanguage::Angular
                | NativeLanguage::Jinja
                | NativeLanguage::Liquid
                | NativeLanguage::Markdown
                | NativeLanguage::Sql(_)
                | NativeLanguage::Javascript(_)
        ) {
            support.catalog_data_facet()
        } else {
            support.stream_data_facet()
        };
        Some(Self {
            parser: MarkdownCodeParser::from_loaded_support(&support),
            root_data,
        })
    }
}

/// Resolve the first word of a fenced code block's info string.
#[derive(Clone)]
pub enum MarkdownCodeLanguages {
    /// Match a canonical name or alias in catalog order, including fuzzy names.
    Catalog(Arc<[LanguageDescription]>),
    /// Return a native language, or `None` to use the fallback parser.
    Resolve(Arc<MarkdownCodeResolver>),
    /// Resolve a configured parser. `fallback` takes precedence over
    /// `MarkdownParserConfig::default_code_language` when no name matches.
    Configured {
        resolve: Arc<MarkdownCodeParserResolver>,
        fallback: Option<MarkdownCodeParser>,
    },
    /// Allow a named language to load on demand. Use `fallback` only when no
    /// language matches, not when a selected load has no support yet.
    /// Published stock fences can read their loaded language data facet.
    /// Stock Markdown also keeps its HTML mounts, but does not resolve child
    /// code fences. Loading does not install the selected extension or its support.
    Deferred {
        resolve: Arc<MarkdownCodeSelectionResolver>,
        fallback: Option<MarkdownCodeParser>,
    },
}

impl MarkdownParserConfig {
    /// Resolve the grammar for a raw info string without the fence markers.
    /// Use [`Self::code_parser`] to retain the parser configuration.
    pub fn code_language(&self, info: &str) -> Option<NativeLanguage> {
        self.code_parser(info).map(|parser| parser.language())
    }

    /// Resolve the named parser before either fallback. An empty info string
    /// bypasses named selection. A selected load without support returns
    /// `None`, not the fallback. Loaded catalog C++, Go, Java, JSON, Rust,
    /// WebAssembly, XML, and YAML retain their typed stock parsers.
    /// This query does not start an attempt or publish a mount.
    pub fn code_parser(&self, info: &str) -> Option<MarkdownCodeParser> {
        match self.code_selection(info)? {
            MarkdownCodeSelection::Ready(parser) => Some(parser),
            MarkdownCodeSelection::Load(load) => load
                .support()
                .map(|support| MarkdownCodeParser::from_loaded_support(&support)),
        }
    }

    fn code_selection(&self, info: &str) -> Option<MarkdownCodeSelection> {
        use MarkdownCodeSelection::Ready;
        let native = |language| Ready(MarkdownCodeParser::Native(language));
        let name = (!info.is_empty()).then(|| {
            info.split_once(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
                .map_or(info, |(name, _)| name)
        });
        let selected = match &self.code_languages {
            Some(MarkdownCodeLanguages::Catalog(catalog)) => name
                .and_then(|name| LanguageDescription::match_name(catalog, name, true))
                .and_then(LanguageDescription::built_in)
                .map(native),
            Some(MarkdownCodeLanguages::Resolve(resolve)) => {
                name.and_then(|name| resolve(name)).map(native)
            }
            Some(MarkdownCodeLanguages::Configured { resolve, fallback }) => name
                .and_then(|name| resolve(name))
                .or_else(|| fallback.clone())
                .map(Ready),
            Some(MarkdownCodeLanguages::Deferred { resolve, fallback }) => name
                .and_then(|name| resolve(name))
                .or_else(|| fallback.clone().map(Ready)),
            None => None,
        };
        selected.or(self.default_code_language.map(native))
    }
}

/// An embedded parser result and its source map into the Markdown document.
/// Stock and configured Java and Lezer grammar bodies use the host's editor line policy.
/// Python bodies retain the host's recorded lines and explicit separator policy.
#[derive(Clone)]
pub struct MarkdownMount(MountedDocument);

#[derive(Clone)]
enum MountedDocument {
    Syntax(Arc<MountedSyntax<NativeSyntax>>),
    StockMarkdown(Arc<MountedSyntax<SupportedDocument>>),
}

struct MountedSyntax<T> {
    code: Option<MountedCodeParser>,
    document: T,
    segments: Vec<Segment>,
}

#[derive(Clone)]
pub(super) struct PendingCodeMount {
    load: Arc<MarkdownCodeLoad>,
    ranges: Vec<Range<usize>>,
}

impl fmt::Debug for PendingCodeMount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingCodeMount")
            .field("language", &self.load.description().name)
            .field("ranges", &self.ranges)
            .finish()
    }
}

#[derive(Debug)]
struct Segment {
    source: Range<usize>,
    start: usize,
}

impl Segment {
    fn parsed_end(&self) -> usize {
        self.start + self.source.len()
    }
}

/// The ordered, nonempty segments of one mount. This map does not grant edit access.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MarkdownSourceMap<'a>(&'a [Segment]);

impl MarkdownSourceMap<'_> {
    pub(crate) fn same_mapping(self, other: Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }

    pub(crate) fn bounds(self) -> Range<usize> {
        self.0[0].source.start..self.0.last().unwrap().source.end
    }

    pub(crate) fn is_contiguous(self) -> bool {
        self.bounds().len() == self.0.last().unwrap().parsed_end()
    }

    /// The LR parser advances to the next segment at a join, even when a
    /// token ends there. The final segment owns EOF.
    pub(crate) fn source_offset(self, local: usize) -> usize {
        self.source_offset_with_side(local, Assoc::After)
    }

    pub(crate) fn source_offset_with_side(self, local: usize, side: Assoc) -> usize {
        let i = self.0.partition_point(|segment| match side {
            Assoc::Before => segment.parsed_end() < local,
            Assoc::After => segment.parsed_end() <= local,
        });
        self.0.get(i).map_or_else(
            || self.0.last().unwrap().source.end,
            |segment| segment.source.start + (local - segment.start),
        )
    }

    /// Project a line start, reading from the next segment in a gap.
    pub(crate) fn local_at_or_after(self, at: usize) -> Option<usize> {
        let i = self.0.partition_point(|segment| segment.source.end <= at);
        let segment = self.0.get(i)?;
        Some(segment.start + at.saturating_sub(segment.source.start))
    }

    /// A callback result may use either edge of a gap, but not its interior.
    pub(crate) fn contains_endpoint(self, at: usize) -> bool {
        let i = self.0.partition_point(|segment| segment.source.end < at);
        self.0
            .get(i)
            .is_some_and(|segment| segment.source.start <= at)
    }

    pub(crate) fn segment_at(self, at: usize, side: Assoc) -> Option<(Range<usize>, usize)> {
        let i = self.0.partition_point(|segment| match side {
            Assoc::Before => segment.source.end < at,
            Assoc::After => segment.source.end <= at,
        });
        let segment = self.0.get(i)?;
        let start = segment.source.start;
        (start < at || (start == at && side == Assoc::After))
            .then(|| (segment.source.clone(), segment.start))
    }
}

impl MarkdownDocument {
    /// Parse the HTML and code overlays. The resolver receives the first
    /// word of the code info string, or an empty string if none was given.
    /// Return `None` to leave that block unparsed.
    pub fn mounts<'a>(
        &'a self,
        resolve: impl Fn(&str) -> Option<NativeLanguage> + 'a,
    ) -> impl Iterator<Item = MarkdownMount> + 'a {
        self.mounts_with_settings(
            move |info, _| {
                resolve(info.split_whitespace().next().unwrap_or(""))
                    .map(|language| MarkdownCodeParser::Native(language).into())
            },
            StreamSettings::default(),
        )
        .filter_map(Result::ok)
    }

    // A host section can include the line break after the code block.
    // No other difference in the block bounds identifies the same source.
    pub(crate) fn code_block_ranges(
        &self,
        block: &Range<usize>,
    ) -> Option<impl Iterator<Item = Range<usize>> + Clone + '_> {
        use MarkdownNodeKind::{CodeBlock, CodeText, FencedCode};

        self.text().slice(block.clone())?;
        let (node, _) = self.path(block.start, false).find(|(node, _)| {
            matches!(node.kind, CodeBlock | FencedCode)
                && node.range.start == block.start
                && matches!(
                    self.text().slice(node.range.end..block.end),
                    Some("" | "\n" | "\r\n" | "\r")
                )
        })?;
        Some(
            node.children
                .iter()
                .filter(|child| child.kind == CodeText && !child.range.is_empty())
                .map(|child| child.range.clone()),
        )
    }

    pub(crate) fn configure_mounts(
        &mut self,
        config: &MarkdownParserConfig,
        settings: StreamSettings,
    ) -> Result<Vec<MarkdownMount>, ParseError> {
        let mut pending = Vec::new();
        let mounts = self
            .mounts_with_settings(
                |info, ranges| match config.code_selection(info)? {
                    MarkdownCodeSelection::Ready(parser) => Some(parser.into()),
                    MarkdownCodeSelection::Load(load) => {
                        let parser = MountedCodeParser::from_load(&load);
                        if parser.is_none() {
                            // Start or join even for an empty body. The handle retains the
                            // attempt; parsing does not poll it.
                            drop(load.load());
                            let ranges: Vec<_> = ranges
                                .iter()
                                .filter(|range| !range.is_empty())
                                .cloned()
                                .collect();
                            if !ranges.is_empty() {
                                pending.push(PendingCodeMount { load, ranges });
                            }
                        }
                        parser
                    }
                },
                settings,
            )
            .collect::<Result<_, _>>()?;
        self.pending_code = pending.into();
        Ok(mounts)
    }

    /// Source segments covered by placeholders, not by child syntax.
    pub(crate) fn pending_code_ranges(&self) -> Option<impl Iterator<Item = Range<usize>> + '_> {
        (!self.pending_code.is_empty()).then(|| {
            self.pending_code
                .iter()
                .flat_map(|fence| fence.ranges.iter().cloned())
        })
    }

    pub(crate) fn refresh_mounts(
        &self,
        settings: StreamSettings,
    ) -> Result<Option<(Self, Vec<MarkdownMount>)>, ParseError> {
        let mut support = HashMap::new();
        let mut mounts = Vec::new();
        let mut pending = Vec::new();
        for fence in &*self.pending_code {
            // Fences that share a handle use the same readiness result.
            let parser = support
                .entry(Arc::as_ptr(&fence.load))
                .or_insert_with(|| MountedCodeParser::from_load(&fence.load));
            if let Some(parser) = parser
                && let Some(mount) = self
                    .mount_with_settings(Some(parser.clone()), &fence.ranges, settings)
                    .transpose()?
            {
                mounts.push(mount);
            } else {
                pending.push(fence);
            }
        }
        if mounts.is_empty() {
            return Ok(None);
        }
        let mut doc = self.clone();
        doc.pending_code = pending.into_iter().cloned().collect();
        doc.parsed_bytes = 0;
        doc.reused_blocks = self.root().children.len();
        Ok(Some((doc, mounts)))
    }

    fn mounts_with_settings<'a>(
        &'a self,
        mut resolve: impl FnMut(&str, &[Range<usize>]) -> Option<MountedCodeParser> + 'a,
        settings: StreamSettings,
    ) -> impl Iterator<Item = Result<MarkdownMount, ParseError>> + 'a {
        self.overlays().filter_map(move |overlay| {
            let (language, ranges) = match overlay {
                MarkdownOverlay::Code { info, ranges } => (Some(resolve(info, &ranges)?), ranges),
                MarkdownOverlay::Html { ranges } => (None, ranges),
            };
            self.mount_with_settings(language, &ranges, settings)
        })
    }

    pub(crate) fn code_mount_range(
        &self,
        mut range: Range<usize>,
        language: Option<NativeLanguage>,
    ) -> Range<usize> {
        // The raw Markdown tree excluded the whole CRLF. With explicit
        // LF, these child parsers see the CR as part of the mounted line.
        let host = self.text();
        if self.mount_line_policy == WastLinePolicy::ExplicitLf
            && !host.has_explicit_lines()
            && matches!(
                language,
                Some(NativeLanguage::LezerGrammar | NativeLanguage::Python | NativeLanguage::Wast)
            )
            && host.splits_raw_crlf(range.end + 1)
        {
            range.end += 1;
        }
        range
    }

    fn mount_with_settings(
        &self,
        code: Option<MountedCodeParser>,
        ranges: &[Range<usize>],
        settings: StreamSettings,
    ) -> Option<Result<MarkdownMount, ParseError>> {
        let host = self.text();
        let parser = code.as_ref().map(|code| &code.parser);
        let native = parser.map(MarkdownCodeParser::language);
        let mut text = Text::default();
        let mut segments = Vec::with_capacity(ranges.len());
        for range in ranges.iter().filter(|range| !range.is_empty()).cloned() {
            let source = self.code_mount_range(range, native);
            let start = text.len();
            text = text.append_text(&host.slice_owned(source.clone())?).ok()?;
            segments.push(Segment { source, start });
        }
        if segments.is_empty() {
            return None;
        }
        if native == Some(NativeLanguage::Markdown)
            && code.as_ref().is_some_and(|code| code.root_data.is_some())
        {
            // The loaded stock parser mounts HTML, but has no code resolver.
            // Keep its published mounts without installing its extension.
            let document = SupportedDocument::parse_markdown_with_mount_lines(
                text,
                settings,
                Arc::default(),
                self.mount_line_policy,
            );
            return Some(document.map(|document| {
                MarkdownMount(MountedDocument::StockMarkdown(Arc::new(MountedSyntax {
                    code,
                    document,
                    segments,
                })))
            }));
        }
        let lone_cr_breaks = self.mount_line_policy.lone_cr_breaks();
        let syntax = match parser {
            Some(MarkdownCodeParser::Native(NativeLanguage::Cpp)) => cpp_language()
                .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(NativeLanguage::Go)) => go_language()
                .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(NativeLanguage::Java)) => java_language()
                .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(NativeLanguage::LezerGrammar)) => lezer_language()
                .parse_for_editor_with_policy(text, settings, self.mount_line_policy)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(NativeLanguage::Python)) => NativeSyntax::Python(
                PythonDocument::parse_with_line_policy(text, self.mount_line_policy),
            ),
            Some(MarkdownCodeParser::Native(NativeLanguage::Rust)) => rust_language()
                .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(NativeLanguage::Xml)) => xml_language()
                .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(NativeLanguage::Yaml)) => yaml_language()
                .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(NativeLanguage::Json)) if !lone_cr_breaks => {
                json_language()
                    .parse_for_editor_with_lines(text, settings, false)
                    .ok()?
                    .into_syntax()
            }
            Some(MarkdownCodeParser::Native(NativeLanguage::Wast)) => wast_language()
                .parse_for_editor_with_policy(text, settings, self.mount_line_policy)
                .ok()?
                .into_syntax(),
            Some(MarkdownCodeParser::Native(language)) if language.is_stylesheet() => {
                SupportedDocument::parse_stylesheet_for_editor(
                    *language,
                    text,
                    settings,
                    lone_cr_breaks,
                )
                .into_syntax()
            }
            Some(MarkdownCodeParser::Native(language)) => language
                .parse_with_stream_line_policy(text, settings, lone_cr_breaks)
                .ok()?,
            Some(parser) => {
                let parsed = match parser {
                    MarkdownCodeParser::Cpp(cpp) => cpp
                        .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Go(go) => go
                        .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Java(java) => java
                        .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Lezer(lezer) => lezer
                        .parse_for_editor_with_policy(text, settings, self.mount_line_policy)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Rust(rust) => rust
                        .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Xml(xml) => xml
                        .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Yaml(yaml) => yaml
                        .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Json(json) => json
                        .parse_for_editor_with_lines(text, settings, lone_cr_breaks)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    MarkdownCodeParser::Wast(wast) => wast
                        .parse_for_editor_with_policy(text, settings, self.mount_line_policy)
                        .map_err(SyntaxUpdateError::StrictSyntax),
                    _ => parser.parse(text, settings),
                };
                match parsed {
                    Ok(document) => document.into_syntax(),
                    Err(SyntaxUpdateError::StrictSyntax(error)) => {
                        return Some(Err(error.map_offset(|offset| {
                            MarkdownSourceMap(&segments).source_offset(offset)
                        })));
                    }
                    Err(_) => return None,
                }
            }
            None => NativeSyntax::Html(HtmlDocument::parse_with_options(
                text,
                HtmlOptions {
                    match_closing_tags: false,
                    ..HtmlOptions::default()
                },
            )),
        };
        Some(Ok(MarkdownMount(MountedDocument::Syntax(Arc::new(
            MountedSyntax {
                code,
                document: syntax,
                segments,
            },
        )))))
    }
}

impl MarkdownMount {
    pub fn language(&self) -> NativeLanguage {
        self.code_parser()
            .map_or(NativeLanguage::Html, MarkdownCodeParser::language)
    }

    fn code(&self) -> Option<&MountedCodeParser> {
        match &self.0 {
            MountedDocument::Syntax(mount) => mount.code.as_ref(),
            MountedDocument::StockMarkdown(mount) => mount.code.as_ref(),
        }
    }

    pub(crate) fn code_parser(&self) -> Option<&MarkdownCodeParser> {
        self.code().map(|code| &code.parser)
    }

    pub(crate) fn catalog_root_data_facet(&self) -> Option<&'static LanguageFacet> {
        self.code()?.root_data
    }

    pub(crate) fn uses_parser(&self, expected: &MarkdownCodeParser) -> bool {
        self.code_parser() == Some(expected)
    }

    pub(crate) fn has_mounted_folds(&self) -> bool {
        self.wast().is_some()
            || self.language().is_stylesheet()
            || matches!(
                self.code_parser(),
                Some(
                    MarkdownCodeParser::Cpp(_)
                        | MarkdownCodeParser::Go(_)
                        | MarkdownCodeParser::Java(_)
                        | MarkdownCodeParser::Json(_)
                        | MarkdownCodeParser::Native(NativeLanguage::Json)
                        | MarkdownCodeParser::Lezer(_)
                        | MarkdownCodeParser::Native(NativeLanguage::LezerGrammar)
                        | MarkdownCodeParser::Rust(_)
                        | MarkdownCodeParser::Xml(_)
                        | MarkdownCodeParser::Yaml(_)
                )
            )
    }

    /// Syntax positions are relative to the concatenated embedded source.
    pub fn syntax(&self) -> &NativeSyntax {
        match &self.0 {
            MountedDocument::Syntax(mount) => &mount.document,
            MountedDocument::StockMarkdown(mount) => mount.document.syntax(),
        }
    }

    pub(crate) fn stock_markdown(&self) -> Option<&SupportedDocument> {
        match &self.0 {
            MountedDocument::Syntax(_) => None,
            MountedDocument::StockMarkdown(mount) => Some(&mount.document),
        }
    }

    /// The Markdown byte ranges consumed by this parser, in input order.
    pub fn source_ranges(&self) -> impl ExactSizeIterator<Item = Range<usize>> + '_ {
        self.source_map()
            .0
            .iter()
            .map(|segment| segment.source.clone())
    }

    pub(crate) fn source_map(&self) -> MarkdownSourceMap<'_> {
        MarkdownSourceMap(match &self.0 {
            MountedDocument::Syntax(mount) => &mount.segments,
            MountedDocument::StockMarkdown(mount) => &mount.segments,
        })
    }

    pub(crate) fn wast(&self) -> Option<&WastDocument> {
        match self.syntax() {
            NativeSyntax::Wast(doc) => Some(doc),
            _ => None,
        }
    }

    /// Project embedded highlights into the original Markdown. If a token
    /// crosses excluded markup, split its span at that markup.
    pub fn highlights(&self) -> impl Iterator<Item = HighlightSpan<'_>> {
        let range = 0..self.syntax().text().len();
        let segments = self.source_map().0;
        let (base, composed) = match &self.0 {
            MountedDocument::Syntax(mount) => (mount.document.highlights(range), None),
            MountedDocument::StockMarkdown(mount) => (None, mount.document.highlights(range)),
        };
        base.into_iter()
            .flatten()
            .chain(composed.into_iter().flatten())
            .flat_map(|span| {
                let start =
                    segments.partition_point(|segment| segment.parsed_end() <= span.range.start);
                segments[start..]
                    .iter()
                    .take_while(move |segment| segment.start < span.range.end)
                    .map(move |segment| HighlightSpan {
                        range: segment.source.start + span.range.start.saturating_sub(segment.start)
                            ..segment.source.start + span.range.end.min(segment.parsed_end())
                                - segment.start,
                        tags: span.tags,
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::language::wast::WastNode;

    #[test]
    fn wast_node_projection_matches_pinned_lr_joins() {
        let span = |node: WastNode<'_>| {
            let range = node.range();
            json!([node.node_type().name(), range.start, range.end])
        };
        for row in include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/wast_markdown_callbacks.jsonl"
        ))
        .lines()
        .take(2)
        {
            let row: Value = serde_json::from_str(row).unwrap();
            assert_eq!(row["step"], "LR joins");
            let source = row["source"].as_str().unwrap();
            let mut input = String::new();
            let mut segments = Vec::new();
            for range in row["ranges"].as_array().unwrap() {
                let [from, to] = serde_json::from_value::<[usize; 2]>(range.clone()).unwrap();
                segments.push(Segment {
                    source: from..to,
                    start: input.len(),
                });
                input.push_str(&source[from..to]);
            }
            let length = input.len();
            let doc = WastDocument::parse(Text::new(input));
            let map = MarkdownSourceMap(&segments);
            let nodes: Vec<_> = doc
                .nodes()
                .map(|node| {
                    let node = node.in_markdown(map);
                    json!([span(node), node.parent().map(span)])
                })
                .collect();
            assert_eq!(json!(nodes), row["nodes"]);
            assert_eq!(doc.root().range(), 0..length);
        }
    }
}
