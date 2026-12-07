use std::{
    borrow::Cow,
    collections::HashMap,
    fmt,
    ops::Range,
    ptr,
    sync::{Arc, OnceLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        css::{CssLanguage, utf16::Options},
        javascript::{JavascriptLanguage, JavascriptTop, LocalScopes, jsx_data_utf16},
        less::LessLanguage,
        lezer::{LanguageFacet, ParseError, SyntaxNode, SyntaxTree, UnitNode, disjoint_contains},
        python::utf16::LocalScopes as PythonScopes,
        sass::SassLanguage,
        wast::wast_sublanguage_data_utf16,
    },
    language_data::{
        CppLanguage, GoLanguage, JavaLanguage, JsonLanguage, LanguageDescription, LezerLanguage,
        NativeAsyncLanguageLoad, NativeLanguage, PythonLanguage, RustLanguage, UnavailableLanguage,
        WastLanguage, XmlLanguage, YamlLanguage,
    },
    utf16::{ChangeDesc, StateContext},
};

use super::{MarkdownNodeKind, MarkdownSyntaxSource, MarkdownUnitSyntax};

/// A configured parser for a lossless Markdown code block. Selecting a
/// parser does not install its editor extension or completion sources.
#[derive(Clone)]
pub enum MarkdownUnitCodeParser {
    /// Parse C or C++ with the handle's node properties and strictness.
    /// A strict failure omits the overlay without using the default.
    Cpp(CppLanguage),
    Css(CssLanguage),
    /// Parse Go with the handle's node properties and strictness.
    /// A strict failure omits the overlay without using the default.
    Go(GoLanguage),
    /// Parse Java with the handle's top rule, node properties, and strictness.
    /// A strict failure omits the overlay without using the default.
    Java(JavaLanguage),
    Javascript(JavascriptLanguage),
    Json(JsonLanguage),
    /// Parse Lezer grammar files with the handle's node properties and strictness.
    /// A live strict error reports its original document position.
    Lezer(LezerLanguage),
    /// Parse a Less stylesheet with the configured node rows and strictness.
    Less(LessLanguage),
    /// Parse Python `Script` with the handle's node properties and strictness.
    /// Disjoint code ranges must retain the LF before each gap. Their full
    /// span is limited to 2^20 units. Native recovery can differ from Lezer.
    /// A failed parse omits the overlay without using the default.
    Python(PythonLanguage),
    /// Parse Rust with the handle's node properties and strictness.
    /// A live strict error reports its original document position.
    Rust(RustLanguage),
    /// Parse SCSS or indented Sass with the configured top, rows, and strictness.
    Sass(SassLanguage),
    /// Use this SQL dialect's tokenizer, configured node rows and parser wrappers.
    Sql(crate::language::sql::SqlLanguage),
    /// Parse WAT or WAST with the handle's node properties and strictness.
    /// Report a strict syntax error at its document offset.
    Wast(WastLanguage),
    /// Parse XML with the handle's node properties and strictness.
    /// Report a strict syntax error at its document offset.
    Xml(XmlLanguage),
    /// Parse YAML with the handle's node properties and strictness.
    /// A strict failure omits the overlay without using the default.
    Yaml(YamlLanguage),
}

mod mounted;
mod sql;
use mounted::mounted_fragments;
mod wast_xml;

impl PartialEq for MarkdownUnitCodeParser {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Cpp(a), Self::Cpp(b)) => a == b,
            (Self::Css(a), Self::Css(b)) => a.same_configuration(b),
            (Self::Go(a), Self::Go(b)) => a == b,
            (Self::Java(a), Self::Java(b)) => a == b,
            (Self::Javascript(a), Self::Javascript(b)) => a.same_configuration(b),
            (Self::Json(a), Self::Json(b)) => a == b,
            (Self::Lezer(a), Self::Lezer(b)) => a == b,
            (Self::Less(a), Self::Less(b)) => a.same_configuration(b),
            (Self::Python(a), Self::Python(b)) => a.same_configuration(b),
            (Self::Rust(a), Self::Rust(b)) => a == b,
            (Self::Sass(a), Self::Sass(b)) => a.same_configuration(b),
            (Self::Sql(a), Self::Sql(b)) => a.same_configuration(b),
            (Self::Wast(a), Self::Wast(b)) => a == b,
            (Self::Xml(a), Self::Xml(b)) => a == b,
            (Self::Yaml(a), Self::Yaml(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for MarkdownUnitCodeParser {}

impl MarkdownUnitCodeParser {
    fn mounted_result(
        &self,
        result: Result<SyntaxTree, ParseError>,
    ) -> Result<Option<Arc<SyntaxTree>>, ConfigurationError> {
        match result {
            Err(error @ ParseError::UnexpectedToken { .. }) if self.rejects_syntax_error() => {
                Err(ConfigurationError::StrictSyntax(error))
            }
            other => Ok(other.ok().map(Arc::new)),
        }
    }

    fn rejects_syntax_error(&self) -> bool {
        match self {
            Self::Cpp(language) => language.is_strict(),
            Self::Go(language) => language.is_strict(),
            Self::Javascript(language) => language.is_strict(),
            Self::Json(language) => language.is_strict(),
            Self::Lezer(language) => language.is_strict(),
            Self::Java(language) => language.is_strict(),
            Self::Rust(language) => language.is_strict(),
            Self::Wast(_) | Self::Xml(_) | Self::Css(_) | Self::Less(_) | Self::Sass(_) => true,
            _ => false,
        }
    }

    fn parse(&self, units: &[u16], ranges: &[Range<usize>]) -> Result<SyntaxTree, ParseError> {
        match self {
            Self::Cpp(language) => language.parse_utf16_ranges(units, ranges),
            Self::Css(language) => language.parse_utf16_ranges(units, ranges),
            Self::Go(language) => language.parse_utf16_ranges(units, ranges),
            Self::Java(language) => language.parse_utf16_ranges(units, ranges),
            Self::Less(language) => language.parse_utf16_ranges(units, ranges),
            Self::Python(language) => language.parse_markdown_utf16(units, ranges),
            Self::Rust(language) => language.parse_utf16_ranges(units, ranges),
            Self::Sass(language) => language.parse_utf16_ranges(units, ranges),
            Self::Sql(language) => language.parse_utf16_ranges(units, ranges, false),
            Self::Javascript(language) => {
                language.parse_top_utf16_ranges(JavascriptTop::Script, units, ranges)
            }
            Self::Json(language) => language.parse_utf16_ranges(units, ranges),
            Self::Lezer(language) => language.parse_utf16_ranges(units, ranges),
            Self::Wast(language) => language.parse_utf16_ranges(units, ranges),
            Self::Xml(language) => language.parse_mount(units, ranges, &[]),
            Self::Yaml(language) => language.parse_utf16_ranges(units, ranges),
        }
    }
}

/// Synchronous code-language selection for lossless CommonMark.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct MarkdownUnitCodeConfig {
    /// Match the first word of `CodeInfo` against these exact UTF-16 sequences
    /// in order. Matching is case-sensitive and does not decode escapes or
    /// replace surrogates. ECMAScript whitespace ends the word. An empty key
    /// matches info that starts with such whitespace, not a fence without info.
    pub code_languages: Arc<[(Vec<u16>, MarkdownUnitCodeParser)]>,
    /// Use this parser for unmatched fences, fences without info, and indented
    /// code blocks. A selected parser's failure does not select the default.
    pub default_code_language: Option<MarkdownUnitCodeParser>,
}

impl MarkdownUnitCodeConfig {
    pub(super) fn is_empty(&self) -> bool {
        self.code_languages.is_empty() && self.default_code_language.is_none()
    }
}

/// Select an existing parser using the exact UTF-16 units of the first word
/// of a nonempty `CodeInfo`. Return `None` to use the default parser.
/// The resolver can run while evaluating a transaction that is not applied.
/// Keep it deterministic and free of side effects.
pub type MarkdownUnitCodeResolver = dyn Fn(&[u16]) -> Option<MarkdownUnitCodeParser> + Send + Sync;

/// Select from an ordered catalog of descriptions and their already loaded
/// parsers. Match names like the stock synchronous Markdown array: an exact
/// match wins before a fuzzy match. Matching does not start a load.
pub fn markdown_code_catalog_utf16(
    entries: impl IntoIterator<Item = (LanguageDescription, MarkdownUnitCodeParser)>,
) -> Arc<MarkdownUnitCodeResolver> {
    let (descriptions, parsers): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
    Arc::new(move |word| {
        let index = catalog_index(&descriptions, word)?;
        Some(parsers[index].clone())
    })
}

/// A shared deferred parser for a lossless Markdown fence. The host polls it.
pub type MarkdownUnitCodeLoad =
    NativeAsyncLanguageLoad<'static, MarkdownUnitCodeParser, UnavailableLanguage>;

/// A selected parser, or the load that will provide it. A selected load does
/// not use the default parser while pending or after failure.
#[derive(Clone)]
pub enum MarkdownUnitCodeChoice {
    Ready(MarkdownUnitCodeParser),
    Load(Arc<MarkdownUnitCodeLoad>),
}

/// Select a parser or shared load by the exact UTF-16 first word of the info.
/// Return `None` to use the default. Reuse the load for the same description.
pub type MarkdownUnitCodeLoadResolver =
    dyn Fn(&[u16]) -> Option<MarkdownUnitCodeChoice> + Send + Sync;

/// Make a resolver for a caller-supplied catalog of shared parser loads.
/// Name matching uses the catalog's order. A lookup does not start a load.
pub fn markdown_code_catalog_loads_utf16(
    entries: impl IntoIterator<Item = Arc<MarkdownUnitCodeLoad>>,
) -> Arc<MarkdownUnitCodeLoadResolver> {
    let loads = entries.into_iter().collect::<Vec<_>>();
    let descriptions = loads
        .iter()
        .map(|load| *load.description())
        .collect::<Vec<_>>();
    Arc::new(move |word| {
        let index = catalog_index(&descriptions, word)?;
        Some(MarkdownUnitCodeChoice::Load(loads[index].clone()))
    })
}

fn catalog_index(descriptions: &[LanguageDescription], word: &[u16]) -> Option<usize> {
    let found = LanguageDescription::match_name_utf16(descriptions, word, true)?;
    descriptions.iter().position(|entry| ptr::eq(entry, found))
}

#[derive(Clone)]
pub(in crate::language) enum MarkdownUnitCodeSelection {
    Rules(MarkdownUnitCodeConfig),
    Resolve {
        resolve: Arc<MarkdownUnitCodeResolver>,
        default: Option<MarkdownUnitCodeParser>,
    },
    Deferred {
        resolve: Arc<MarkdownUnitCodeLoadResolver>,
        default: Option<MarkdownUnitCodeParser>,
    },
}

impl PartialEq for MarkdownUnitCodeSelection {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Rules(a), Self::Rules(b)) => a == b,
            (
                Self::Resolve {
                    resolve: a,
                    default: ad,
                },
                Self::Resolve {
                    resolve: b,
                    default: bd,
                },
            ) => Arc::ptr_eq(a, b) && ad == bd,
            (
                Self::Deferred {
                    resolve: a,
                    default: ad,
                },
                Self::Deferred {
                    resolve: b,
                    default: bd,
                },
            ) => Arc::ptr_eq(a, b) && ad == bd,
            _ => false,
        }
    }
}

impl Eq for MarkdownUnitCodeSelection {}

impl MarkdownUnitCodeSelection {
    pub(super) fn stages_code(&self) -> bool {
        match self {
            Self::Rules(config) => config
                .code_languages
                .iter()
                .map(|(_, p)| p)
                .chain(config.default_code_language.iter())
                .any(|p| {
                    matches!(
                        p,
                        MarkdownUnitCodeParser::Go(_)
                            | MarkdownUnitCodeParser::Lezer(_)
                            | MarkdownUnitCodeParser::Cpp(_)
                            | MarkdownUnitCodeParser::Java(_)
                            | MarkdownUnitCodeParser::Json(_)
                            | MarkdownUnitCodeParser::Rust(_)
                            | MarkdownUnitCodeParser::Sql(_)
                            | MarkdownUnitCodeParser::Wast(_)
                            | MarkdownUnitCodeParser::Xml(_)
                    )
                }),
            Self::Resolve { .. } => true,
            Self::Deferred { .. } => false,
        }
    }

    fn select(&self, info: Option<&[u16]>) -> Option<MarkdownUnitCodeChoice> {
        // The pin tests the info before running /\S*/, which can return an empty word.
        let word = info.filter(|info| !info.is_empty()).and_then(|info| {
            info.split(|&unit| {
                matches!(
                    unit,
                    0x0009..=0x000d | 0x0020 | 0x00a0 | 0x1680 | 0x2000..=0x200a
                        | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
                )
            })
            .next()
        });
        match self {
            Self::Rules(config) => word
                .and_then(|word| {
                    config
                        .code_languages
                        .iter()
                        .find_map(|(key, parser)| (key == word).then_some(parser))
                })
                .or(config.default_code_language.as_ref())
                .cloned()
                .map(MarkdownUnitCodeChoice::Ready),
            Self::Resolve { resolve, default } => word
                .and_then(|word| resolve(word))
                .or_else(|| default.clone())
                .map(MarkdownUnitCodeChoice::Ready),
            Self::Deferred { resolve, default } => word
                .and_then(|word| resolve(word))
                .or_else(|| default.clone().map(MarkdownUnitCodeChoice::Ready)),
        }
    }
}

/// Match one exact, case-sensitive first word of a fenced code info string.
/// Use the given JSON parser without installing its editor extension.
#[derive(Clone, Eq, PartialEq)]
pub struct MarkdownJsonFence {
    word: Arc<[u16]>,
    language: JsonLanguage,
}

impl MarkdownJsonFence {
    /// A fence with no info never matches. The word must be nonempty and
    /// contain no ECMAScript whitespace to match any fence.
    pub fn new(word: &str, language: JsonLanguage) -> Self {
        Self {
            word: word.encode_utf16().collect(),
            language,
        }
    }

    pub(super) fn into_code_config(self) -> MarkdownUnitCodeConfig {
        MarkdownUnitCodeConfig {
            code_languages: if self.word.is_empty() {
                Arc::default()
            } else {
                Arc::new([(
                    self.word.to_vec(),
                    MarkdownUnitCodeParser::Json(self.language),
                )])
            },
            default_code_language: None,
        }
    }
}

struct CodeOverlay {
    kind: MarkdownNodeKind,
    host: Range<usize>,
    ranges: Vec<Range<usize>>,
    tree: Arc<SyntaxTree>,
    parser: MarkdownUnitCodeParser,
    completion: CodeCompletion,
}

impl fmt::Debug for CodeOverlay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodeOverlay")
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("ranges", &self.ranges)
            .field("tree", &self.tree)
            .field("completion", &self.completion)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
enum CodeCompletion {
    None,
    Stylesheet(OnceLock<Options>),
    Javascript { scopes: LocalScopes, jsx: bool },
    Python(PythonScopes),
    Xml,
}

/// A fence whose selected parser was not available for this snapshot.
#[derive(Clone)]
pub struct MarkdownUnitPendingCode {
    kind: MarkdownNodeKind,
    host: Range<usize>,
    ranges: Vec<Range<usize>>,
    load: Arc<MarkdownUnitCodeLoad>,
}

impl MarkdownUnitPendingCode {
    /// The original fenced block in document UTF-16 units.
    pub fn host_range(&self) -> Range<usize> {
        self.host.clone()
    }

    /// The exact code ranges. The list is empty for a fence with no body.
    pub fn included_ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    /// The shared loader. Poll its pending attempt outside the transaction.
    pub fn load(&self) -> &Arc<MarkdownUnitCodeLoad> {
        &self.load
    }
}

#[derive(Default)]
pub(super) struct CodeOverlays {
    pub(super) code: Vec<MarkdownUnitCode>,
    pub(super) json: Vec<MarkdownUnitJson>,
    pub(super) pending: Vec<MarkdownUnitPendingCode>,
    declined: Vec<Range<usize>>,
    sql: HashMap<usize, sql::Fence>,
}

impl CodeOverlays {
    pub(super) fn collect(
        syntax: &MarkdownUnitSyntax,
        selection: &MarkdownUnitCodeSelection,
        reuse: Option<(&MarkdownUnitSyntax, &ChangeDesc)>,
        mut work: Option<&mut Vec<CodeWork>>,
    ) -> Result<Self, ConfigurationError> {
        use MarkdownNodeKind::{CodeBlock, CodeInfo, CodeText, FencedCode};

        let mut nodes = vec![syntax.root()];
        let mut result = Self::default();
        let mut source = None;
        let mut sql_input = None;
        let mount_previous = reuse;
        let reuse = reuse
            .filter(|(previous, _)| {
                previous.pending_code_overlays().is_empty()
                    && (!previous.code_overlays().is_empty() || !previous.code.declined.is_empty())
            })
            .map(|(previous, changes)| {
                BlockReuse::new(
                    previous,
                    changes,
                    source.get_or_insert_with(|| units(syntax.source())),
                )
            });
        let mut loaded = HashMap::new();
        while let Some(node) = nodes.pop() {
            if !syntax.is_complete() && node.range().start >= syntax.coverage {
                continue;
            }
            let kind = node.kind();
            if !matches!(kind, FencedCode | CodeBlock) {
                nodes.extend(node.children().rev());
                continue;
            }
            let ranges = node
                .children()
                .filter(|child| child.kind() == CodeText)
                .map(|child| child.range())
                // parseMixed visits a whole CodeText that starts before its
                // stop, but does not visit a later segment after a quote mark.
                .filter(|range| !range.is_empty() && range.start < syntax.coverage)
                .collect::<Vec<_>>();
            let host = node.range();
            if let Some(reuse) = &reuse
                && host.end <= syntax.coverage
                && let Some(decision) =
                    reuse.selection(syntax, &host, &ranges, kind, source.as_deref().unwrap())
            {
                match decision {
                    PreviousSelection::Mounted(old) => {
                        if let Some(seed) = reuse.previous.code.sql.get(&old.host.start) {
                            result.sql.insert(host.start, seed.clone());
                        }
                        result.mount(&old.parser, kind, host, ranges, Some(old.tree.clone()))
                    }
                    PreviousSelection::Declined => result.declined.push(host),
                }
                continue;
            }
            if let Some(old) = wast_xml::unchanged(mount_previous, syntax, &host, &ranges, kind) {
                result.mount(&old.parser, kind, host, ranges, Some(old.tree.clone()));
                continue;
            }
            let info = node
                .children()
                .find(|child| child.kind() == CodeInfo)
                .map(|info| &source.get_or_insert_with(|| units(syntax.source()))[info.range()]);
            let Some(choice) = selection.select(info) else {
                result.declined.push(host);
                continue;
            };
            let parser = match choice {
                MarkdownUnitCodeChoice::Ready(parser) => parser,
                MarkdownUnitCodeChoice::Load(load) => {
                    let (_, parser) = loaded.entry(Arc::as_ptr(&load)).or_insert_with(|| {
                        let support = load.support();
                        if support.is_none() {
                            drop(load.load());
                        }
                        (load.clone(), support)
                    });
                    let Some(parser) = parser else {
                        result.pending.push(MarkdownUnitPendingCode {
                            kind,
                            host,
                            ranges,
                            load,
                        });
                        continue;
                    };
                    parser.as_ref().clone()
                }
            };
            if !ranges.is_empty() {
                let input = source.get_or_insert_with(|| units(syntax.source()));
                if let MarkdownUnitCodeParser::Sql(language) = &parser {
                    let fragments =
                        mounted_fragments(mount_previous, &parser, &host, &ranges, kind);
                    let seeds = mount_previous.map(|(old, _)| &old.code.sql);
                    let stop = (syntax.coverage < input.len()).then_some(syntax.coverage);
                    let mut job = sql::Job::start(
                        language,
                        &ranges,
                        input,
                        stop,
                        &mut sql_input,
                        seeds,
                        &fragments,
                    )
                    .map_err(ConfigurationError::StrictSyntax)?;
                    if let Some(work) = work.as_deref_mut() {
                        work.push(CodeWork {
                            parser,
                            kind,
                            host,
                            ranges,
                            stop: syntax.coverage,
                            job: CodeJob::Sql(job),
                        });
                        continue;
                    }
                    let seed = job
                        .advance(usize::MAX)
                        .map_err(ConfigurationError::StrictSyntax)?
                        .1
                        .expect("unlimited SQL parse");
                    let tree = seed.output.tree.clone();
                    result.sql.insert(host.start, seed);
                    result.mount(&parser, kind, host, ranges, Some(tree));
                    continue;
                }
                let style = match &parser {
                    MarkdownUnitCodeParser::Css(l) => Some(l.physical_grammar()),
                    MarkdownUnitCodeParser::Less(l) => Some(l.physical_grammar()),
                    MarkdownUnitCodeParser::Sass(l) => Some(l.physical_grammar()),
                    _ => None,
                };
                if let Some(style) = style {
                    let fragments =
                        mounted_fragments(mount_previous, &parser, &host, &ranges, kind);
                    let origin = ranges[0].start;
                    let stop = syntax.coverage.saturating_sub(origin);
                    let mut job =
                        crate::language::css::timed::mounted_job(style, input, &ranges, &fragments)
                            .map_err(ConfigurationError::StrictSyntax)?;
                    if let Some(work) = work.as_deref_mut() {
                        work.push(CodeWork {
                            stop,
                            parser,
                            kind,
                            host,
                            ranges,
                            job: CodeJob::Stylesheet(job),
                        });
                    } else {
                        let parsed = job
                            .advance(stop, usize::MAX)
                            .map(|s| s.output.expect("unlimited stylesheet parse").tree)
                            .map_err(|e| e.map_offset(|at| at + origin));
                        result.mount(&parser, kind, host, ranges, parser.mounted_result(parsed)?);
                    }
                    continue;
                }
                if let MarkdownUnitCodeParser::Go(language) = &parser {
                    let fragments =
                        mounted_fragments(mount_previous, &parser, &host, &ranges, kind);
                    let origin = ranges[0].start;
                    let stop = syntax.coverage.saturating_sub(origin);
                    let mut job = language
                        .mounted_job(input, &ranges, &fragments)
                        .map_err(ConfigurationError::StrictSyntax)?;
                    if let Some(work) = work.as_deref_mut() {
                        work.push(CodeWork {
                            stop,
                            parser,
                            kind,
                            host,
                            ranges,
                            job: CodeJob::Go(job),
                        });
                        continue;
                    }
                    let parsed = job
                        .advance(stop, usize::MAX)
                        .map(|s| s.output.expect("unlimited Go parse").tree)
                        .map_err(|e| e.map_offset(|at| at + origin));
                    result.mount(&parser, kind, host, ranges, parser.mounted_result(parsed)?);
                    continue;
                }
                if matches!(
                    &parser,
                    MarkdownUnitCodeParser::Wast(_) | MarkdownUnitCodeParser::Xml(_)
                ) {
                    let fragments =
                        mounted_fragments(mount_previous, &parser, &host, &ranges, kind);
                    if let Some(work) = work.as_deref_mut() {
                        let job = wast_xml::job(&parser, input, &ranges, &fragments)
                            .map_err(ConfigurationError::StrictSyntax)?;
                        work.push(CodeWork {
                            stop: syntax.coverage.saturating_sub(ranges[0].start),
                            parser,
                            kind,
                            host,
                            ranges,
                            job: CodeJob::WastXml(job),
                        });
                        continue;
                    }
                    let parsed = match &parser {
                        MarkdownUnitCodeParser::Xml(p) => p.parse_mount(input, &ranges, &fragments),
                        MarkdownUnitCodeParser::Wast(p) => {
                            p.parse_mount(input, &ranges, &fragments)
                        }
                        _ => unreachable!(),
                    };
                    result.mount(&parser, kind, host, ranges, parser.mounted_result(parsed)?);
                    continue;
                }
                if matches!(
                    &parser,
                    MarkdownUnitCodeParser::Lezer(_)
                        | MarkdownUnitCodeParser::Cpp(_)
                        | MarkdownUnitCodeParser::Java(_)
                        | MarkdownUnitCodeParser::Json(_)
                        | MarkdownUnitCodeParser::Rust(_)
                ) {
                    let fragments =
                        mounted_fragments(mount_previous, &parser, &host, &ranges, kind);
                    let gaps =
                        crate::language::body_fragments::physical_gaps(&fragments, ranges[0].start);
                    let job = match &parser {
                        MarkdownUnitCodeParser::Lezer(lang) => {
                            lang.ranged_job(input, &ranges).map(|mut job| {
                                job.use_mounted_fragments(gaps);
                                CodeJob::Lezer(job)
                            })
                        }
                        MarkdownUnitCodeParser::Cpp(lang) => lang
                            .parse_job_utf16_ranges(input.to_vec(), &ranges)
                            .map(|mut job| {
                                job.use_mounted_fragments(gaps);
                                CodeJob::Cpp(job)
                            }),
                        MarkdownUnitCodeParser::Java(lang) => lang
                            .parse_job_utf16_ranges(input.to_vec(), &ranges)
                            .map(|mut job| {
                                job.use_mounted_fragments(gaps);
                                CodeJob::Java(job)
                            }),
                        MarkdownUnitCodeParser::Rust(lang) => lang
                            .parse_job_utf16_ranges(input.to_vec(), &ranges)
                            .map(|mut job| {
                                job.use_mounted_fragments(gaps);
                                CodeJob::Rust(job)
                            }),
                        MarkdownUnitCodeParser::Json(lang) => lang
                            .parse_job_utf16_ranges(input.to_vec(), &ranges)
                            .map(|mut job| {
                                job.use_mounted_fragments(gaps);
                                CodeJob::Json(job)
                            }),
                        _ => unreachable!(),
                    };
                    let mut task = CodeWork {
                        stop: syntax.coverage.saturating_sub(ranges[0].start),
                        parser,
                        host,
                        ranges,
                        kind,
                        job: job.map_err(ConfigurationError::StrictSyntax)?,
                    };
                    if let Some(work) = work.as_deref_mut() {
                        work.push(task);
                    } else {
                        match task.advance(usize::MAX) {
                            Ok(step) => {
                                task.mount(&mut result, step.output.expect("complete code mount"))
                            }
                            Err(error) => task.check_error(error)?,
                        }
                    }
                    continue;
                }
                let tree = parser.mounted_result(parser.parse(input, &ranges))?;
                result.mount(&parser, kind, host, ranges, tree);
            }
        }
        Ok(result)
    }

    pub(super) fn refresh(
        &self,
        source: &MarkdownSyntaxSource,
    ) -> Result<Option<Self>, ConfigurationError> {
        let mut ready = HashMap::new();
        for fence in &self.pending {
            ready
                .entry(Arc::as_ptr(&fence.load))
                .or_insert_with(|| fence.load.support());
        }
        if ready.values().all(Option::is_none) {
            return Ok(None);
        }
        let mut result = Self {
            code: self.code.clone(),
            json: self.json.clone(),
            pending: Vec::new(),
            declined: self.declined.clone(),
            sql: self.sql.clone(),
        };
        let mut input = None;
        let mut sql_input = None;
        for fence in &self.pending {
            match &ready[&Arc::as_ptr(&fence.load)] {
                Some(parser) => {
                    if !fence.ranges.is_empty() {
                        let input = input.get_or_insert_with(|| units(source));
                        let tree = if let MarkdownUnitCodeParser::Sql(language) = parser.as_ref() {
                            let mut job = sql::Job::start(
                                language,
                                &fence.ranges,
                                input,
                                None,
                                &mut sql_input,
                                None,
                                &[],
                            )
                            .map_err(ConfigurationError::StrictSyntax)?;
                            let seed = job
                                .advance(usize::MAX)
                                .map_err(ConfigurationError::StrictSyntax)?
                                .1
                                .expect("unlimited SQL parse");
                            let tree = seed.output.tree.clone();
                            result.sql.insert(fence.host.start, seed);
                            Some(tree)
                        } else {
                            parser.mounted_result(parser.parse(input, &fence.ranges))?
                        };
                        result.mount(
                            parser,
                            fence.kind,
                            fence.host.clone(),
                            fence.ranges.clone(),
                            tree,
                        );
                    }
                }
                None => result.pending.push(fence.clone()),
            }
        }
        result
            .code
            .sort_unstable_by_key(|overlay| overlay.host_range().start);
        result
            .json
            .sort_unstable_by_key(|overlay| overlay.host_range().start);
        Ok(Some(result))
    }

    fn mount(
        &mut self,
        parser: &MarkdownUnitCodeParser,
        kind: MarkdownNodeKind,
        host: Range<usize>,
        ranges: Vec<Range<usize>>,
        tree: Option<Arc<SyntaxTree>>,
    ) {
        // A failed inner parse leaves the outer tree and other mounts available.
        let Some(tree) = tree else {
            return;
        };
        use MarkdownUnitCodeParser::{
            Cpp, Css, Go, Java, Javascript, Json, Less, Lezer, Python, Rust, Sass, Sql, Wast, Xml,
            Yaml,
        };
        let overlay = MarkdownUnitCode(Arc::new(CodeOverlay {
            kind,
            host,
            ranges,
            tree,
            parser: parser.clone(),
            completion: match parser {
                Css(_) | Less(_) | Sass(_) => CodeCompletion::Stylesheet(OnceLock::new()),
                Javascript(language) => CodeCompletion::Javascript {
                    scopes: LocalScopes::default(),
                    jsx: language.options().jsx,
                },
                Python(_) => CodeCompletion::Python(PythonScopes::default()),
                Xml(_) => CodeCompletion::Xml,
                Cpp(_) | Go(_) | Java(_) | Json(_) | Lezer(_) | Rust(_) | Sql(_) | Wast(_)
                | Yaml(_) => CodeCompletion::None,
            },
        }));
        if matches!(parser, Json(_)) {
            let index = self
                .json
                .partition_point(|prior| prior.host_range().start < overlay.0.host.start);
            self.json.insert(index, MarkdownUnitJson(overlay.clone()));
        }
        let index = self
            .code
            .partition_point(|prior| prior.0.host.start < overlay.0.host.start);
        self.code.insert(index, overlay);
    }
}

pub(super) struct CodeWork {
    parser: MarkdownUnitCodeParser,
    kind: MarkdownNodeKind,
    host: Range<usize>,
    ranges: Vec<Range<usize>>,
    stop: usize,
    job: CodeJob,
}
pub(super) enum CodeOutput {
    Tree(Arc<SyntaxTree>),
    Sql(sql::Fence),
}

pub(super) struct CodeStep {
    pub(super) rounds: usize,
    pub(super) output: Option<CodeOutput>,
}

enum CodeJob {
    Go(crate::language::lezer::LrUnitParseJob),
    WastXml(crate::language::lezer::LrUnitParseJob),
    Stylesheet(crate::language::lezer::LrUnitParseJob),
    Sql(sql::Job),
    Lezer(crate::language::lezer_grammar::LezerUnitParseJob),
    Json(crate::language::json::JsonUnitParseJob),
    Cpp(crate::language::cpp::CppUnitParseJob),
    Java(crate::language::java::JavaUnitParseJob),
    Rust(crate::language::rust::RustUnitParseJob),
}
impl CodeWork {
    pub(super) fn advance(&mut self, rounds: usize) -> Result<CodeStep, ParseError> {
        let step = match &mut self.job {
            CodeJob::Sql(job) => {
                let (rounds, result) = job.advance(rounds)?;
                return Ok(CodeStep {
                    rounds,
                    output: result.map(CodeOutput::Sql),
                });
            }
            CodeJob::Go(job) | CodeJob::WastXml(job) | CodeJob::Stylesheet(job) => job
                .advance(self.stop, rounds)
                .map_err(|error| error.map_offset(|at| at + self.ranges[0].start)),
            CodeJob::Lezer(job) => job
                .advance(self.stop, rounds)
                .map_err(|error| error.map_offset(|at| at + self.ranges[0].start)),
            CodeJob::Json(job) => job.advance(self.stop, rounds),
            CodeJob::Cpp(job) => job.advance(self.stop, rounds),
            CodeJob::Java(job) => job.advance(self.stop, rounds),
            CodeJob::Rust(job) => job.advance(self.stop, rounds),
        }?;
        Ok(CodeStep {
            rounds: step.rounds,
            output: step.output.map(|o| CodeOutput::Tree(Arc::new(o.tree))),
        })
    }

    pub(super) fn check_error(&self, error: ParseError) -> Result<(), ConfigurationError> {
        if matches!(self.job, CodeJob::Sql(_))
            || self.parser.rejects_syntax_error()
                && matches!(error, ParseError::UnexpectedToken { .. })
        {
            Err(ConfigurationError::StrictSyntax(error))
        } else {
            Ok(())
        }
    }
    pub(super) fn mount(self, overlays: &mut CodeOverlays, output: CodeOutput) {
        let tree = match output {
            CodeOutput::Sql(seed) => {
                let tree = seed.output.tree.clone();
                overlays.sql.insert(self.host.start, seed);
                tree
            }
            CodeOutput::Tree(tree) => tree,
        };
        overlays.mount(&self.parser, self.kind, self.host, self.ranges, Some(tree));
    }
}

enum PreviousSelection<'a> {
    Mounted(&'a CodeOverlay),
    Declined,
}

struct BlockReuse<'a> {
    previous: &'a MarkdownUnitSyntax,
    gaps: Vec<(Range<usize>, Range<usize>)>,
}

impl<'a> BlockReuse<'a> {
    fn new(previous: &'a MarkdownUnitSyntax, changes: &ChangeDesc, input: &[u16]) -> Self {
        let gaps = changes
            .gaps()
            .filter_map(|(old, mut new)| {
                if old.end != changes.length() || new.end != changes.new_length() {
                    // Lezer drops short fragments between changes. At an open
                    // end, Markdown stops reuse before the last blank line.
                    if old.len() < 128 {
                        return None;
                    }
                    let blank = input[new.clone()]
                        .windows(2)
                        .rposition(|pair| pair == [10, 10])?;
                    new.end = new.start + blank.checked_sub(1)?;
                }
                Some((old, new))
            })
            .collect();
        Self { previous, gaps }
    }

    fn selection(
        &self,
        syntax: &MarkdownUnitSyntax,
        host: &Range<usize>,
        ranges: &[Range<usize>],
        kind: MarkdownNodeKind,
        input: &[u16],
    ) -> Option<PreviousSelection<'_>> {
        use MarkdownNodeKind::{Blockquote, FencedCode};
        let (outer_kind, outer) = syntax.top_level_block_at(host.start)?;
        if !matches!(outer_kind, Blockquote | FencedCode) {
            return None;
        }
        let index = self.gaps.partition_point(|(_, new)| new.end <= outer.start);
        let (old, new) = self.gaps.get(index)?;
        if outer.start < new.start || outer.end > new.end {
            return None;
        }
        // At an open start, take only blocks separated from the edit by a
        // blank line. The outer projection already checks the new context.
        if (old.start != 0 || new.start != 0)
            && (outer.start - new.start < 2 || input[outer.start - 2..outer.start] != [10, 10])
        {
            return None;
        }
        // The inner tree is relative to the first included range. Reuse it
        // only if a uniform shift maps every segment back to the old mount.
        let map = |range: &Range<usize>| {
            range.start - new.start + old.start..range.end - new.start + old.start
        };
        let old_host = map(host);
        if self.previous.top_level_block_at(old_host.start) != Some((outer_kind, map(&outer))) {
            return None;
        }
        if old_host.end > self.previous.coverage {
            return None;
        }
        let declined = &self.previous.code.declined;
        if declined
            .binary_search_by_key(&old_host.start, |r| r.start)
            .is_ok_and(|i| declined[i] == old_host)
        {
            return Some(PreviousSelection::Declined);
        }
        let codes = self.previous.code_overlays();
        let index = codes
            .binary_search_by_key(&old_host.start, |code| code.0.host.start)
            .ok()?;
        let code = &codes[index].0;
        (code.kind == kind
            && code.host == old_host
            && ranges.iter().map(map).eq(code.ranges.iter().cloned()))
        .then_some(PreviousSelection::Mounted(code))
    }
}

fn units(source: &MarkdownSyntaxSource) -> Cow<'_, [u16]> {
    match source {
        MarkdownSyntaxSource::Raw(units) => Cow::Borrowed(units.as_slice()),
        MarkdownSyntaxSource::Stored(text) => Cow::Owned(text.to_units()),
    }
}

/// A published code overlay. Positions count UTF-16 units, with one LF per
/// stored break. This does not grant edit access to the mounted parser.
#[derive(Clone, Debug)]
pub struct MarkdownUnitCode(Arc<CodeOverlay>);

impl MarkdownUnitCode {
    /// The outer `FencedCode` or `CodeBlock` node kind.
    pub fn host_kind(&self) -> MarkdownNodeKind {
        self.0.kind
    }

    /// The full outer code block, including any fence markers.
    pub fn host_range(&self) -> Range<usize> {
        self.0.host.clone()
    }

    /// The exact `CodeText` ranges in document order. Gaps are not parsed.
    pub fn included_ranges(&self) -> &[Range<usize>] {
        &self.0.ranges
    }

    /// The configured tree. Its origin is the first included range's start.
    /// Node ranges retain gaps between the selected ranges.
    pub fn tree(&self) -> &SyntaxTree {
        &self.0.tree
    }

    /// The mounted root and its descendants in document coordinates.
    pub fn root_in_source(&self) -> SyntaxNode<'_> {
        self.tree()
            .root_at(self.0.ranges[0].start)
            .expect("overlay ranges fit the source")
    }

    pub(crate) fn data_facet(&self) -> Option<&LanguageFacet> {
        self.tree().root().node_type()?.data_facet()
    }

    pub(in crate::language) fn stylesheet_variables(&self) -> Option<&OnceLock<Options>> {
        match &self.0.completion {
            CodeCompletion::Stylesheet(cache) => Some(cache),
            _ => None,
        }
    }

    pub(in crate::language) fn xml_root_before(&self, position: usize) -> Option<SyntaxNode<'_>> {
        let index = self.0.ranges.partition_point(|range| range.end < position);
        let range = self.0.ranges.get(index)?;
        // Language data enters both sides of a fenced segment's start.
        // The schema source resolves inner syntax on the preceding side only.
        (matches!(self.0.completion, CodeCompletion::Xml) && range.start < position)
            .then(|| self.root_in_source())
    }

    pub(in crate::language) fn local_scopes(&self) -> Option<&LocalScopes> {
        match &self.0.completion {
            CodeCompletion::Javascript { scopes, .. } => Some(scopes),
            _ => None,
        }
    }

    pub(in crate::language) fn python_scopes(&self) -> Option<&PythonScopes> {
        match &self.0.completion {
            CodeCompletion::Python(scopes) => Some(scopes),
            _ => None,
        }
    }

    pub(super) fn data_at(
        &self,
        state: &StateContext<'_>,
        position: usize,
        side: Option<Assoc>,
        numeric_side: f64,
    ) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
        let Some(facet) = self.data_facet() else {
            return Ok(Vec::new());
        };
        let mut data = facet.read_utf16(state)?;
        let root = self.root_in_source();
        // The pin resolves top.resolve(pos - top.from, side) against host
        // ranges, even when the rebased position precedes the mounted root.
        if root.language_id() == Some(NativeLanguage::Wast.into()) {
            let at = position - root.range().start;
            return wast_sublanguage_data_utf16(root, state, data, || {
                resolve_metadata_node(root, at, side, numeric_side).syntax_in_source()
            });
        }
        if matches!(
            self.0.completion,
            CodeCompletion::Javascript { jsx: true, .. }
        ) {
            let at = position - self.included_ranges()[0].start;
            if resolve_metadata_node(root, at, side, numeric_side)
                .syntax()
                .name()
                .starts_with("JSX")
            {
                data.insert(0, jsx_data_utf16());
            }
        }
        Ok(data)
    }

    pub(super) fn contains(&self, position: usize, side: Option<Assoc>) -> bool {
        if self.0.kind == MarkdownNodeKind::FencedCode
            && (position < self.0.host.start
                || (position == self.0.host.start && side != Some(Assoc::After)))
        {
            return false;
        }
        self.contains_ranges(position, side)
    }

    pub(super) fn contains_ranges(&self, position: usize, side: Option<Assoc>) -> bool {
        if self.0.kind != MarkdownNodeKind::FencedCode {
            return disjoint_contains(&self.0.ranges, position, side);
        }
        // EnterBracketed accepts both sides and neutral CodeText edges
        // after the side-sensitive walk enters the outer FencedCode.
        let index = self.0.ranges.partition_point(|range| range.end < position);
        self.0
            .ranges
            .get(index)
            .is_some_and(|range| range.start <= position)
    }
}

fn resolve_metadata_node(
    root: SyntaxNode<'_>,
    at: usize,
    side: Option<Assoc>,
    numeric_side: f64,
) -> UnitNode<'_> {
    let root = UnitNode::unmounted(root);
    if matches!(numeric_side, -1.0 | 0.0 | 1.0) {
        root.resolve_children(at, side)
    } else {
        root.resolve_numeric_root(at, numeric_side)
    }
}

/// A configured JSON overlay on one Markdown code block. Positions count
/// UTF-16 units, with one LF per stored break.
#[derive(Clone, Debug)]
pub struct MarkdownUnitJson(MarkdownUnitCode);

impl MarkdownUnitJson {
    /// The full outer code block, including any fence markers.
    pub fn host_range(&self) -> Range<usize> {
        self.0.host_range()
    }

    /// The selected `CodeText` ranges in document order. Gaps are not parsed.
    pub fn included_ranges(&self) -> &[Range<usize>] {
        self.0.included_ranges()
    }

    /// The configured tree. Its origin is the first included range's start.
    pub fn tree(&self) -> &SyntaxTree {
        self.0.tree()
    }

    /// The JSON root and its descendants in document coordinates.
    pub fn root_in_source(&self) -> SyntaxNode<'_> {
        self.0.root_in_source()
    }
}
