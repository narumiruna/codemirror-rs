use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;
use codemirror_syntax::session::PhysicalFragments;

use crate::{
    ConfigurationError, LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        lezer::{
            LrParseOutput, PrefixBudget, SyntaxTree, fold_unit_tree,
            timed::{Timed, TimedLanguage},
            unit_bracket_provider, unit_indent, unit_quote_provider,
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
    language_data::{NativeLanguage, RustLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{BLOCK_COMMENT, LINE_COMMENT, STRING_PREFIXES};

const KIND: NativeLanguage = NativeLanguage::Rust;

mod viewport;
pub use viewport::{
    RustUnitClockScheduler, RustUnitIdleClock, RustUnitIdleStep, RustUnitIdleWork,
    RustUnitViewport, RustUnitViewportError,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum RustUnitMode {
    Direct,
    ManualViewport,
    StockViewport(PrefixBudget),
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveRust {
    language: RustLanguage,
    mode: RustUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveRust, Option<ActiveRust>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveRust]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<RustUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

impl TimedLanguage for RustLanguage {
    type Syntax = RustUnitSyntax;
    type Job = super::RustUnitParseJob;

    fn job(&self, units: Vec<u16>) -> Self::Job {
        self.parse_job_utf16(units)
    }

    fn snapshot(&self, text: &Text, out: LrParseOutput) -> Self::Syntax {
        RustUnitSyntax::from_tree(self.clone(), text, out.tree, out.parsed_to, out.complete)
    }
}

struct Attachment {
    timed: Option<Arc<Timed<RustLanguage>>>,
    active: ActiveRust,
    syntax: Option<Arc<RustUnitSyntax>>,
    revision: Option<Arc<Revision>>,
    fragments: PhysicalFragments,
}

impl Attachment {
    fn new(active: ActiveRust, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        if let RustUnitMode::StockViewport(budget @ PrefixBudget::Timed(_)) = &active.mode {
            let timed = Timed::initial(active.language.clone(), text, budget)?;
            return Ok(Arc::new(Self {
                syntax: timed.ready(),
                timed: Some(timed),
                revision: Some(Arc::new(Revision::new(true))),
                fragments: PhysicalFragments::default(),
                active,
            }));
        }
        let (syntax, revision) = if active.mode == RustUnitMode::Direct {
            let tree = active
                .language
                .parse_utf16(&text.to_units())
                .map_err(ConfigurationError::StrictSyntax)?;
            let syntax =
                RustUnitSyntax::from_tree(active.language.clone(), text, tree, text.len(), true);
            (Some(Arc::new(syntax)), None)
        } else {
            (
                viewport::initial_prefix(&active, text)?,
                Some(Arc::new(Revision::default())),
            )
        };
        let fragments = syntax
            .as_ref()
            .filter(|_| revision.is_some())
            .map_or_else(PhysicalFragments::default, |s| {
                PhysicalFragments::default().add_tree(s.tree.raw())
            });
        Ok(Arc::new(Self {
            timed: None,
            active,
            fragments,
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
            let Some(previous) = previous.as_ref().filter(|old| old.active == active) else {
                return Attachment::new(active, state.text()).map(Some);
            };
            if let (Some(timed), Some(revision), RustUnitMode::StockViewport(budget)) =
                (&previous.timed, &previous.revision, &active.mode)
            {
                let Some(next) = timed.update(
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    &PUBLISH,
                    budget,
                    RustUnitSyntax::coverage,
                )?
                else {
                    return Ok(Some(previous.clone()));
                };
                return Ok(Some(Arc::new(Attachment {
                    active,
                    timed: Some(next.context),
                    revision: Some(next.revision),
                    syntax: next.syntax,
                    fragments: PhysicalFragments::default(),
                })));
            }
            if !update.changes().is_empty() {
                return match &previous.revision {
                    Some(revision) => {
                        let changes = update.changes();
                        let mapped = previous.fragments.apply_changes(
                            changes.gaps(),
                            changes.length(),
                            changes.new_length(),
                        );
                        let syntax = viewport::edit_prefix(
                            &active,
                            state.text(),
                            revision.edit_target(
                                changes,
                                previous.syntax.as_ref().map_or(0, |s| s.parsed_to()),
                            ),
                            &mapped,
                        )?;
                        let fragments = syntax
                            .as_ref()
                            .map(|s| mapped.add_tree(s.tree.raw()))
                            .unwrap_or(mapped);
                        Ok(Some(Arc::new(Attachment {
                            timed: None,
                            fragments,
                            syntax,
                            active,
                            revision: Some(revision.changed(changes)),
                        })))
                    }
                    None => Attachment::new(active, state.text()).map(Some),
                };
            }
            if let Some(revision) = &previous.revision
                && let Some(syntax) = Publication::newest(
                    &PUBLISH,
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    RustUnitSyntax::coverage,
                )
            {
                return Ok(Some(Arc::new(Attachment {
                    timed: None,
                    active,
                    syntax: Some(syntax.clone()),
                    fragments: previous.fragments.add_tree(syntax.tree.raw()),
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

fn active(state: &StateContext<'_>) -> Result<Option<ActiveRust>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_rust_utf16(
    language: RustLanguage,
    metadata: Extension,
    mode: RustUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            rust_syntax_utf16(state)
                .expect("resolved Rust unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            rust_syntax_utf16(state)
                .expect("resolved Rust unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        })
    });
    let input = |mode| {
        ACTIVE.of(ActiveRust {
            language: language.clone(),
            mode,
        })
    };
    Extension::group([
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(RustUnitSyntax::tree),
            input(mode),
            input(RustUnitMode::Direct),
        ),
        metadata,
        FOLDS.clone(),
        INDENTATION.clone(),
        unit_bracket_provider(),
        unit_quote_provider(),
    ])
}

pub(super) fn stock_data() -> LanguageData {
    let units = |token: &str| token.encode_utf16().collect();
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(units(LINE_COMMENT)),
                block: Some((units(BLOCK_COMMENT.0), units(BLOCK_COMMENT.1))),
            },
        )
        .with(
            "closeBrackets",
            CloseBracketData {
                string_prefixes: STRING_PREFIXES.into_iter().map(units).collect(),
                ..Default::default()
            },
        )
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    matches!(prefix.split_last(), Some((0x7b | 0x7d, start)) if start.iter().copied().all(is_indent_whitespace))
}

/// Rust syntax for one lossless editor snapshot.
/// Ranges count exact UTF-16 units, with one LF per stored break.
pub struct RustUnitSyntax {
    language: RustLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
}

impl RustUnitSyntax {
    fn from_tree(
        language: RustLanguage,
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
        }
    }

    /// The covered position in UTF-16 units. A token can extend past it.
    pub fn parsed_to(&self) -> usize {
        self.parsed_to
    }

    /// Whether parsing finished at the document's EOF.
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
    pub fn language(&self) -> &RustLanguage {
        &self.language
    }

    /// The original stored lines, including all content units.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The Rust tree in document coordinates, possibly a partial tree.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for RustUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for RustUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (position <= self.tree.root().range().end).then_some(())?;
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

/// Read synchronous or published viewport syntax if Rust is the active unit
/// language. This does not parse or return private stages or mounted trees.
pub fn rust_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<RustUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
