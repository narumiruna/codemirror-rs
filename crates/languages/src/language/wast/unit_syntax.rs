use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_syntax::{TreeFragment, session::PhysicalFragments};

use crate::{
    ConfigurationError, LanguageData,
    language::{
        lezer::{
            SyntaxNode, SyntaxTree, UnitNode, fold_unit_tree, unit_bracket_provider, unit_indent,
            unit_quote_provider,
        },
        unit_language::{
            self,
            viewport::{Publication, Revision},
        },
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        },
    },
    language_data::{NativeLanguage, WastLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{UNIT_SUBLANGUAGES, WastDataFacet, WastSublanguageMode};

type UnitSublanguageTest = dyn Fn(SyntaxNode<'_>, &StateContext<'_>) -> bool + Send + Sync;

/// One data rule for synchronous or published UTF-16 WAST syntax.
/// The predicate receives the resolved node in UTF-16 units and the current
/// state context. The rule does not change syntax or the active language.
#[derive(Clone)]
pub struct WastUnitSublanguage {
    mode: WastSublanguageMode,
    facet: WastDataFacet,
    test: Arc<UnitSublanguageTest>,
}

impl WastUnitSublanguage {
    pub fn new(
        mode: WastSublanguageMode,
        facet: WastDataFacet,
        test: impl Fn(SyntaxNode<'_>, &StateContext<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            mode,
            facet,
            test: Arc::new(test),
        }
    }
}

const KIND: NativeLanguage = NativeLanguage::Wast;

mod viewport;
pub use viewport::{
    WastUnitClockScheduler, WastUnitIdleClock, WastUnitIdleStep, WastUnitIdleWork,
    WastUnitViewport, WastUnitViewportError,
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum WastUnitMode {
    Direct,
    ManualViewport,
    StockViewport(PrefixBudget),
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveWast {
    language: WastLanguage,
    mode: WastUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveWast, Option<ActiveWast>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveWast]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<WastUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

use crate::language::lezer::{
    LrParseOutput, LrUnitParseJob, PrefixBudget,
    timed::{Timed, TimedLanguage},
};

impl TimedLanguage for WastLanguage {
    type Syntax = WastUnitSyntax;
    type Job = LrUnitParseJob;
    fn job(&self, units: Vec<u16>) -> LrUnitParseJob {
        self.parse_job_utf16(units).0
    }
    fn snapshot(&self, text: &Text, out: LrParseOutput) -> Self::Syntax {
        WastUnitSyntax::from_tree(self.clone(), text, out.tree, out.parsed_to, out.complete)
    }
}

struct Attachment {
    timed: Option<Arc<Timed<WastLanguage>>>,
    active: ActiveWast,
    syntax: Option<Arc<WastUnitSyntax>>,
    revision: Option<Arc<Revision>>,
    physical: PhysicalFragments,
}

impl Attachment {
    fn new(
        active: ActiveWast,
        text: &Text,
        fragments: &[TreeFragment<'_>],
    ) -> Result<Arc<Self>, ConfigurationError> {
        if let WastUnitMode::StockViewport(budget @ PrefixBudget::Timed(_)) = &active.mode {
            let timed = Timed::initial(active.language.clone(), text, budget)?;
            return Ok(Arc::new(Self {
                syntax: timed.ready(),
                active,
                revision: Some(Arc::new(Revision::new(true))),
                physical: PhysicalFragments::default(),
                timed: Some(timed),
            }));
        }
        let (syntax, revision) = if active.mode == WastUnitMode::Direct {
            let tree = active
                .language
                .parse_sync_utf16(text, fragments)
                .map_err(ConfigurationError::StrictSyntax)?;
            let syntax =
                WastUnitSyntax::from_tree(active.language.clone(), text, tree, text.len(), true);
            (Some(Arc::new(syntax)), None)
        } else {
            (
                viewport::initial_prefix(&active, text)?,
                Some(Arc::new(Revision::default())),
            )
        };
        let physical = syntax
            .as_ref()
            .filter(|_| revision.is_some())
            .map_or_else(PhysicalFragments::default, |s| {
                PhysicalFragments::default().add_tree(s.tree.raw())
            });
        Ok(Arc::new(Self {
            timed: None,
            active,
            syntax,
            revision,
            physical,
        }))
    }
}

static SYNTAX: LazyLock<StateField<Option<Arc<Attachment>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|active| Attachment::new(active, state.text(), &[]))
                .transpose()
        },
        |previous: &Option<Arc<Attachment>>, update| {
            let state = update.state();
            let Some(active) = active(state)? else {
                return Ok(None);
            };
            let Some(previous) = previous.as_ref().filter(|old| old.active == active) else {
                return Attachment::new(active, state.text(), &[]).map(Some);
            };
            if let (Some(cx), Some(revision), WastUnitMode::StockViewport(budget)) =
                (&previous.timed, &previous.revision, &active.mode)
            {
                let Some(next) = cx.update(
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    &PUBLISH,
                    budget,
                    WastUnitSyntax::coverage,
                )?
                else {
                    return Ok(Some(previous.clone()));
                };
                return Ok(Some(Arc::new(Attachment {
                    active,
                    syntax: next.syntax,
                    revision: Some(next.revision),
                    timed: Some(next.context),
                    physical: PhysicalFragments::default(),
                })));
            }
            if !update.changes().is_empty() {
                return match &previous.revision {
                    Some(revision) => {
                        let c = update.changes();
                        let mapped =
                            previous
                                .physical
                                .apply_changes(c.gaps(), c.length(), c.new_length());
                        let syntax = viewport::edit_prefix(
                            &active,
                            state.text(),
                            revision.edit_target(
                                update.changes(),
                                previous.syntax.as_ref().map_or(0, |s| s.parsed_to),
                            ),
                            previous
                                .syntax
                                .as_deref()
                                .and_then(|s| s.prefix.as_ref())
                                .map(|p| (p, update.changes())),
                            &mapped,
                        )?;
                        Ok(Some(Arc::new(Attachment {
                            timed: None,
                            physical: syntax
                                .as_ref()
                                .map(|s| mapped.add_tree(s.tree.raw()))
                                .unwrap_or(mapped),
                            syntax,
                            active,
                            revision: Some(revision.changed(update.changes())),
                        })))
                    }
                    None => {
                        let old = previous.syntax.as_deref().expect("synchronous WAST syntax");
                        let fragments = if old.tree.has_incremental_state()
                            || old.tree.raw().wast_objects().next().is_some()
                        {
                            update
                                .changes()
                                .gaps()
                                .map(|(old_range, new_range)| TreeFragment {
                                    tree: old.tree.raw(),
                                    old_range,
                                    new_range,
                                })
                                .collect::<Vec<_>>()
                        } else {
                            Vec::new()
                        };
                        Attachment::new(active, state.text(), &fragments).map(Some)
                    }
                };
            }
            if let Some(revision) = &previous.revision
                && let Some(syntax) = Publication::newest(
                    &PUBLISH,
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    WastUnitSyntax::coverage,
                )
            {
                return Ok(Some(Arc::new(Attachment {
                    timed: None,
                    active,
                    syntax: Some(syntax.clone()),
                    revision: Some(revision.clone()),
                    physical: previous.physical.add_tree(syntax.tree.raw()),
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

fn active(state: &StateContext<'_>) -> Result<Option<ActiveWast>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_wast_utf16(
    language: WastLanguage,
    metadata: Extension,
    mode: WastUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            wast_syntax_utf16(state)
                .expect("resolved WAST unit syntax")
                .map(|snapshot| snapshot as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            wast_syntax_utf16(state)
                .expect("resolved WAST unit syntax")
                .map(|snapshot| snapshot as Arc<dyn IndentSyntax>)
        })
    });
    let input = |mode| {
        ACTIVE.of(ActiveWast {
            language: language.clone(),
            mode,
        })
    };
    Extension::group([
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(WastUnitSyntax::tree),
            input(mode),
            input(WastUnitMode::Direct),
        ),
        metadata,
        unit_quote_provider(),
        unit_bracket_provider(),
        FOLDS.clone(),
        INDENTATION.clone(),
    ])
}

/// Synchronous or published WAST syntax for one lossless editor snapshot.
/// Ranges count exact units, including one LF for each stored break.
pub struct WastUnitSyntax {
    language: WastLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
    prefix: Option<Arc<crate::language::lezer::session::UnitPrefix>>,
}

impl WastUnitSyntax {
    fn from_tree(
        language: WastLanguage,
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
            prefix: None,
        }
    }

    /// The covered position in UTF-16 units. A token can extend past it.
    pub fn parsed_to(&self) -> usize {
        self.parsed_to
    }

    /// Whether the publication covers EOF, including a stopping token that reaches EOF.
    pub fn complete(&self) -> bool {
        self.complete
    }

    fn coverage(&self) -> (usize, bool) {
        (self.parsed_to, self.complete)
    }

    fn covers(&self, upto: usize) -> bool {
        upto <= self.parsed_to && (upto < self.text.len() || self.complete)
    }

    /// The active parser handle and its configured node rows.
    pub fn language(&self) -> &WastLanguage {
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

impl FoldSyntax for WastUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for WastUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (self.complete || position <= self.tree.root().range().end).then_some(())?;
        unit_indent::indentation(self.tree(), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(self.tree(), position)
    }
}

pub(crate) fn wast_data_at_utf16(
    facet: &WastDataFacet,
    state: &StateContext<'_>,
    position: usize,
    side: f64,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    let base = facet.read_utf16(state)?;
    let value = state.field(&SYNTAX)?;
    let Some(syntax) = value
        .as_deref()
        .and_then(Option::as_deref)
        .and_then(|attachment| attachment.syntax.as_deref())
    else {
        return Ok(base);
    };
    let root = syntax.tree().root();
    wast_sublanguage_data_utf16(root, state, base, || {
        UnitNode::unmounted(root)
            .resolve_numeric_root(position, side)
            .syntax()
    })
}

pub(in crate::language) fn wast_sublanguage_data_utf16<'a>(
    rule_root: SyntaxNode<'_>,
    state: &StateContext<'_>,
    base: Vec<Arc<LanguageData>>,
    lookup: impl FnOnce() -> SyntaxNode<'a>,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    let Some(rules) = rule_root
        .prop(&UNIT_SUBLANGUAGES)
        .filter(|rules| !rules.is_empty())
    else {
        return Ok(base);
    };
    let node = lookup();
    let Some(rule) = rules.iter().find(|rule| (rule.test)(node, state)) else {
        return Ok(base);
    };
    let mut data = rule.facet.read_utf16(state)?;
    if rule.mode == WastSublanguageMode::Extend {
        data.extend(base);
    }
    Ok(data)
}

/// Read synchronous or published lossless WAST syntax when WAST is active.
/// A viewport's private staged tree is not visible here.
pub fn wast_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<WastUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
