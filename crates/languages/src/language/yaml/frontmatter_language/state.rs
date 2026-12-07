use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, EditorState, Extension, Facet, LINE_SEPARATOR, Precedence,
    StateContext, StateField, StateFieldOptions, StateFieldReader,
    autocomplete::brackets::close_bracket_syntax_provider,
    language::{
        IndentContext, IndentDecision, LanguageData, fold::syntax_fold_fallback,
        indent_service::syntax_indent_fallback, language_data_provider, lezer::LrSyntaxNode,
        line_projection::EditorOffsets, wast::WastLinePolicy,
    },
    language_data::{LrDataFacet, NativeLanguage, NativeSyntax, SyntaxUpdateError},
};

use super::{ContentParser, YamlFrontmatterDocument, YamlFrontmatterLanguage};

type WrapperField = StateFieldReader<Option<YamlFrontmatterDocument>>;
static WRAPPER_FIELD: LazyLock<Facet<WrapperField, Option<WrapperField>>> =
    LazyLock::new(|| Facet::new(|fields: &[&WrapperField]| fields.first().map(|field| **field)));

fn snapshot(
    result: Result<YamlFrontmatterDocument, SyntaxUpdateError>,
) -> Result<Arc<Option<YamlFrontmatterDocument>>, ConfigurationError> {
    match result {
        Ok(document) => {
            // Selection reads the same published wrapper and mounted trees.
            let _ = document.wrapper_tree();
            Ok(Arc::new(Some(document)))
        }
        Err(SyntaxUpdateError::StrictSyntax(error)) => Err(ConfigurationError::StrictSyntax(error)),
        Err(_) => Ok(Arc::new(None)),
    }
}

fn line_policy(state: &StateContext<'_>) -> Result<WastLinePolicy, ConfigurationError> {
    Ok(WastLinePolicy::for_editor(
        state.facet(&LINE_SEPARATOR)?.as_deref(),
    ))
}

impl YamlFrontmatterLanguage {
    /// Track this wrapper in an editor state. Install the result with
    /// [`StateField::extension`]. Use [`Extension::default`] for no extra support.
    ///
    /// The supplied extensions are installed unchanged in the editor's
    /// configuration, not scoped to the body. Pass support extensions only,
    /// not a separate positional provider for the body parser. If bracket
    /// matching is installed, it uses the XML body's syntax and configured
    /// handles, with match ranges in original document bytes. To install
    /// stock stylesheet completions, pass
    /// [`NativeLanguage::stylesheet_support_extension`] as `support`.
    ///
    /// The field updates the wrapper and mounts on accepted text edits. For a
    /// permissive Lezer attachment it stages the wrapper and its mounts at the
    /// initial 3,000-unit cutoff. A token can end after that cutoff. The view's
    /// `FrontmatterViewport` advances coverage on idle.
    /// With an explicit separator, the header parser, folds, and indentation
    /// keep lone CR as line content. Header delimiter detection is unchanged.
    /// C++, Go, Java, JSON, Lezer grammar, Rust, WAST, XML, YAML, stylesheet,
    /// and stream bodies also keep lone CR as content. An explicit LF keeps CR before LF
    /// in outer wrapper syntax and WAST body syntax without changing native
    /// editor line bounds.
    /// The field retains unchanged snapshots and reuses validated checkpoints
    /// when available. Changing only the outer syntax policy keeps the mounts.
    /// A strict body parse error rejects state creation or the transaction.
    /// A tokenization error leaves the snapshot and its language data absent
    /// until a later edit parses.
    pub fn state_field(&self, support: Extension) -> StateField<Option<YamlFrontmatterDocument>> {
        let initial = self.clone();
        let language = self.clone();
        let staged = matches!(
            self.content,
            ContentParser::Lezer(_) | ContentParser::Native(NativeLanguage::LezerGrammar)
        );
        let quote_syntax = matches!(
            self.content,
            ContentParser::Rust(_)
                | ContentParser::Json(_)
                | ContentParser::Lezer(_)
                | ContentParser::Native(
                    NativeLanguage::Rust | NativeLanguage::Json | NativeLanguage::LezerGrammar
                )
        );
        StateField::define_shared(
            move |state| {
                let policy = line_policy(state)?;
                let cutoff = staged.then(|| super::viewport::initial_cutoff(state.text(), policy));
                let parsed = initial.parse_to(state.text().clone(), policy, cutoff);
                if state.is_reconfiguration_preview()
                    && matches!(parsed, Err(SyntaxUpdateError::StrictSyntax(_)))
                {
                    // A transaction can repair the body while it installs strict mode.
                    return Ok(Arc::new(None));
                }
                snapshot(parsed)
            },
            move |document, update| {
                let changes = update.transaction().changes();
                let state = update.state();
                let policy = line_policy(state)?;
                if let Some(old) = document.as_ref() {
                    if old.line_policy == policy {
                        if changes.is_empty() {
                            if let Some(next) = old.adopt(update.transaction().effects()) {
                                return snapshot(Ok(next));
                            }
                            return Ok(Arc::clone(document));
                        }
                        if old.pending.is_some() {
                            let at = changes.map_pos(old.parsed_to(), Assoc::Before);
                            return snapshot(language.parse_to(
                                state.text().clone(),
                                policy,
                                Some(at),
                            ));
                        }
                        if let result @ (Ok(_) | Err(SyntaxUpdateError::StrictSyntax(_))) =
                            old.reparse(changes)
                        {
                            return snapshot(result);
                        }
                    } else if changes.is_empty()
                        && old.line_policy.lone_cr_breaks() == policy.lone_cr_breaks()
                        && !matches!(
                            language.content,
                            ContentParser::Lezer(_)
                                | ContentParser::Wast(_)
                                | ContentParser::Native(
                                    NativeLanguage::LezerGrammar | NativeLanguage::Wast
                                )
                        )
                    {
                        return snapshot(Ok(YamlFrontmatterDocument {
                            text: old.text.clone(),
                            frontmatter: old.frontmatter.clone(),
                            body_start: old.body_start,
                            body: old.body.clone(),
                            pending: None,
                            content: old.content.clone(),
                            line_policy: policy,
                            editor_offsets: Default::default(),
                            isolate_ranges: Default::default(),
                            wrapper: Default::default(),
                        }));
                    }
                } else if changes.is_empty() && matches!(language.content, ContentParser::Native(_))
                {
                    return Ok(Arc::clone(document));
                }
                let cutoff = staged.then(|| super::viewport::initial_cutoff(state.text(), policy));
                snapshot(language.parse_to(state.text().clone(), policy, cutoff))
            },
            StateFieldOptions::<Option<YamlFrontmatterDocument>>::default().provide(move |field| {
                let quote_syntax = if quote_syntax {
                    close_bracket_syntax_provider(move |state, visit| {
                        let snapshot = state
                            .context()
                            .field(&field)
                            .expect("typed front matter field");
                        if let Some(doc) = snapshot.as_deref().and_then(Option::as_ref) {
                            match doc.body() {
                                NativeSyntax::Rust(body) => {
                                    visit(&body.quote_syntax_in(doc.body_start))
                                }
                                NativeSyntax::Json(body) => {
                                    visit(&body.quote_syntax_in(doc.body_start))
                                }
                                NativeSyntax::LezerGrammar(body) => {
                                    visit(&body.quote_syntax_in(doc.body_start))
                                }
                                _ => (),
                            }
                        }
                    })
                    .with_precedence(Precedence::Low)
                } else {
                    Extension::default()
                };
                Extension::group([
                    WRAPPER_FIELD.of(field),
                    if staged {
                        crate::view::viewport_worker(super::viewport::bind)
                    } else {
                        Extension::default()
                    },
                    crate::language::stock_brackets::yaml_frontmatter_bracket_provider(),
                    quote_syntax,
                    language_data_provider(move |state, position, side| {
                        state
                            .context()
                            .field(&field)
                            .expect("typed front matter field")
                            .as_deref()
                            .and_then(Option::as_ref)
                            .map_or_else(Vec::new, |document| {
                                document.data_at(state, position, side)
                            })
                    }),
                    support,
                    syntax_fold_fallback(move |state, start, end| {
                        let snapshot = state
                            .context()
                            .field(&field)
                            .expect("typed front matter field")?;
                        snapshot
                            .as_ref()
                            .as_ref()?
                            .foldable_in_state(state, start..end)
                    }),
                    syntax_indent_fallback(move |state, context| {
                        let document = state
                            .context()
                            .field(&field)
                            .expect("typed front matter field");
                        let Some(document) = document.as_deref().and_then(Option::as_ref) else {
                            return IndentDecision::Defer;
                        };
                        document
                            .indentation_in_state(state, context)
                            .map_or(IndentDecision::Inherit, IndentDecision::Column)
                    }),
                ])
            }),
        )
    }
}

impl YamlFrontmatterDocument {
    pub(crate) fn state_snapshot(state: &EditorState) -> Option<Arc<Option<Self>>> {
        let context = state.context();
        let field = *context
            .facet(&WRAPPER_FIELD)
            .expect("typed front matter facet");
        context.field(&field?).expect("typed front matter field")
    }

    fn unverified_mapped_body(&self) -> bool {
        matches!(
            self.body(),
            NativeSyntax::Cpp(_) | NativeSyntax::Go(_) | NativeSyntax::Java(_)
        ) && self.body().lr_editor_root().is_none()
    }

    fn foldable_in_state(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        if line.start >= self.body_start
            && !self.unverified_mapped_body()
            && (!matches!(
                self.content,
                ContentParser::Native(_) | ContentParser::Yaml(_)
            ) || self.body().has_configured_folds())
        {
            return self
                .body()
                .foldable_in_scope(state, self.body_range(), line);
        }
        self.foldable(line.start, line.end)
    }

    fn indentation_in_state(
        &self,
        state: &EditorState,
        context: &IndentContext<'_>,
    ) -> Option<usize> {
        let position = context.position();
        let settings = context.settings();
        let options = context.options();
        if (!matches!(
            self.content,
            ContentParser::Native(_) | ContentParser::Yaml(_)
        ) || matches!(
            self.body(),
            NativeSyntax::Json(_)
                | NativeSyntax::LezerGrammar(_)
                | NativeSyntax::Rust(_)
                | NativeSyntax::Xml(_)
        ) || matches!(self.body(), NativeSyntax::Yaml(doc) if doc.has_configured_indent()))
            && (position > self.body_start || self.frontmatter.is_none())
            && !self.unverified_mapped_body()
        {
            let source = if self.line_policy.lone_cr_breaks() {
                self.frontmatter.as_ref().map_or_else(
                    || self.body().projected_lines().unwrap_or(&self.text),
                    |frontmatter| frontmatter.yaml().syntax_lines(),
                )
            } else {
                &self.text
            };
            if source.splits_raw_crlf(position) {
                return None;
            }
            let lines = IndentContext::new(source, position, settings, options)?;
            return match self.body() {
                NativeSyntax::Wast(wast) => {
                    wast.indentation_in_body(self.body_start, state, &lines)
                }
                syntax => syntax.lr_indentation_in_body(self.body_start, state, &lines),
            };
        }
        self.indentation(position, settings, options)
    }

    pub(in crate::language) fn bracket_node(
        &self,
        at: usize,
        side: Assoc,
    ) -> Option<LrSyntaxNode<'_>> {
        if let Some(front) = self.frontmatter.as_ref()
            && enters(front.yaml().root().range(), at, side)
        {
            return front.yaml().bracket_node(at, side);
        }
        if !enters(self.body_range(), at, side)
            || !self.text.is_char_boundary(at)
            || self.text.splits_raw_crlf(at)
        {
            return None;
        }
        let local = at - self.body_start;
        let node = match self.body() {
            NativeSyntax::Yaml(yaml) => yaml.bracket_node(local, side)?,
            NativeSyntax::Xml(xml) => LrSyntaxNode::xml(xml.bracket_node(local, side)?),
            NativeSyntax::Json(json) => LrSyntaxNode::json(json.node_at(local, Some(side))?),
            NativeSyntax::LezerGrammar(body) => {
                LrSyntaxNode::lezer(body.resolve_at(local, Some(side)))
            }
            NativeSyntax::Rust(rust) => LrSyntaxNode::rust(rust.bracket_node(local, side)?),
            syntax @ (NativeSyntax::Cpp(_) | NativeSyntax::Go(_) | NativeSyntax::Java(_)) => {
                let root = syntax.lr_editor_root()?;
                match side {
                    Assoc::Before => root.resolve_before(local),
                    Assoc::After => root.resolve_at(local, true),
                }
            }
            _ => return None,
        };
        Some(node.with_origin(self.body_start))
    }

    fn yaml_facets(&self) -> impl Iterator<Item = (Range<usize>, &LrDataFacet)> {
        let front = self.frontmatter().map(|front| {
            let yaml = front.yaml();
            (yaml.root().range(), yaml)
        });
        let body = match self.body() {
            NativeSyntax::Yaml(yaml) => Some((self.body_range(), yaml)),
            _ => None,
        };
        front
            .into_iter()
            .chain(body)
            .filter_map(|(range, yaml)| Some((range, yaml.data_root_type().data_facet()?)))
    }

    pub(crate) fn yaml_ranges<'a>(
        &'a self,
        facet: &'a LrDataFacet,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        self.yaml_facets()
            .filter_map(move |(range, data)| (data == facet).then_some(range))
    }

    pub(crate) fn yaml_facet_at(&self, position: usize, side: Assoc) -> Option<&LrDataFacet> {
        if !self.text.is_char_boundary(position) || self.text.splits_raw_crlf(position) {
            return None;
        }
        self.yaml_facets()
            .find_map(|(range, facet)| enters(range, position, side).then_some(facet))
    }

    pub(crate) fn xml_body_with_facet(&self, facet: &LrDataFacet) -> Option<Range<usize>> {
        let NativeSyntax::Xml(xml) = self.body() else {
            return None;
        };
        (xml.root().node_type()?.data_facet() == Some(facet)).then(|| self.body_range())
    }

    pub(crate) fn xml_at(&self, position: usize, side: Assoc, facet: &LrDataFacet) -> bool {
        self.text.is_char_boundary(position)
            && !self.text.splits_raw_crlf(position)
            && self
                .xml_body_with_facet(facet)
                .is_some_and(|range| enters(range, position, side))
    }

    pub(crate) fn body_facet_at(&self, position: usize, side: Assoc) -> Option<&LrDataFacet> {
        (self.content.has_typed_data()
            && self.text.is_char_boundary(position)
            && !self.text.splits_raw_crlf(position)
            && enters(self.body_range(), position, side))
        .then(|| self.body.root_facet_at(position - self.body_start, side))
        .flatten()
    }

    pub(crate) fn stylesheet_body_at(
        &self,
        at: usize,
        facet: &LrDataFacet,
    ) -> Option<(usize, &crate::language_data::SupportedDocument)> {
        (matches!(self.content, ContentParser::Native(language) if language.is_stylesheet())
            && self.body_facet_at(at, Assoc::Before)? == facet)
            .then_some((self.body_start, &self.body))
    }

    fn data_at(&self, state: &EditorState, position: usize, side: Assoc) -> Vec<Arc<LanguageData>> {
        if let Some(facet) = self.yaml_facet_at(position, side) {
            return facet.read(state);
        }
        if enters(self.body_range(), position, side)
            && !matches!(self.body(), NativeSyntax::Yaml(_))
        {
            if self.content.has_typed_data() {
                if state.text().splits_raw_crlf(position) {
                    return Vec::new();
                }
                if let NativeSyntax::Wast(wast) = self.body() {
                    return wast.configured_data_in_body(state, self.body_start, side, || {
                        let offsets = self
                            .editor_offsets
                            .get_or_init(|| EditorOffsets::new(self.text.as_str()));
                        let at = offsets
                            .source(offsets.editor(position) - offsets.editor(self.body_start));
                        // Upstream can resolve into the parent tree after subtracting the mounted origin.
                        // A WAST predicate receives only WAST nodes; defer in that case.
                        enters(self.body_range(), at, side).then_some(at)
                    });
                }
                return self
                    .body_facet_at(position, side)
                    .map_or_else(Vec::new, |facet| facet.read(state));
            }
            return self.body.data_at(position - self.body_start, side);
        }
        Vec::new()
    }
}

fn enters(range: Range<usize>, position: usize, side: Assoc) -> bool {
    match side {
        Assoc::Before => range.start < position && position <= range.end,
        Assoc::After => range.start <= position && position < range.end,
    }
}
