use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        lezer::{
            LanguageFacet, NodePropSource, NodeType, NodeTypes, ParseError, SyntaxTree, UnitNode,
            fold_unit_tree, unit_bracket_provider, unit_indent,
        },
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        },
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, Facet, StateContext, StateField, Text},
};

use super::{
    JavascriptOptions, JavascriptTop, JavascriptUnitParseJob, NAME, completion::utf16::LocalScopes,
    parse_raw_utf16, parse_raw_utf16_ranges, unit_rows,
};

/// A configured JavaScript-family `Script` language for a lossless editor.
/// Clones share one configuration identity.
#[derive(Clone, Debug)]
pub struct JavascriptLanguage {
    name: Arc<str>,
    options: JavascriptOptions,
    strict: bool,
    rows: NodeTypes,
    metadata: Extension,
}

/// The stock permissive configuration for the selected dialect.
/// JSX uses the JavaScript name; TSX uses the TypeScript name.
pub fn javascript_language(options: JavascriptOptions) -> &'static JavascriptLanguage {
    static LANGUAGES: LazyLock<[JavascriptLanguage; 4]> = LazyLock::new(|| {
        let rows = unit_rows::stock_rows();
        std::array::from_fn(|index| {
            let typescript = index & 2 != 0;
            JavascriptLanguage {
                name: if typescript { "typescript" } else { NAME }.into(),
                options: JavascriptOptions {
                    typescript,
                    jsx: index & 1 != 0,
                },
                strict: false,
                rows: rows.clone(),
                metadata: unit_language::metadata_provider(),
            }
        })
    });
    &LANGUAGES[usize::from(options.typescript) * 2 + usize::from(options.jsx)]
}

impl JavascriptLanguage {
    /// Create a distinct configuration. `None` keeps the setting. An empty
    /// name also keeps the name. Set strict to `Some(false)` to enable recovery.
    pub fn configure(&self, strict: Option<bool>, name: Option<&str>) -> Self {
        Self {
            name: name
                .filter(|name| !name.is_empty())
                .map_or_else(|| self.name.clone(), Arc::from),
            strict: strict.unwrap_or(self.strict),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Create a distinct configuration with updated typed node properties.
    /// These rows supply the shared unit fold, highlight, bracket and indent
    /// services and the root data facet. The raw parser is unchanged.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self {
            rows: self.rows.extend(sources),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn options(&self) -> JavascriptOptions {
        self.options
    }

    pub(in crate::language) fn is_strict(&self) -> bool {
        self.strict
    }

    pub(in crate::language) fn same_configuration(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }

    /// The pinned node rows in term order, including anonymous repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.rows.iter()
    }

    /// Parse a script with these rows, without changing any input unit.
    /// See [`parse_raw_utf16`] for limits and permissive recovery behavior.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        if self.options.jsx {
            // Direct and mounted data lookups can use the optional layout.
            self.parse_jsx_utf16_with_layout(source)
        } else {
            self.parse_top_utf16(JavascriptTop::Script, source)
        }
    }

    /// Start a resumable parse of one whole `Script` with these node rows.
    /// The source is exact UTF-16, with the same limits as [`Self::parse_utf16`].
    /// For editor text, pass [`Text::to_units`] to use one LF per stored break.
    /// The job does not install or publish syntax in an editor.
    pub fn parse_job_utf16(&self, source: Vec<u16>) -> Result<JavascriptUnitParseJob, ParseError> {
        JavascriptUnitParseJob::new(source, self.options, self.rows.clone(), self.strict)
    }

    pub(in crate::language) fn mixed_grammar(
        &self,
        top: JavascriptTop,
        source_len: usize,
    ) -> Result<crate::language::template_mixed::Grammar, ParseError> {
        let parser = codemirror_syntax::javascript::checked_unit_parser(
            self.options.typescript,
            self.options.jsx,
            top == JavascriptTop::SingleExpression,
            source_len,
        )?;
        Ok((parser, self.rows.clone(), self.kind(), self.strict))
    }

    pub(in crate::language) fn parse_top_utf16(
        &self,
        top: JavascriptTop,
        source: &[u16],
    ) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16(top, self.options, source, self.strict)
            .map(|tree| tree.with_node_types(self.kind().highlight_id(), self.rows.clone()))
    }

    pub(in crate::language) fn parse_jsx_utf16_with_layout(
        &self,
        source: &[u16],
    ) -> Result<SyntaxTree, ParseError> {
        codemirror_syntax::javascript::parse_jsx_utf16_with_layout(
            self.options.typescript,
            source,
            self.strict,
        )
        .map(SyntaxTree::from_raw)
        .map(|tree| tree.with_node_types(self.kind().highlight_id(), self.rows.clone()))
    }

    /// Parse the selected document ranges with this handle's typed rows.
    /// Node positions are relative to the first range. Errors use document offsets.
    pub fn parse_top_utf16_ranges(
        &self,
        top: JavascriptTop,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        let tree = if self.options.jsx {
            codemirror_syntax::javascript::parse_jsx_utf16_ranges_with_layout(
                self.options.typescript,
                top == JavascriptTop::SingleExpression,
                source,
                ranges,
                self.strict,
            )
            .map(SyntaxTree::from_raw)
        } else {
            parse_raw_utf16_ranges(top, self.options, source, ranges, self.strict)
        }?;
        Ok(tree.with_node_types(self.kind().highlight_id(), self.rows.clone()))
    }

    /// The stock data facet, shared by all dialects and configurations.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        unit_rows::stock_facet()
    }

    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test the effective root for the shared JavaScript facet, including in
    /// mounted syntax. JSX comment data does not change the root facet.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Report the whole document when a JavaScript-family attachment wins,
    /// even if its root facet changed. In other attachments, report mounted
    /// ranges with the shared JavaScript facet.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, self.kind(), self.data_facet())
    }

    /// Install direct, synchronous `Script` syntax and typed language data.
    /// Only the winning unit language parses. Stored breaks contribute one LF
    /// each, and content units are unchanged. A parse error rejects publication.
    /// First installation into a state without any registered unit language can
    /// also check the starting text. No input handlers or completion are installed.
    pub fn utf16_extension(&self) -> Extension {
        static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
            fold_syntax_provider(|state| {
                javascript_syntax_utf16(state)
                    .expect("resolved JavaScript unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            })
        });
        static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
            indent_syntax_provider(|state| {
                javascript_syntax_utf16(state)
                    .expect("resolved JavaScript unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            })
        });
        let root_data = self
            .rows
            .get(unit_rows::SCRIPT)
            .and_then(NodeType::data_facet);
        Extension::group([
            unit_language::register(self.kind(), root_data, ACTIVE.of(self.clone())),
            self.metadata.clone(),
            FOLDS.clone(),
            INDENTATION.clone(),
            unit_bracket_provider(),
        ])
    }

    fn kind(&self) -> NativeLanguage {
        NativeLanguage::Javascript(self.options)
    }
}

static ACTIVE: LazyLock<Facet<JavascriptLanguage, Option<JavascriptLanguage>>> =
    LazyLock::new(|| {
        Facet::new(|inputs: &[&JavascriptLanguage]| {
            inputs.first().map(|language| (**language).clone())
        })
    });

static SYNTAX: LazyLock<StateField<Option<Arc<JavascriptUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|lang| JavascriptUnitSyntax::parse(lang, state.text()))
                .transpose()
        },
        |previous: &Option<Arc<JavascriptUnitSyntax>>, update| {
            let state = update.state();
            let Some(lang) = active(state)? else {
                return Ok(None);
            };
            if update.changes().is_empty()
                && let Some(previous) = previous
                && previous.language.same_configuration(&lang)
            {
                return Ok(Some(previous.clone()));
            }
            JavascriptUnitSyntax::parse(lang, state.text()).map(Some)
        },
    )
});

fn active(state: &StateContext<'_>) -> Result<Option<JavascriptLanguage>, ConfigurationError> {
    let facet = state.facet(&ACTIVE)?;
    let Some(lang) = facet.as_ref() else {
        return Ok(None);
    };
    Ok(unit_language::is_active(state, lang.kind())?.then(|| lang.clone()))
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

/// Read the retained syntax for the active direct attachment. Does not parse.
pub fn javascript_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<JavascriptUnitSyntax>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|syntax| syntax.as_ref().clone()))
}

pub(in crate::language) fn data_at(
    facet: &LanguageFacet,
    state: &StateContext<'_>,
    position: usize,
    side: f64,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    let mut rows = facet.read_utf16(state)?;
    if let Some(syntax) = state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone())
        && syntax.language.options.jsx
        && syntax.in_jsx(position, side)
    {
        rows.insert(0, unit_rows::jsx_data());
    }
    Ok(rows)
}

/// The published syntax for one JavaScript-family state, with exact UTF-16 ranges.
pub struct JavascriptUnitSyntax {
    language: JavascriptLanguage,
    text: Text,
    tree: SyntaxTree,
    pub(super) local_scopes: LocalScopes,
}

impl JavascriptUnitSyntax {
    fn parse(language: JavascriptLanguage, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let tree = language
            .parse_utf16(&text.to_units())
            .map_err(ConfigurationError::StrictSyntax)?;
        Ok(Arc::new(Self {
            language,
            text: text.clone(),
            tree,
            local_scopes: LocalScopes::default(),
        }))
    }

    fn in_jsx(&self, position: usize, side: f64) -> bool {
        let root = UnitNode::unmounted(self.tree.root());
        cold_jsx_at(&self.tree, root, position, side).unwrap_or_else(|| {
            root.resolve_numeric_root(position, side)
                .syntax()
                .name()
                .starts_with("JSX")
        })
    }

    pub fn language(&self) -> &JavascriptLanguage {
        &self.language
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

pub(in crate::language) fn cold_jsx_at(
    tree: &SyntaxTree,
    root: UnitNode<'_>,
    position: usize,
    side: f64,
) -> Option<bool> {
    // Selector -2 can choose a child that ends before the probe. Which child
    // wins then depends on which siblings share a TreeBuffer.
    if side != -2.0 || !root.holds_for_numeric_resolve(position, side) {
        return None;
    }
    let local = position.checked_sub(root.range().start)?;
    tree.raw()
        .cold_name_at(local, side)
        .map(|name| name.starts_with("JSX"))
}

impl FoldSyntax for JavascriptUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, true, self.text.len())
    }
}

impl IndentSyntax for JavascriptUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}
