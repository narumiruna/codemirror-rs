//! Native `yamlFrontmatter` wrapping based on `@codemirror/lang-yaml` 6.1.3.
//! See `docs/licenses/codemirror-lang-yaml.txt`.
//!
//! The wrapper mounts a native body parser and can forward native extensions.
//! Its outer syntax tree is available separately from the mounted YAML and body.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use crate::{
    Assoc, Change, ChangeSet, EditError, RangeSet, Text,
    language::{
        BidiIsolateOptions, HighlightSpan, IndentOptions, StreamSettings,
        bidi::IsolateRanges,
        lezer::{ParseError, ReuseStats, SyntaxTree},
        line_projection::EditorOffsets,
        wast::WastLinePolicy,
    },
    language_data::{
        CppLanguage, GoLanguage, JavaLanguage, JsonLanguage, LezerLanguage, NativeLanguage,
        NativeSyntax, RustLanguage, SupportedDocument, SyntaxUpdateError, WastLanguage,
        XmlLanguage, YamlLanguage, cpp_language, go_language, java_language, json_language,
        lezer_language, rust_language, wast_language, xml_language, yaml_language,
    },
    view::{MarkDecoration, Viewport},
};

use super::YamlFrontmatter;

mod selection;
mod state;
mod tree;
pub mod utf16;
mod viewport;
pub use viewport::FrontmatterViewport;

pub use selection::select_yaml_frontmatter_parent_syntax;

/// Parse optional YAML front matter and mount the selected parser in the body.
#[derive(Clone, Eq, PartialEq)]
pub struct YamlFrontmatterLanguage {
    content: ContentParser,
}

#[derive(Clone, Eq, PartialEq)]
enum ContentParser {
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

impl ContentParser {
    fn has_typed_data(&self) -> bool {
        match self {
            Self::Native(language) => {
                language.is_stylesheet()
                    || matches!(
                        language,
                        NativeLanguage::Cpp
                            | NativeLanguage::Go
                            | NativeLanguage::LezerGrammar
                            | NativeLanguage::Rust
                            | NativeLanguage::Xml
                    )
            }
            _ => true,
        }
    }

    fn parse(
        &self,
        text: &Text,
        start: usize,
        line_policy: WastLinePolicy,
    ) -> Result<SupportedDocument, SyntaxUpdateError> {
        let body_lone_cr_breaks = line_policy.lone_cr_breaks();
        let body = text.slice_owned(start..text.len()).unwrap();
        let settings = StreamSettings::default();
        match self {
            Self::Native(NativeLanguage::Cpp) => {
                cpp_language().parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Native(NativeLanguage::Go) => {
                go_language().parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Native(NativeLanguage::Java) => {
                java_language().parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Native(NativeLanguage::LezerGrammar) => {
                lezer_language().parse_for_editor_with_policy(body, settings, line_policy)
            }
            Self::Native(NativeLanguage::Rust) => {
                rust_language().parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Native(NativeLanguage::Json) => {
                json_language().parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Native(NativeLanguage::Xml) => {
                xml_language().parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Native(NativeLanguage::Wast) => {
                wast_language().parse_for_editor_with_policy(body, settings, line_policy)
            }
            Self::Native(NativeLanguage::Yaml) => {
                yaml_language().parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Native(language) if language.is_stylesheet() => {
                return Ok(SupportedDocument::parse_stylesheet_for_editor(
                    *language,
                    body,
                    settings,
                    body_lone_cr_breaks,
                ));
            }
            Self::Native(language @ (NativeLanguage::Asn1 | NativeLanguage::Legacy(_))) => {
                return language
                    .support()
                    .parse_with_stream_line_policy(body, settings, body_lone_cr_breaks)
                    .map_err(SyntaxUpdateError::Tokenize);
            }
            Self::Native(language) => {
                return language
                    .support()
                    .parse(body)
                    .map_err(SyntaxUpdateError::Tokenize);
            }
            Self::Cpp(language) => {
                language.parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Go(language) => {
                language.parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Java(language) => {
                language.parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Json(language) => {
                language.parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Lezer(language) => {
                language.parse_for_editor_with_policy(body, settings, line_policy)
            }
            Self::Rust(language) => {
                language.parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Wast(language) => {
                language.parse_for_editor_with_policy(body, settings, line_policy)
            }
            Self::Xml(language) => {
                language.parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
            Self::Yaml(language) => {
                language.parse_for_editor_with_lines(body, settings, body_lone_cr_breaks)
            }
        }
        .map_err(|error| SyntaxUpdateError::StrictSyntax(error.map_offset(|at| start + at)))
    }
}

impl YamlFrontmatterLanguage {
    pub const fn new(content: NativeLanguage) -> Self {
        Self {
            content: ContentParser::Native(content),
        }
    }

    /// Wrap a configured C or C++ body, retaining strictness and node properties.
    pub fn with_cpp(content: CppLanguage) -> Self {
        Self {
            content: ContentParser::Cpp(content),
        }
    }

    /// Wrap a configured Go body, retaining strictness and node properties.
    pub fn with_go(content: GoLanguage) -> Self {
        Self {
            content: ContentParser::Go(content),
        }
    }

    /// Wrap a configured Java body, retaining its top rule, strictness and node properties.
    pub fn with_java(content: JavaLanguage) -> Self {
        Self {
            content: ContentParser::Java(content),
        }
    }

    /// Wrap a JSON parser without discarding its strictness or node properties.
    pub fn with_json(content: JsonLanguage) -> Self {
        Self {
            content: ContentParser::Json(content),
        }
    }

    /// Wrap a Lezer grammar parser without discarding its strictness or node properties.
    pub fn with_lezer(content: LezerLanguage) -> Self {
        Self {
            content: ContentParser::Lezer(content),
        }
    }

    /// Wrap a configured Rust body without discarding strictness or node properties.
    pub fn with_rust(content: RustLanguage) -> Self {
        Self {
            content: ContentParser::Rust(content),
        }
    }

    /// Wrap a WAST parser without discarding its strictness or node properties.
    pub fn with_wast(content: WastLanguage) -> Self {
        Self {
            content: ContentParser::Wast(content),
        }
    }

    /// Wrap an XML parser without discarding its strictness or node properties.
    pub fn with_xml(content: XmlLanguage) -> Self {
        Self {
            content: ContentParser::Xml(content),
        }
    }

    /// Use the supplied YAML parser for the body, including strictness and
    /// configured root data and isolation rows. The front matter still uses
    /// the stock permissive parser and its data facet.
    pub fn with_yaml(content: YamlLanguage) -> Self {
        Self {
            content: ContentParser::Yaml(content),
        }
    }

    /// Parse the content even if the body is empty. Without front matter,
    /// the content parser receives the entire document.
    ///
    /// # Errors
    ///
    /// Return a tokenization error or strict parse error from the body parser.
    /// A strict parse error uses the original document's byte offset.
    pub fn parse(&self, text: Text) -> Result<YamlFrontmatterDocument, SyntaxUpdateError> {
        self.parse_with_editor_lines(text, WastLinePolicy::Default)
    }

    fn parse_with_editor_lines(
        &self,
        text: Text,
        line_policy: WastLinePolicy,
    ) -> Result<YamlFrontmatterDocument, SyntaxUpdateError> {
        self.parse_to(text, line_policy, None)
    }

    fn parse_to(
        &self,
        text: Text,
        line_policy: WastLinePolicy,
        cutoff: Option<usize>,
    ) -> Result<YamlFrontmatterDocument, SyntaxUpdateError> {
        let pending =
            cutoff.and_then(|at| viewport::initial(&self.content, &text, line_policy, at));
        let (frontmatter, body_start, body) = if let Some(pending) = &pending {
            (
                pending.stage.header.clone(),
                pending.stage.body_start(),
                pending.stage.body.clone(),
            )
        } else {
            let front =
                YamlFrontmatter::parse_with_prefix(&text, None, line_policy.lone_cr_breaks())
                    .map(Arc::new);
            let start = front.as_ref().map_or(0, |f| f.body.start);
            (
                front,
                start,
                Arc::new(self.content.parse(&text, start, line_policy)?),
            )
        };
        Ok(YamlFrontmatterDocument {
            text,
            frontmatter,
            body_start,
            body,
            pending,
            content: self.content.clone(),
            line_policy,
            editor_offsets: OnceLock::new(),
            isolate_ranges: OnceLock::new(),
            wrapper: OnceLock::new(),
        })
    }
}

/// A document with an optional YAML mount and a required content mount.
/// The wrapper's positions are UTF-8 byte offsets in the original source.
/// The content parser's tree has positions relative to the start of the body.
pub struct YamlFrontmatterDocument {
    text: Text,
    frontmatter: Option<Arc<YamlFrontmatter>>,
    body_start: usize,
    body: Arc<SupportedDocument>,
    pending: Option<viewport::Pending>,
    content: ContentParser,
    line_policy: WastLinePolicy,
    editor_offsets: OnceLock<EditorOffsets>,
    isolate_ranges: OnceLock<IsolateRanges>,
    wrapper: OnceLock<Result<SyntaxTree, ParseError>>,
}

struct MountUpdate {
    text: Text,
    frontmatter: Option<Arc<YamlFrontmatter>>,
    body_start: usize,
    local_changes: Option<ChangeSet>,
    remount_body: bool,
}

fn body_error(error: SyntaxUpdateError, start: usize) -> SyntaxUpdateError {
    match error {
        SyntaxUpdateError::StrictSyntax(error) => {
            SyntaxUpdateError::StrictSyntax(error.map_offset(|at| start + at))
        }
        _ => error,
    }
}

impl YamlFrontmatterDocument {
    /// Apply edits in original byte coordinates. Redetect the delimiters.
    /// Reuse each mount when its previous start maps to the new start and
    /// the parser can use the unchanged text. An error leaves both mounts intact.
    pub fn apply_changes(&mut self, changes: &ChangeSet) -> Result<(), SyntaxUpdateError> {
        if changes.is_empty() {
            return Ok(());
        }
        let update = self.prepare_update(changes)?;
        if self.pending.is_some() {
            self.body = Arc::new(self.content.parse(
                &update.text,
                update.body_start,
                self.line_policy,
            )?);
        } else if !update.remount_body
            && let (Some(local), Some(body)) = (&update.local_changes, Arc::get_mut(&mut self.body))
        {
            body.apply_changes(local)
                .map_err(|error| body_error(error, update.body_start))?;
        } else {
            self.body = self.updated_body(&update)?;
        }
        debug_assert_eq!(
            Some(self.body.text().as_str()),
            update.text.slice(update.body_start..update.text.len())
        );
        self.pending = None;
        self.editor_offsets.take();
        self.isolate_ranges.take();
        self.wrapper.take();
        self.text = update.text;
        self.frontmatter = update.frontmatter;
        self.body_start = update.body_start;
        Ok(())
    }

    fn reparse(&self, changes: &ChangeSet) -> Result<Self, SyntaxUpdateError> {
        let update = self.prepare_update(changes)?;
        let body = self.updated_body(&update)?;
        debug_assert_eq!(
            Some(body.text().as_str()),
            update.text.slice(update.body_start..update.text.len())
        );
        Ok(Self {
            text: update.text,
            frontmatter: update.frontmatter,
            body_start: update.body_start,
            body,
            pending: None,
            content: self.content.clone(),
            line_policy: self.line_policy,
            editor_offsets: OnceLock::new(),
            isolate_ranges: OnceLock::new(),
            wrapper: OnceLock::new(),
        })
    }

    fn prepare_update(&self, changes: &ChangeSet) -> Result<MountUpdate, SyntaxUpdateError> {
        let mut text = self.text.clone();
        changes.apply_to(&mut text)?;
        let previous = self
            .frontmatter
            .as_deref()
            .zip(changes.changes().next().map(|(range, _)| range.start));
        let frontmatter =
            YamlFrontmatter::parse_with_prefix(&text, previous, self.line_policy.lone_cr_breaks())
                .map(Arc::new);
        let body_start = frontmatter.as_ref().map_or(0, |front| front.body.start);
        let local_changes = if changes.map_pos(self.body_start, Assoc::Before) == body_start
            && !changes
                .changes()
                .any(|(range, _)| range.start < self.body_start && self.body_start < range.end)
        {
            let local = changes
                .text_changes()
                .filter(|(range, _)| range.start >= self.body_start)
                .map(|(range, insert)| {
                    Change::from_text(
                        range.start - self.body_start..range.end - self.body_start,
                        insert.clone(),
                    )
                });
            Some(ChangeSet::new(local.collect())?)
        } else {
            None
        };
        // Even unchanged content starts a new inner parse if the open
        // fragment cut excludes the outer Body node. Its interior fragments
        // can still move into that parse at body-relative positions.
        let remount_body = local_changes.as_ref().is_some_and(ChangeSet::is_empty)
            && matches!(self.body.syntax(), NativeSyntax::LezerGrammar(_))
            && changes.changes().last().is_some_and(|(last, _)| {
                let input = self.line_policy.input(&self.text);
                let distance =
                    input.normalized_byte(last.end)..input.normalized_byte(self.body_start);
                input.text[distance].encode_utf16().take(25).count() < 25
                    || input.text.encode_utf16().take(4097).count() <= 4096
            });
        Ok(MountUpdate {
            text,
            frontmatter,
            body_start,
            local_changes,
            remount_body,
        })
    }

    fn updated_body(
        &self,
        update: &MountUpdate,
    ) -> Result<Arc<SupportedDocument>, SyntaxUpdateError> {
        match &update.local_changes {
            Some(local) if update.remount_body => self
                .body
                .remount_lezer(local)
                .map(Arc::new)
                .map_err(|error| body_error(error, update.body_start)),
            Some(local) if local.is_empty() => Ok(Arc::clone(&self.body)),
            Some(local) => self
                .body
                .reparse(local)
                .map(Arc::new)
                .map_err(|error| body_error(error, update.body_start)),
            None => self
                .content
                .parse(&update.text, update.body_start, self.line_policy)
                .map(Arc::new),
        }
    }

    /// Plan syntax isolation marks for the optional YAML header and a YAML or
    /// JSON body, including configured isolation directions. The viewport and
    /// the result use original document byte offsets. Other body parsers are
    /// not queried. The host installs and draws marks.
    /// An invalid viewport returns [`EditError::InvalidRange`].
    pub fn bidi_isolate_marks(
        &self,
        viewport: &Viewport,
        options: BidiIsolateOptions,
    ) -> Result<Arc<RangeSet<MarkDecoration>>, EditError> {
        let ranges = self.isolate_ranges.get_or_init(|| {
            let mut nodes = self
                .frontmatter()
                .map_or_else(Vec::new, |header| header.yaml().isolate_nodes());
            let origin = self.body_start;
            let translate = |(range, direction): (Range<usize>, _)| {
                (origin + range.start..origin + range.end, direction)
            };
            match self.body() {
                NativeSyntax::Json(json) => nodes.extend(json.isolate_nodes().map(translate)),
                NativeSyntax::Yaml(yaml) => {
                    nodes.extend(yaml.isolate_nodes().into_iter().map(translate));
                }
                _ => (),
            }
            IsolateRanges::new(nodes.into_iter())
        });
        let lines = if self.line_policy.lone_cr_breaks() {
            if let Some(header) = self.frontmatter() {
                header.yaml().syntax_lines()
            } else {
                self.body().syntax_lines().unwrap_or(&self.text)
            }
        } else {
            &self.text
        };
        ranges.marks(&self.text, lines, viewport, options)
    }

    /// Checkpoint reuse in the content mount, with its original body-relative bytes.
    pub fn body_reuse_stats(&self) -> ReuseStats {
        self.body.reuse_stats()
    }
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Read the outer `Document`, `Frontmatter`, and `Body` syntax, including
    /// wrapper errors. Ranges use original bytes. With explicit LF on raw
    /// text, syntax can end a delimiter inside CRLF while the native mount
    /// keeps the pair intact. Structured text honors its recorded breaks.
    /// A tracked state snapshot builds this tree before publication. For a
    /// standalone document, this query builds and caches the tree on demand.
    pub fn wrapper_tree(&self) -> Result<&SyntaxTree, ParseError> {
        if let Some(outer) = self.pending.as_ref().and_then(|p| p.stage.outer.as_deref()) {
            return Ok(outer);
        }
        self.wrapper
            .get_or_init(|| {
                tree::parse(
                    &self.text,
                    self.line_policy == WastLinePolicy::ExplicitLf,
                    None,
                )
            })
            .as_ref()
            .map_err(|&error| error)
    }

    /// The delimiters and parsed YAML, with absolute source ranges.
    pub fn frontmatter(&self) -> Option<&YamlFrontmatter> {
        self.frontmatter.as_deref()
    }

    /// The absolute source range of the native content mount. With explicit
    /// LF on raw text, it can start one byte after the outer `Body` node.
    pub fn body_range(&self) -> Range<usize> {
        let end = match (self.pending.as_ref(), self.body()) {
            (Some(_), NativeSyntax::LezerGrammar(body)) => {
                self.body_start + body.root().range().end
            }
            _ => self.text.len(),
        };
        self.body_start..end
    }

    /// Prefix coverage in document bytes. The last token can end past this boundary.
    pub fn parsed_to(&self) -> usize {
        self.pending
            .as_ref()
            .map_or(self.text.len(), |p| p.stage.through)
    }

    /// The body syntax. Add `body_range().start` to map its positions to the source.
    pub fn body(&self) -> &NativeSyntax {
        self.body.syntax()
    }

    /// Get the delimiter, YAML, and body highlights in source order, clipped to
    /// the requested range. Return `None` for an invalid UTF-8 byte range.
    pub fn highlights(
        &self,
        range: Range<usize>,
    ) -> Option<impl Iterator<Item = HighlightSpan<'_>>> {
        if !self.text.is_valid_range(range.clone()) {
            return None;
        }
        let front = match &self.frontmatter {
            Some(frontmatter) => Some(frontmatter.highlights(range.clone())?),
            None => None,
        };
        let offset = self.body_start;
        let from = range.start.max(offset);
        let to = range.end.min(self.body_range().end);
        let body = if from < to {
            let local = from - offset..to - offset;
            Some(self.body.highlights(local)?)
        } else {
            None
        };
        Some(
            front
                .into_iter()
                .flatten()
                .chain(body.into_iter().flatten().map(move |span| HighlightSpan {
                    range: span.range.start + offset..span.range.end + offset,
                    tags: span.tags,
                })),
        )
    }

    /// Query YAML or body indentation at an original byte position. The
    /// wrapper supplies column zero on its delimiter lines and projection gaps.
    /// Overrides use host byte offsets, including in the body parser.
    pub fn indentation(
        &self,
        position: usize,
        settings: StreamSettings,
        options: IndentOptions<'_>,
    ) -> Option<usize> {
        if !self.text.is_char_boundary(position) || self.text.splits_raw_crlf(position) {
            return None;
        }
        if let Some(frontmatter) = &self.frontmatter {
            let yaml = frontmatter.yaml();
            let range = yaml.root().range();
            if range.start < position && position < range.end
                || position == range.end && yaml.flow_at(position).is_some()
            {
                return yaml.indentation(position, settings, options);
            }
            if position <= self.body_start {
                return Some(0);
            }
        }
        if position < self.body_start || self.pending.is_some() && position > self.body_range().end
        {
            return Some(0);
        }
        if let NativeSyntax::Yaml(body) = self.body()
            && (position == self.body_start
                || position == self.text.len()
                    && body.flow_at(position - self.body_start).is_none())
        {
            // The wrapper supplies the indent outside the mount, except when
            // an unfinished flow node extends to the end of the document.
            return Some(0);
        }
        let indentation = |at| options.override_indentation?(self.body_start + at);
        self.body().indentation(
            position - self.body_start,
            settings,
            IndentOptions {
                override_indentation: Some(&indentation),
                simulate_break: options
                    .simulate_break
                    .and_then(|at| at.checked_sub(self.body_start)),
                ..options
            },
        )
    }

    /// Get a fold from the parser for the supplied logical line. The delimiters
    /// have no fold of their own.
    pub fn foldable(&self, line_start: usize, line_end: usize) -> Option<Range<usize>> {
        if !self.text.is_valid_range(line_start..line_end) {
            return None;
        }
        let offset = self.body_start;
        if line_start >= offset {
            let end = self.body_range().end;
            if line_start >= end {
                return None;
            }
            let range = self
                .body()
                .foldable(line_start - offset, line_end.min(end) - offset)?;
            return Some(range.start + offset..range.end + offset);
        }
        let yaml = self.frontmatter.as_ref()?.yaml();
        let range = yaml.root().range();
        if line_start < range.start || line_end > range.end {
            return None;
        }
        yaml.foldable(line_start, line_end)
    }
}
