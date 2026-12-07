use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        lezer::{
            LrUnitIndentContext, SyntaxNode, SyntaxTree, fold_unit_tree, unit_bracket_provider,
            unit_indent, unit_quote_provider,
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
    language_data::{NativeLanguage, YamlLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

const KIND: NativeLanguage = NativeLanguage::Yaml;

mod viewport;
pub use viewport::{
    YamlUnitClockScheduler, YamlUnitIdleClock, YamlUnitIdleStep, YamlUnitIdleWork,
    YamlUnitScheduler, YamlUnitViewport, YamlUnitViewportError,
};

use crate::language::lezer::{
    LrParseOutput, PrefixBudget,
    timed::{Timed, TimedLanguage},
};

impl TimedLanguage for YamlLanguage {
    type Syntax = YamlUnitSyntax;
    type Job = super::YamlUnitParseJob;

    fn job(&self, units: Vec<u16>) -> Self::Job {
        self.physical_job(units)
    }

    fn snapshot(&self, text: &Text, out: LrParseOutput) -> Self::Syntax {
        YamlUnitSyntax::from_tree(self.clone(), text, out.tree, out.parsed_to, out.complete)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum YamlUnitMode {
    Direct,
    ColdViewport,
    TimedViewport(PrefixBudget),
    StockViewport { edit_rounds: NonZeroUsize },
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveYaml {
    language: YamlLanguage,
    mode: YamlUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveYaml, Option<ActiveYaml>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveYaml]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<YamlUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

struct Attachment {
    timed: Option<Arc<Timed<YamlLanguage>>>,
    active: ActiveYaml,
    syntax: Option<Arc<YamlUnitSyntax>>,
    revision: Option<Arc<Revision>>,
}

impl Attachment {
    fn new(active: ActiveYaml, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        if let YamlUnitMode::TimedViewport(budget) = &active.mode {
            let timed = Timed::initial(active.language.clone(), text, budget)?;
            return Ok(Arc::new(Self {
                syntax: timed.ready(),
                active,
                revision: Some(Arc::new(Revision::new(true))),
                timed: Some(timed),
            }));
        }
        let (syntax, revision) = match active.mode {
            YamlUnitMode::Direct => {
                let tree = active
                    .language
                    .parse_utf16(&text.to_units())
                    .map_err(ConfigurationError::StrictSyntax)?;
                let syntax = YamlUnitSyntax::from_tree(
                    active.language.clone(),
                    text,
                    tree,
                    text.len(),
                    true,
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
        }))
    }
}

fn active(state: &StateContext<'_>) -> Result<Option<ActiveYaml>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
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
            if let (Some(cx), Some(revision), YamlUnitMode::TimedViewport(budget)) =
                (&previous.timed, &previous.revision, &active.mode)
            {
                let Some(next) = cx.update(
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    &PUBLISH,
                    budget,
                    YamlUnitSyntax::coverage,
                )?
                else {
                    return Ok(Some(previous.clone()));
                };
                return Ok(Some(Arc::new(Attachment {
                    active,
                    syntax: next.syntax,
                    revision: Some(next.revision),
                    timed: Some(next.context),
                })));
            }
            if !update.changes().is_empty() {
                return match &previous.revision {
                    Some(revision) => Ok(Some(Arc::new(Attachment {
                        timed: None,
                        syntax: viewport::edit_prefix(
                            &active,
                            state.text(),
                            revision.edit_target(
                                update.changes(),
                                previous.syntax.as_ref().map_or(0, |s| s.parsed_to()),
                            ),
                        )?,
                        active,
                        revision: Some(revision.changed(update.changes())),
                    }))),
                    None => Attachment::new(active, state.text()).map(Some),
                };
            }
            if let Some(revision) = &previous.revision
                && let Some(syntax) = Publication::newest(
                    &PUBLISH,
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    YamlUnitSyntax::coverage,
                )
            {
                return Ok(Some(Arc::new(Attachment {
                    timed: None,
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

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_yaml_utf16(
    language: YamlLanguage,
    metadata: Extension,
    mode: YamlUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            yaml_syntax_utf16(state)
                .expect("resolved YAML unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            yaml_syntax_utf16(state)
                .expect("resolved YAML unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        })
    });
    let input = |mode| {
        ACTIVE.of(ActiveYaml {
            language: language.clone(),
            mode,
        })
    };
    Extension::group([
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(YamlUnitSyntax::tree),
            input(mode),
            input(YamlUnitMode::Direct),
        ),
        metadata,
        FOLDS.clone(),
        INDENTATION.clone(),
        unit_bracket_provider(),
        unit_quote_provider(),
    ])
}

pub(super) fn stock_data() -> LanguageData {
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: Some(super::LINE_COMMENT.encode_utf16().collect()),
                block: None,
            },
        )
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    matches!(prefix.split_last(), Some((0x5d | 0x7d, start)) if start.iter().copied().all(is_indent_whitespace))
}

/// Synchronous or published YAML syntax for one lossless editor snapshot.
pub struct YamlUnitSyntax {
    language: YamlLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
}

impl YamlUnitSyntax {
    fn from_tree(
        language: YamlLanguage,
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

    /// Whether the live parser finished at the document's EOF.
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
    pub fn language(&self) -> &YamlLanguage {
        &self.language
    }

    /// The original structured text, including the stored line breaks.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The grammar tree in UTF-16 units, with one LF for each stored break.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for YamlUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for YamlUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (self.complete || position <= self.tree.root().range().end).then_some(())?;
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

pub(super) fn fold_block(node: SyntaxNode<'_>, state: &EditorState) -> Option<Range<usize>> {
    let range = node.range();
    let start = state.text().line_at(range.start)?.range.end;
    (start < range.end).then_some(start..range.end)
}

pub(super) fn indent_flow(cx: &LrUnitIndentContext<'_, '_>, closer: u16) -> Option<usize> {
    let node = cx.node();
    // An implicit flow pair may start with a key rather than a delimiter.
    let open = node
        .children()
        .find(|child| child.range().end > node.range().start)?;
    let after = cx.context().text_after_pos(cx.position(), Assoc::After)?;
    let closed = after.into_iter().find(|&unit| !is_indent_whitespace(unit)) == Some(closer);
    cx.delimited_indent(open, closed)
}

pub(super) fn indent_stream(cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
    let context = cx.context();
    let at = cx.position();
    // Unlike the strategy lookup, Stream inspects the syntax to the left,
    // including nonempty nodes that end exactly at the query position.
    let path: Vec<_> = std::iter::successors(Some(cx.node()), |node| {
        node.children().find(|child| {
            let range = child.range();
            range.start < at && at <= range.end
        })
    })
    .collect();
    super::service_node::stream_indentation(
        path.into_iter()
            .rev()
            .map(|node| (node.name(), node.range(), node)),
        at,
        context.unit(),
        |node| Some(node.children().next()?.range().start),
        |at| context.column(at, Assoc::After),
        |at| context.line_indent(at, Assoc::After),
        |node| cx.base_indent_for(node),
    )
}

/// Read synchronous or published lossless syntax for the winning YAML attachment.
/// A viewport's private staged tree is not visible here.
pub fn yaml_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<YamlUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
