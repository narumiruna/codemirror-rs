use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    ConfigurationError, LanguageData,
    language::{
        css::utf16::Options,
        lezer::{
            LanguageFacet, SyntaxTree, fold_unit_tree, unit_bracket_provider, unit_indent,
            unit_quote_provider,
        },
        unit_language::{
            self,
            viewport::{Publication, Revision},
        },
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
            is_indent_whitespace,
        },
    },
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{BLOCK_COMMENT, LINE_COMMENT, SassLanguage, WORD_CHARS, viewport};

const INIT_TARGET: usize = 3_000;

#[derive(Clone)]
struct ActiveSass {
    language: SassLanguage,
    edit_rounds: Option<NonZeroUsize>,
}

static ACTIVE: LazyLock<Facet<ActiveSass, Option<ActiveSass>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveSass]| inputs.first().map(|value| (**value).clone()))
});

pub(super) static PUBLISH: LazyLock<StateEffectType<Publication<SassUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

pub(super) struct Attachment {
    pub(super) language: SassLanguage,
    pub(super) syntax: Option<Arc<SassUnitSyntax>>,
    pub(super) revision: Option<Arc<Revision>>,
    edit_rounds: Option<NonZeroUsize>,
}

impl Attachment {
    fn new(active: ActiveSass, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let (syntax, revision) = if active.edit_rounds.is_some() {
            (
                viewport::parse_prefix(
                    &active.language,
                    text,
                    text.len().min(INIT_TARGET),
                    INIT_TARGET + 1,
                )?,
                Some(Arc::new(Revision::default())),
            )
        } else {
            (
                Some(SassUnitSyntax::parse(active.language.clone(), text)?),
                None,
            )
        };
        Ok(Arc::new(Self {
            language: active.language,
            edit_rounds: active.edit_rounds,
            syntax,
            revision,
        }))
    }
}

static SYNTAX: LazyLock<StateField<Option<Arc<Attachment>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|active| Attachment::new(active, state.text()))
                .transpose()
        },
        |previous: &Option<Arc<Attachment>>, update| {
            let state = update.state();
            let Some(active) = active(state)? else {
                return Ok(None);
            };
            let Some(old) = previous.as_ref().filter(|old| {
                old.edit_rounds == active.edit_rounds
                    && old.language.same_configuration(&active.language)
            }) else {
                return Attachment::new(active, state.text()).map(Some);
            };
            if !update.changes().is_empty() {
                return match (&old.revision, active.edit_rounds) {
                    (Some(revision), Some(rounds)) => Ok(Some(Arc::new(Attachment {
                        syntax: viewport::parse_prefix(
                            &active.language,
                            state.text(),
                            state.text().len(),
                            rounds.get(),
                        )?,
                        language: active.language,
                        edit_rounds: active.edit_rounds,
                        revision: Some(revision.changed(update.changes())),
                    }))),
                    _ => Attachment::new(active, state.text()).map(Some),
                };
            }
            if let Some(revision) = &old.revision
                && let Some(syntax) = Publication::newest(
                    &PUBLISH,
                    revision,
                    old.syntax.as_ref(),
                    update,
                    SassUnitSyntax::coverage,
                )
            {
                return Ok(Some(Arc::new(Attachment {
                    language: active.language,
                    edit_rounds: active.edit_rounds,
                    syntax: Some(syntax.clone()),
                    revision: old.revision.clone(),
                })));
            }
            Ok(Some(old.clone()))
        },
    )
});

pub(super) fn attachment(
    state: &EditorState,
) -> Result<Option<Arc<Attachment>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

fn active(state: &StateContext<'_>) -> Result<Option<ActiveSass>, ConfigurationError> {
    let active = state.facet(&ACTIVE)?;
    Ok(match active.as_ref() {
        Some(config) if unit_language::is_active(state, config.language.kind())? => {
            Some(config.clone())
        }
        _ => None,
    })
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(super) fn install(
    language: SassLanguage,
    root_data: Option<&LanguageFacet>,
    metadata: Extension,
    edit_rounds: Option<NonZeroUsize>,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            sass_syntax_utf16(state)
                .expect("resolved Sass unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            sass_syntax_utf16(state)
                .expect("resolved Sass unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        })
    });
    let registration = if edit_rounds.is_some() {
        unit_language::register_published(language.kind(), &SYNTAX, |value| {
            value.syntax.as_deref().map(SassUnitSyntax::tree)
        })
    } else {
        unit_language::register(language.kind(), root_data)
    };
    Extension::group([
        registration,
        ACTIVE.of(ActiveSass {
            language,
            edit_rounds,
        }),
        metadata,
        FOLDS.clone(),
        INDENTATION.clone(),
        unit_bracket_provider(),
        unit_quote_provider(),
    ])
}

pub(crate) fn stock_data() -> LanguageData {
    let units = |token: &str| token.encode_utf16().collect();
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(units(LINE_COMMENT)),
                block: Some((units(BLOCK_COMMENT.0), units(BLOCK_COMMENT.1))),
            },
        )
        .with("wordChars", units(WORD_CHARS))
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

// The stock predicate is /^\s*\}$/ with JavaScript whitespace.
fn indent_on_input(prefix: &[u16]) -> bool {
    matches!(prefix.split_last(), Some((0x7d, rest)) if rest.iter().copied().all(is_indent_whitespace))
}

/// Sass or SCSS syntax for one lossless editor snapshot.
/// Ranges count UTF-16 units, with one LF per stored break.
pub struct SassUnitSyntax {
    language: SassLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
    pub(in crate::language) large_variables: OnceLock<Options>,
}

impl SassUnitSyntax {
    fn parse(language: SassLanguage, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let tree = language
            .parse_utf16(&text.to_units())
            .map_err(ConfigurationError::StrictSyntax)?;
        Ok(Arc::new(Self::from_tree(
            language,
            text,
            tree,
            text.len(),
            true,
        )))
    }

    pub(super) fn from_tree(
        language: SassLanguage,
        text: &Text,
        tree: SyntaxTree,
        parsed_to: usize,
        complete: bool,
    ) -> Self {
        Self {
            language,
            text: text.clone(),
            tree,
            parsed_to,
            complete,
            large_variables: OnceLock::new(),
        }
    }

    /// The covered position in UTF-16 units. A token can extend past it.
    pub fn parsed_to(&self) -> usize {
        self.parsed_to
    }

    /// Whether this tree is complete at the document's EOF.
    pub fn complete(&self) -> bool {
        self.complete
    }

    pub(super) fn coverage(&self) -> (usize, bool) {
        (self.parsed_to, self.complete)
    }

    pub(super) fn covers(&self, upto: usize) -> bool {
        upto <= self.parsed_to && (upto < self.text.len() || self.complete)
    }

    pub fn language(&self) -> &SassLanguage {
        &self.language
    }

    /// The stored lines, with no changes to content units.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The configured tree in document coordinates. In viewport mode it can be partial.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for SassUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for SassUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        if !self.complete && position > self.tree.root().range().end {
            return None;
        }
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

/// Read synchronous or published syntax if either Sass dialect is active.
/// This query does not parse or return a private staged tree.
pub fn sass_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<SassUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
