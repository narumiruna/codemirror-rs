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
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{BLOCK_COMMENT, LINE_COMMENT, LessLanguage, WORD_CHARS, viewport};

const KIND: NativeLanguage = NativeLanguage::Less;
const INIT_TARGET: usize = 3_000;

#[derive(Clone)]
struct ActiveLess {
    language: LessLanguage,
    budget: Option<PrefixBudget>,
}

static ACTIVE: LazyLock<Facet<ActiveLess, Option<ActiveLess>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveLess]| inputs.first().map(|value| (**value).clone()))
});

pub(super) static PUBLISH: LazyLock<StateEffectType<Publication<LessUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

pub(super) struct Attachment {
    pub(super) language: LessLanguage,
    pub(super) syntax: Option<Arc<LessUnitSyntax>>,
    pub(super) revision: Option<Arc<Revision>>,
    pub(super) timed: Option<Arc<Timed<LessLanguage>>>,
    budget: Option<PrefixBudget>,
}

impl Attachment {
    fn new(active: ActiveLess, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let timed = match &active.budget {
            Some(budget @ PrefixBudget::Timed(_)) => {
                Some(Timed::initial(active.language.clone(), text, budget)?)
            }
            _ => None,
        };
        let syntax = match (&timed, &active.budget) {
            (Some(cx), _) => cx.ready(),
            (_, Some(_)) => viewport::parse_prefix(
                &active.language,
                text,
                text.len().min(INIT_TARGET),
                INIT_TARGET + 1,
                None,
            )?,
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
            language: active.language,
            budget: active.budget,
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
            let Some(old) = previous.as_ref().filter(|old| {
                old.budget == active.budget && old.language.same_configuration(&active.language)
            }) else {
                return Attachment::new(active, state.text()).map(Some);
            };
            let Some(revision) = &old.revision else {
                if update.changes().is_empty() {
                    return Ok(Some(old.clone()));
                }
                let syntax = crate::language::css::timed::direct(
                    &active.language,
                    state.text(),
                    old.syntax.as_ref().map(|s| (s.tree(), update.changes())),
                )?;
                return Ok(Some(Arc::new(Attachment {
                    language: active.language,
                    budget: None,
                    syntax: Some(syntax),
                    revision: None,
                    timed: None,
                })));
            };
            let effect = if update.changes().is_empty() {
                Publication::newest(
                    &PUBLISH,
                    revision,
                    old.syntax.as_ref(),
                    update,
                    LessUnitSyntax::coverage,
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
                    language: active.language,
                    budget: active.budget,
                })))
            };
            if effect.is_some() {
                return result(effect, old.timed.clone(), revision.clone());
            }
            if let Some(cx) = &old.timed {
                if update.changes().is_empty()
                    && cx.ready().as_ref().map(Arc::as_ptr) == old.syntax.as_ref().map(Arc::as_ptr)
                {
                    return Ok(Some(old.clone()));
                }
                let next = cx.changed(
                    revision,
                    update.changes(),
                    state.text(),
                    old.budget.as_ref().unwrap(),
                )?;
                return result(next.ready(), Some(next), revision.changed(update.changes()));
            }
            if !update.changes().is_empty() {
                let Some(PrefixBudget::Rounds(rounds)) = &old.budget else {
                    unreachable!()
                };
                let syntax = viewport::parse_prefix(
                    &old.language,
                    state.text(),
                    revision.edit_target(
                        update.changes(),
                        old.syntax.as_ref().map_or(0, |s| s.parsed_to()),
                    ),
                    *rounds,
                    old.syntax
                        .as_ref()
                        .and_then(|s| s.prefix.as_ref())
                        .map(|p| (p, update.changes())),
                )?;
                return result(syntax, None, revision.changed(update.changes()));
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

fn active(state: &StateContext<'_>) -> Result<Option<ActiveLess>, ConfigurationError> {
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
    language: LessLanguage,
    root_data: Option<&LanguageFacet>,
    metadata: Extension,
    budget: Option<PrefixBudget>,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            less_syntax_utf16(state)
                .expect("resolved Less unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            less_syntax_utf16(state)
                .expect("resolved Less unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        })
    });
    let direct = ACTIVE.of(ActiveLess {
        language: language.clone(),
        budget: None,
    });
    let registration = if budget.is_some() {
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(LessUnitSyntax::tree),
            ACTIVE.of(ActiveLess { language, budget }),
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

/// Less syntax for one lossless editor snapshot.
/// Ranges count UTF-16 units, with one LF per stored break.
pub struct LessUnitSyntax {
    language: LessLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
    pub(super) prefix: Option<Arc<crate::language::lezer::session::UnitPrefix>>,
    pub(in crate::language) large_variables: OnceLock<Options>,
}

impl Style for LessLanguage {
    type Syntax = LessUnitSyntax;
    fn grammar(&self) -> crate::language::template_mixed::Grammar {
        self.physical_grammar()
    }
    fn snapshot(&self, text: &Text, output: LrParseOutput) -> Self::Syntax {
        LessUnitSyntax::from_tree(
            self.clone(),
            text,
            output.tree,
            output.parsed_to,
            output.complete,
            None,
        )
    }
}

impl LessUnitSyntax {
    pub(super) fn from_tree(
        language: LessLanguage,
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

    /// The active handle and its configured node rows.
    pub fn language(&self) -> &LessLanguage {
        &self.language
    }

    /// The original stored lines, including all content units.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The Less tree in document coordinates. In viewport mode it can be partial.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for LessUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for LessUnitSyntax {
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

/// Read synchronous or published Less syntax if Less is active.
/// This query does not parse or return a private staged tree.
pub fn less_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<LessUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
