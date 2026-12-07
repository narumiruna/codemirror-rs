use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;
use codemirror_syntax::session::PhysicalFragments;

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        lezer::{
            LrUnitIndentContext, SyntaxTree, fold_unit_tree, unit_bracket_provider, unit_indent,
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
    language_data::{NativeLanguage, XmlLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

mod viewport;
pub use viewport::{
    XmlUnitClockScheduler, XmlUnitIdleClock, XmlUnitIdleStep, XmlUnitIdleWork, XmlUnitScheduler,
    XmlUnitViewport, XmlUnitViewportError,
};

const KIND: NativeLanguage = NativeLanguage::Xml;

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum XmlUnitMode {
    Direct,
    ColdViewport,
    StockViewport(PrefixBudget),
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveXml {
    language: XmlLanguage,
    mode: XmlUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveXml, Option<ActiveXml>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveXml]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<XmlUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

use crate::language::lezer::{
    LrParseOutput, LrUnitParseJob, PrefixBudget,
    timed::{Timed, TimedLanguage},
};

impl TimedLanguage for XmlLanguage {
    type Syntax = XmlUnitSyntax;
    type Job = LrUnitParseJob;
    fn job(&self, units: Vec<u16>) -> LrUnitParseJob {
        self.parse_job_utf16(units).0
    }
    fn snapshot(&self, text: &Text, out: LrParseOutput) -> Self::Syntax {
        XmlUnitSyntax::from_tree(self.clone(), text, out.tree, out.parsed_to, out.complete)
    }
}

struct Attachment {
    timed: Option<Arc<Timed<XmlLanguage>>>,
    active: ActiveXml,
    syntax: Option<Arc<XmlUnitSyntax>>,
    revision: Option<Arc<Revision>>,
    physical: PhysicalFragments,
}

impl Attachment {
    fn new(active: ActiveXml, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        if let XmlUnitMode::StockViewport(budget @ PrefixBudget::Timed(_)) = &active.mode {
            let timed = Timed::initial(active.language.clone(), text, budget)?;
            return Ok(Arc::new(Self {
                syntax: timed.ready(),
                active,
                revision: Some(Arc::new(Revision::new(true))),
                physical: PhysicalFragments::default(),
                timed: Some(timed),
            }));
        }
        let (syntax, revision) = match active.mode {
            XmlUnitMode::Direct => {
                let tree = active
                    .language
                    .parse_utf16(&text.to_units())
                    .map_err(ConfigurationError::StrictSyntax)?;
                let syntax =
                    XmlUnitSyntax::from_tree(active.language.clone(), text, tree, text.len(), true);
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
            physical: syntax
                .as_ref()
                .map_or_else(PhysicalFragments::default, |s| {
                    PhysicalFragments::default().add_tree(s.tree.raw())
                }),
            syntax,
            revision,
        }))
    }
}

fn active(state: &StateContext<'_>) -> Result<Option<ActiveXml>, ConfigurationError> {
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
            if let (Some(cx), Some(revision), XmlUnitMode::StockViewport(budget)) =
                (&previous.timed, &previous.revision, &active.mode)
            {
                let Some(next) = cx.update(
                    revision,
                    previous.syntax.as_ref(),
                    update,
                    &PUBLISH,
                    budget,
                    XmlUnitSyntax::coverage,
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
                                previous.syntax.as_ref().map_or(0, |s| s.parsed_to()),
                            ),
                            &mapped,
                        )?;
                        Ok(Some(Arc::new(Attachment {
                            timed: None,
                            active,
                            physical: syntax
                                .as_ref()
                                .map(|s| mapped.add_tree(s.tree.raw()))
                                .unwrap_or(mapped),
                            syntax,
                            revision: Some(revision.changed(update.changes())),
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
                    XmlUnitSyntax::coverage,
                )
            {
                return Ok(Some(Arc::new(Attachment {
                    timed: None,
                    active,
                    syntax: Some(syntax.clone()),
                    physical: previous.physical.add_tree(syntax.tree.raw()),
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

pub(crate) fn install_xml_utf16(
    language: XmlLanguage,
    metadata: Extension,
    mode: XmlUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            xml_syntax_utf16(state)
                .expect("resolved XML unit syntax")
                .map(|snapshot| snapshot as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            xml_syntax_utf16(state)
                .expect("resolved XML unit syntax")
                .map(|snapshot| snapshot as Arc<dyn IndentSyntax>)
        })
    });
    let input = |mode| {
        ACTIVE.of(ActiveXml {
            language: language.clone(),
            mode,
        })
    };
    Extension::group([
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(XmlUnitSyntax::tree),
            input(mode),
            input(XmlUnitMode::Direct),
        ),
        metadata,
        FOLDS.clone(),
        INDENTATION.clone(),
        unit_bracket_provider(),
    ])
}

pub(super) fn stock_data() -> LanguageData {
    let (open, close) = super::BLOCK_COMMENT;
    LanguageData::default()
        .with(
            "commentTokens",
            CommentTokens {
                line: None,
                block: Some((
                    open.encode_utf16().collect(),
                    close.encode_utf16().collect(),
                )),
            },
        )
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    prefix
        .strip_suffix(&[b'<' as u16, b'/' as u16])
        .is_some_and(|space| space.iter().copied().all(is_indent_whitespace))
}

/// Synchronous or staged XML syntax for one lossless editor snapshot.
pub struct XmlUnitSyntax {
    language: XmlLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
}

impl XmlUnitSyntax {
    fn from_tree(
        language: XmlLanguage,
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

    /// The active handle and its configured node rows.
    pub fn language(&self) -> &XmlLanguage {
        &self.language
    }

    /// The original structured text, with its stored line breaks intact.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The XML grammar tree, with ranges in UTF-16 units.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for XmlUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for XmlUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (position <= self.tree.root().range().end).then_some(())?;
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

pub(super) fn element_indentation(cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
    let context = cx.context();
    let indent = context.line_indent(cx.node().range().start, Assoc::After)?;
    let after = context.text_after_pos(cx.position(), Assoc::After)?;
    let mut content = after
        .into_iter()
        .skip_while(|&unit| is_indent_whitespace(unit));
    let closed = content.next() == Some(u16::from(b'<')) && content.next() == Some(u16::from(b'/'));
    Some(indent.saturating_add(if closed { 0 } else { context.unit() }))
}

pub(super) fn tag_indentation(cx: &LrUnitIndentContext<'_, '_>) -> Option<usize> {
    let context = cx.context();
    let column = context.column(cx.node().range().start, Assoc::After)?;
    usize::try_from(column + context.unit() as i128).ok()
}

/// Read synchronous or published lossless syntax for the winning XML attachment.
/// A viewport's private stage is not visible here.
pub fn xml_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<XmlUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}

pub(super) fn manual_viewport_xml_language(
    state: &EditorState,
) -> Result<Option<XmlLanguage>, ConfigurationError> {
    Ok(attachment(state)?
        .filter(|value| value.active.mode == XmlUnitMode::ColdViewport)
        .map(|value| value.active.language.clone()))
}

pub(super) fn synchronous_xml_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<XmlUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?
        .filter(|value| value.revision.is_none())
        .and_then(|value| value.syntax.clone()))
}
