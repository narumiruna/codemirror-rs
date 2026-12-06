use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    ConfigurationError, LanguageData,
    language::{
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
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{BLOCK_COMMENT, CssLanguage, WORD_CHARS, utf16::Options};

const KIND: NativeLanguage = NativeLanguage::Css;

mod viewport;
pub use viewport::{
    CssUnitClockScheduler, CssUnitIdleClock, CssUnitIdleStep, CssUnitIdleWork, CssUnitViewport,
    CssUnitViewportError,
};

#[derive(Clone)]
struct ActiveCss {
    language: CssLanguage,
    edit_rounds: Option<NonZeroUsize>,
}

static ACTIVE: LazyLock<Facet<ActiveCss, Option<ActiveCss>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveCss]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<CssUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

struct Attachment {
    active: ActiveCss,
    syntax: Option<Arc<CssUnitSyntax>>,
    revision: Option<Arc<Revision>>,
}

impl Attachment {
    fn new(active: ActiveCss, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let (syntax, revision) = if active.edit_rounds.is_some() {
            (
                viewport::initial_prefix(&active.language, text)?,
                Some(Arc::new(Revision::default())),
            )
        } else {
            (
                Some(CssUnitSyntax::parse(active.language.clone(), text)?),
                None,
            )
        };
        Ok(Arc::new(Self {
            active,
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
            let Some(previous) = previous.as_ref().filter(|old| {
                old.active.edit_rounds == active.edit_rounds
                    && old.active.language.same_configuration(&active.language)
            }) else {
                return Attachment::new(active, state.text()).map(Some);
            };
            if !update.changes().is_empty() {
                return match (&previous.revision, active.edit_rounds) {
                    (Some(revision), Some(rounds)) => Ok(Some(Arc::new(Attachment {
                        syntax: viewport::parse_prefix(
                            &active.language,
                            state.text(),
                            state.text().len(),
                            rounds.get(),
                        )?,
                        active,
                        revision: Some(revision.changed(update.changes())),
                    }))),
                    _ => Attachment::new(active, state.text()).map(Some),
                };
            }
            if let Some(revision) = &previous.revision
                && let Some(syntax) = Publication::newest(
                    &PUBLISH,
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    CssUnitSyntax::coverage,
                )
            {
                return Ok(Some(Arc::new(Attachment {
                    active,
                    syntax: Some(syntax.clone()),
                    revision: Some(revision.clone()),
                })));
            }
            Ok(Some(previous.clone()))
        },
    )
});

fn attachment(state: &EditorState) -> Result<Option<Arc<Attachment>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

fn active(state: &StateContext<'_>) -> Result<Option<ActiveCss>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(super) fn install(
    language: CssLanguage,
    root_data: Option<&LanguageFacet>,
    metadata: Extension,
    edit_rounds: Option<NonZeroUsize>,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            css_syntax_utf16(state)
                .expect("resolved CSS unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            css_syntax_utf16(state)
                .expect("resolved CSS unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        })
    });
    let registration = if edit_rounds.is_some() {
        unit_language::register_published(KIND, &SYNTAX, |value| {
            value.syntax.as_deref().map(CssUnitSyntax::tree)
        })
    } else {
        unit_language::register(KIND, root_data)
    };
    Extension::group([
        registration,
        ACTIVE.of(ActiveCss {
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
                line: None,
                block: Some((units(BLOCK_COMMENT.0), units(BLOCK_COMMENT.1))),
            },
        )
        .with("wordChars", units(WORD_CHARS))
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    matches!(prefix.split_last(), Some((0x7d, start)) if start.iter().copied().all(is_indent_whitespace))
}

/// CSS syntax for one lossless editor snapshot.
/// All ranges count UTF-16 units, with one LF per stored break.
pub struct CssUnitSyntax {
    language: CssLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
    pub(super) large_variables: OnceLock<Options>,
}

impl CssUnitSyntax {
    fn parse(language: CssLanguage, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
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

    fn from_tree(
        language: CssLanguage,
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

    /// The covered position in UTF-16 units. Tokens can extend past it.
    pub fn parsed_to(&self) -> usize {
        self.parsed_to
    }

    /// Whether the parser finished at the document's EOF.
    pub fn complete(&self) -> bool {
        self.complete
    }

    fn coverage(&self) -> (usize, bool) {
        (self.parsed_to, self.complete)
    }

    fn covers(&self, upto: usize) -> bool {
        upto <= self.parsed_to && (upto < self.text.len() || self.complete)
    }

    /// The active handle and its configured node rows.
    pub fn language(&self) -> &CssLanguage {
        &self.language
    }

    /// The original stored lines, including all content units.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The CSS tree in document coordinates, possibly a partial tree.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for CssUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for CssUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        if position > self.text.len() || !self.complete && position > self.tree.root().range().end {
            return None;
        }
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

/// Read synchronous or published CSS syntax if CSS is the active unit language.
/// This query does not parse or return a private staged tree.
pub fn css_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<CssUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
