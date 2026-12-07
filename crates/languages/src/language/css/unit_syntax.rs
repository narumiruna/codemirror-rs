use std::{
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use crate::language::{
    css::timed::{Style, Timed},
    lezer::{LrParseOutput, PrefixBudget},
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
    budget: Option<PrefixBudget>,
}

static ACTIVE: LazyLock<Facet<ActiveCss, Option<ActiveCss>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveCss]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<CssUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

struct Attachment {
    timed: Option<Arc<Timed<CssLanguage>>>,
    active: ActiveCss,
    syntax: Option<Arc<CssUnitSyntax>>,
    revision: Option<Arc<Revision>>,
}

impl Attachment {
    fn new(active: ActiveCss, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let timed = match &active.budget {
            Some(budget @ PrefixBudget::Timed(_)) => {
                Some(Timed::initial(active.language.clone(), text, budget)?)
            }
            _ => None,
        };
        let syntax = match (&timed, &active.budget) {
            (Some(cx), _) => cx.ready(),
            (_, Some(_)) => viewport::initial_prefix(&active.language, text)?,
            (_, None) => Some(crate::language::css::timed::direct(
                &active.language,
                text,
                None,
            )?),
        };
        let revision = active
            .budget
            .is_some()
            .then(|| Arc::new(Revision::new(timed.is_some())));
        Ok(Arc::new(Self {
            active,
            syntax,
            timed,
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
                old.active.budget == active.budget
                    && old.active.language.same_configuration(&active.language)
            }) else {
                return Attachment::new(active, state.text()).map(Some);
            };
            let Some(revision) = &previous.revision else {
                if update.changes().is_empty() {
                    return Ok(Some(previous.clone()));
                }
                let syntax = crate::language::css::timed::direct(
                    &active.language,
                    state.text(),
                    previous
                        .syntax
                        .as_ref()
                        .map(|s| (s.tree(), update.changes())),
                )?;
                return Ok(Some(Arc::new(Attachment {
                    active,
                    syntax: Some(syntax),
                    revision: None,
                    timed: None,
                })));
            };
            let effect = if update.changes().is_empty() {
                Publication::newest(
                    &PUBLISH,
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    CssUnitSyntax::coverage,
                )
                .cloned()
            } else {
                None
            };
            let result = |syntax, timed, revision| {
                Ok(Some(Arc::new(Attachment {
                    syntax,
                    timed,
                    revision: Some(revision),
                    active,
                })))
            };
            if effect.is_some() {
                return result(effect, previous.timed.clone(), revision.clone());
            }
            if let Some(cx) = &previous.timed {
                if update.changes().is_empty()
                    && cx.ready().as_ref().map(Arc::as_ptr)
                        == previous.syntax.as_ref().map(Arc::as_ptr)
                {
                    return Ok(Some(previous.clone()));
                }
                let next = cx.changed(
                    revision,
                    update.changes(),
                    state.text(),
                    previous.active.budget.as_ref().unwrap(),
                )?;
                return result(next.ready(), Some(next), revision.changed(update.changes()));
            }
            if !update.changes().is_empty() {
                let Some(PrefixBudget::Rounds(rounds)) = &previous.active.budget else {
                    unreachable!()
                };
                let syntax = viewport::parse_prefix(
                    &previous.active.language,
                    state.text(),
                    revision.edit_target(
                        update.changes(),
                        previous.syntax.as_ref().map_or(0, |s| s.parsed_to()),
                    ),
                    *rounds,
                    previous
                        .syntax
                        .as_ref()
                        .and_then(|s| s.prefix.as_ref())
                        .map(|p| (p, update.changes())),
                )?;
                return result(syntax, None, revision.changed(update.changes()));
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
    budget: Option<PrefixBudget>,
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
    let direct = ACTIVE.of(ActiveCss {
        language: language.clone(),
        budget: None,
    });
    let registration = if budget.is_some() {
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(CssUnitSyntax::tree),
            ACTIVE.of(ActiveCss { language, budget }),
            direct,
        )
    } else {
        unit_language::register(KIND, root_data, direct)
    };
    Extension::group([
        registration,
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
    pub(super) prefix: Option<Arc<crate::language::lezer::session::UnitPrefix>>,
    pub(super) large_variables: OnceLock<Options>,
}

impl Style for CssLanguage {
    type Syntax = CssUnitSyntax;
    fn grammar(&self) -> crate::language::template_mixed::Grammar {
        self.physical_grammar()
    }
    fn snapshot(&self, text: &Text, output: LrParseOutput) -> Self::Syntax {
        CssUnitSyntax::from_tree(
            self.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
            None,
        )
    }
}

impl CssUnitSyntax {
    fn from_tree(
        language: CssLanguage,
        text: &Text,
        tree: SyntaxTree,
        parsed_to: usize,
        complete: bool,
        prefix: Option<Arc<crate::language::lezer::session::UnitPrefix>>,
    ) -> Self {
        Self {
            language,
            text: text.clone(),
            tree,
            parsed_to,
            complete,
            prefix,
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
