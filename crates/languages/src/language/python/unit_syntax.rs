use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        lezer::{
            LanguageFacet, NodePropSource, NodeType, NodeTypes, ParseError, SyntaxTree,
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

use super::{NAME, completion::utf16::LocalScopes, parse_raw_utf16, parser, unit_rows};

const KIND: NativeLanguage = NativeLanguage::Python;

/// Configured Python `Script` parser for raw units or a lossless editor.
/// Clones share one configuration identity.
#[derive(Clone, Debug)]
pub struct PythonLanguage {
    name: Arc<str>,
    strict: bool,
    rows: NodeTypes,
    metadata: Extension,
}

/// The stock permissive lossless Python language.
pub fn python_language() -> &'static PythonLanguage {
    static LANGUAGE: LazyLock<PythonLanguage> = LazyLock::new(|| PythonLanguage {
        name: NAME.into(),
        strict: false,
        rows: unit_rows::stock_rows(),
        metadata: unit_language::metadata_provider(),
    });
    &LANGUAGE
}

impl PythonLanguage {
    /// Create a new identity. `None` keeps the setting; an empty name also keeps the name.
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

    /// Create a new identity with updated node rows. Tokenization and recovery are unchanged.
    pub fn with_node_props(&self, sources: &[NodePropSource]) -> Self {
        Self {
            rows: self.rows.extend(sources),
            metadata: unit_language::metadata_provider(),
            ..self.clone()
        }
    }

    /// Name of this configuration.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Immutable node rows in term order, including anonymous repeats.
    pub fn node_types(&self) -> impl ExactSizeIterator<Item = &NodeType> {
        self.rows.iter()
    }

    /// Parse exact units with these rows and strictness. See [`parse_raw_utf16`]
    /// for parse limits, recovery, and unit offsets.
    pub fn parse_utf16(&self, source: &[u16]) -> Result<SyntaxTree, ParseError> {
        parse_raw_utf16(source, self.strict)
            .map(|tree| tree.with_node_types(KIND.highlight_id(), self.rows.clone()))
    }

    pub(in crate::language) fn same_configuration(&self, other: &Self) -> bool {
        self.metadata == other.metadata
    }

    pub(in crate::language) fn parse_markdown_utf16(
        &self,
        source: &[u16],
        ranges: &[Range<usize>],
    ) -> Result<SyntaxTree, ParseError> {
        for pair in ranges.windows(2) {
            let end = pair[0].end;
            let start = pair[1].start;
            // Markdown CodeText retains the LF before each excluded prefix.
            // Do not promise arbitrary seams: the pinned LR stream can read
            // an excluded newline in a lookbehind at a mid-line seam.
            if end < start && source.get(..end).and_then(<[u16]>::last) != Some(&u16::from(b'\n')) {
                return Err(ParseError::InvalidInputRange {
                    offset: end,
                    end: start,
                });
            }
        }
        parser::parse_raw_utf16_ranges(source, ranges, self.strict)
            .map(|tree| tree.with_node_types(KIND.highlight_id(), self.rows.clone()))
    }

    /// The stock data facet, shared by all configurations.
    pub fn data_facet(&self) -> &'static LanguageFacet {
        unit_rows::stock_facet()
    }

    /// Install a typed metadata row for the stock Python facet.
    pub fn utf16_data(&self, data: LanguageData) -> Extension {
        self.data_facet().of_utf16(data)
    }

    /// Test for the stock facet at a position, including inside a surrogate pair.
    pub fn is_active_at_utf16(
        &self,
        state: &EditorState,
        position: usize,
        side: Assoc,
    ) -> Result<bool, ConfigurationError> {
        unit_language::is_active_at(state, self.data_facet(), position, side)
    }

    /// Report the whole document when Python wins, even if its root facet changed.
    pub fn find_regions_utf16(
        &self,
        state: &EditorState,
    ) -> Result<Vec<Range<usize>>, ConfigurationError> {
        unit_language::find_regions(state, KIND, self.data_facet())
    }

    /// Install synchronous syntax and typed data, without completion or input handlers.
    /// The winning language parses with one LF for each stored break; content units
    /// are unchanged. Parse errors reject publication. On first install into a
    /// state without registered syntax, strict parsing can also check the starting text.
    pub fn utf16_extension(&self) -> Extension {
        static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
            fold_syntax_provider(|state| {
                python_syntax_utf16(state)
                    .expect("resolved Python unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            })
        });
        static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
            indent_syntax_provider(|state| {
                python_syntax_utf16(state)
                    .expect("resolved Python unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            })
        });
        let root_data = self.rows.get(unit_rows::TOP).and_then(NodeType::data_facet);
        Extension::group([
            unit_language::register(KIND, root_data),
            ACTIVE.of(self.clone()),
            self.metadata.clone(),
            FOLDS.clone(),
            INDENTATION.clone(),
            unit_bracket_provider(),
        ])
    }
}

static ACTIVE: LazyLock<Facet<PythonLanguage, Option<PythonLanguage>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&PythonLanguage]| inputs.first().map(|language| (**language).clone()))
});

static SYNTAX: LazyLock<StateField<Option<Arc<PythonUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|language| PythonUnitSyntax::parse(language, state.text()))
                .transpose()
        },
        |previous: &Option<Arc<PythonUnitSyntax>>, update| {
            let state = update.state();
            let Some(language) = active(state)? else {
                return Ok(None);
            };
            if update.changes().is_empty()
                && let Some(previous) = previous
                && previous.language.metadata == language.metadata
            {
                return Ok(Some(previous.clone()));
            }
            PythonUnitSyntax::parse(language, state.text()).map(Some)
        },
    )
});

fn active(state: &StateContext<'_>) -> Result<Option<PythonLanguage>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

/// Read published Python syntax, if active. This does not take a new parse.
pub fn python_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<PythonUnitSyntax>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

/// A synchronous snapshot with UTF-16 ranges and the original stored lines.
pub struct PythonUnitSyntax {
    language: PythonLanguage,
    text: Text,
    tree: SyntaxTree,
    pub(super) local_scopes: LocalScopes,
}

impl PythonUnitSyntax {
    fn parse(language: PythonLanguage, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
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

    pub fn language(&self) -> &PythonLanguage {
        &self.language
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for PythonUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, true, self.text.len())
    }
}

impl IndentSyntax for PythonUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}
