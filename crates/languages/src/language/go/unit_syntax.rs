use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::language::lezer::{
    LrParseOutput, LrUnitParseJob, PrefixBudget,
    timed::{Timed, TimedLanguage},
};
use codemirror_commands::utf16::CommentTokens;

use crate::{
    ConfigurationError, LanguageData,
    autocomplete::brackets::utf16::CloseBracketData,
    language::{
        lezer::{
            SyntaxTree, fold_unit_tree, unit_bracket_provider, unit_indent, unit_quote_provider,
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
    language_data::{GoLanguage, NativeLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{BLOCK_COMMENT, CLOSE_BRACKETS, LINE_COMMENT, job::GoBodyFragments};

const KIND: NativeLanguage = NativeLanguage::Go;

mod viewport;
pub use viewport::{
    GoUnitClockScheduler, GoUnitIdleClock, GoUnitIdleStep, GoUnitIdleWork, GoUnitScheduler,
    GoUnitViewport, GoUnitViewportError,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum GoUnitMode {
    Direct,
    ColdViewport,
    StockViewport(super::super::lezer::PrefixBudget),
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveGo {
    language: GoLanguage,
    mode: GoUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveGo, Option<ActiveGo>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveGo]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<GoUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

impl TimedLanguage for GoLanguage {
    type Syntax = GoUnitSyntax;
    type Job = LrUnitParseJob;

    fn job(&self, units: Vec<u16>) -> LrUnitParseJob {
        self.parse_job_utf16(units).0
    }

    fn snapshot(&self, text: &Text, out: LrParseOutput) -> Self::Syntax {
        GoUnitSyntax::from_tree(
            self.clone(),
            text,
            out.tree,
            out.parsed_to,
            out.complete,
            GoBodyFragments::default(),
        )
    }
}

struct Attachment {
    timed: Option<Arc<Timed<GoLanguage>>>,
    active: ActiveGo,
    syntax: Option<Arc<GoUnitSyntax>>,
    revision: Option<Arc<Revision>>,
    // Used only if no tree could be published for this revision.
    seed: GoBodyFragments,
}

impl Attachment {
    fn new(
        active: ActiveGo,
        text: &Text,
        seed: &GoBodyFragments,
    ) -> Result<Arc<Self>, ConfigurationError> {
        if let GoUnitMode::StockViewport(budget @ PrefixBudget::Timed(_)) = &active.mode {
            let timed = Timed::initial(active.language.clone(), text, budget)?;
            return Ok(Arc::new(Self {
                active,
                syntax: timed.ready(),
                timed: Some(timed),
                revision: Some(Arc::new(Revision::new(true))),
                seed: GoBodyFragments::default(),
            }));
        }
        let (syntax, revision) = match active.mode {
            GoUnitMode::Direct => {
                let mut job = active.language.parse_job_utf16(text.to_units());
                job.track_bodies(seed);
                let tree = job
                    .advance(text.len(), usize::MAX)
                    .map_err(ConfigurationError::StrictSyntax)?
                    .output
                    .expect("Go EOF tree")
                    .tree;
                let syntax = GoUnitSyntax::from_tree(
                    active.language.clone(),
                    text,
                    tree,
                    text.len(),
                    true,
                    job.body_fragments(),
                );
                (Some(Arc::new(syntax)), None)
            }
            _ => (
                viewport::initial_prefix(&active, text)?,
                Some(Arc::new(Revision::default())),
            ),
        };
        Ok(Arc::new(Self {
            timed: None,
            active,
            syntax,
            revision,
            seed: GoBodyFragments::default(),
        }))
    }

    fn fragments(&self) -> &GoBodyFragments {
        self.syntax.as_deref().map_or(&self.seed, |s| &s.fragments)
    }
}

static SYNTAX: LazyLock<StateField<Option<Arc<Attachment>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|active| Attachment::new(active, state.text(), &GoBodyFragments::default()))
                .transpose()
        },
        |previous: &Option<Arc<Attachment>>, update| {
            let state = update.state();
            let Some(active) = active(state)? else {
                return Ok(None);
            };
            let Some(previous) = previous
                .as_ref()
                .filter(|previous| previous.active == active)
            else {
                return Attachment::new(active, state.text(), &GoBodyFragments::default())
                    .map(Some);
            };
            if let (Some(cx), Some(revision), GoUnitMode::StockViewport(budget)) =
                (&previous.timed, &previous.revision, &active.mode)
            {
                return Ok(Some(
                    match cx.update(
                        revision,
                        previous.syntax.as_ref(),
                        update,
                        &PUBLISH,
                        budget,
                        GoUnitSyntax::coverage,
                    )? {
                        Some(next) => Arc::new(Attachment {
                            syntax: next.syntax,
                            revision: Some(next.revision),
                            timed: Some(next.context),
                            seed: GoBodyFragments::default(),
                            active,
                        }),
                        None => previous.clone(),
                    },
                ));
            }
            if !update.changes().is_empty() {
                let seed = previous
                    .fragments()
                    .apply_changes(state.text().len(), update.changes().gaps());
                return match &previous.revision {
                    Some(revision) => {
                        let target = revision.edit_target(
                            update.changes(),
                            previous.syntax.as_ref().map_or(0, |s| s.parsed_to()),
                        );
                        let syntax = viewport::edit_prefix(&active, state.text(), target, &seed)?;
                        let seed = if syntax.is_none() {
                            seed
                        } else {
                            GoBodyFragments::default()
                        };
                        Ok(Some(Arc::new(Attachment {
                            timed: None,
                            syntax,
                            active,
                            revision: Some(revision.changed(update.changes())),
                            seed,
                        })))
                    }
                    None => Attachment::new(active, state.text(), &seed).map(Some),
                };
            }
            if let Some(revision) = &previous.revision
                && let Some(syntax) = Publication::newest(
                    &PUBLISH,
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    GoUnitSyntax::coverage,
                )
            {
                return Ok(Some(Arc::new(Attachment {
                    timed: None,
                    active,
                    syntax: Some(syntax.clone()),
                    revision: Some(revision.clone()),
                    seed: GoBodyFragments::default(),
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

fn active(state: &StateContext<'_>) -> Result<Option<ActiveGo>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_go_utf16(
    language: GoLanguage,
    metadata: Extension,
    mode: GoUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            go_syntax_utf16(state)
                .expect("resolved Go unit syntax")
                .map(|snapshot| snapshot as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            go_syntax_utf16(state)
                .expect("resolved Go unit syntax")
                .map(|snapshot| snapshot as Arc<dyn IndentSyntax>)
        })
    });
    let input = |mode| {
        ACTIVE.of(ActiveGo {
            language: language.clone(),
            mode,
        })
    };
    Extension::group([
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(GoUnitSyntax::tree),
            input(mode),
            input(GoUnitMode::Direct),
        ),
        metadata,
        FOLDS.clone(),
        INDENTATION.clone(),
        unit_quote_provider(),
        unit_bracket_provider(),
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
                brackets: Some(CLOSE_BRACKETS.map(|ch| vec![ch as u16]).into()),
                ..Default::default()
            },
        )
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    const CASE: &[u16] = &[0x63, 0x61, 0x73, 0x65];
    const DEFAULT: &[u16] = &[0x64, 0x65, 0x66, 0x61, 0x75, 0x6c, 0x74];
    let leading = prefix
        .iter()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count();
    matches!(&prefix[leading..], CASE | DEFAULT | [0x7d])
}

/// Synchronous or published Go syntax for one lossless editor snapshot.
/// Ranges count exact units, including one LF for each stored break.
pub struct GoUnitSyntax {
    language: GoLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
    fragments: GoBodyFragments,
}

impl GoUnitSyntax {
    fn from_tree(
        language: GoLanguage,
        text: &Text,
        tree: SyntaxTree,
        parsed_to: usize,
        complete: bool,
        fragments: GoBodyFragments,
    ) -> Self {
        Self {
            language,
            text: text.clone(),
            tree,
            parsed_to,
            complete,
            fragments,
        }
    }

    /// The covered position in UTF-16 units. A token can extend past it.
    pub fn parsed_to(&self) -> usize {
        self.parsed_to
    }

    /// Whether the live parser finished at the document's EOF.
    pub fn complete(&self) -> bool {
        self.complete
    }

    fn coverage(&self) -> (usize, bool) {
        (self.parsed_to, self.complete)
    }

    pub(super) fn covers(&self, upto: usize) -> bool {
        upto <= self.parsed_to && (upto < self.text.len() || self.complete)
    }

    /// The active handle and its configured node rows.
    pub fn language(&self) -> &GoLanguage {
        &self.language
    }

    /// The original structured editor text.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The document tree in UTF-16 coordinates.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for GoUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for GoUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (position <= self.tree.root().range().end).then_some(())?;
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

/// Read synchronous or published lossless syntax, if Go is active.
/// A viewport's private staged tree is not visible here.
pub fn go_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<GoUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
