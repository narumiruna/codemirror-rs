use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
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

use super::{BLOCK_COMMENT, CLOSE_BRACKETS, LINE_COMMENT};

const KIND: NativeLanguage = NativeLanguage::Go;

mod viewport;
pub use viewport::{
    GoUnitClockScheduler, GoUnitIdleClock, GoUnitIdleStep, GoUnitIdleWork, GoUnitScheduler,
    GoUnitViewport, GoUnitViewportError,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoUnitMode {
    Direct,
    ColdViewport,
    StockViewport { edit_rounds: NonZeroUsize },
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

struct Attachment {
    active: ActiveGo,
    syntax: Option<Arc<GoUnitSyntax>>,
    revision: Option<Arc<Revision>>,
}

impl Attachment {
    fn new(active: ActiveGo, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let (syntax, revision) = match active.mode {
            GoUnitMode::Direct => {
                let tree = active
                    .language
                    .parse_utf16(&text.to_units())
                    .map_err(ConfigurationError::StrictSyntax)?;
                let syntax =
                    GoUnitSyntax::from_tree(active.language.clone(), text, tree, text.len(), true);
                (Some(Arc::new(syntax)), None)
            }
            _ => (
                viewport::initial_prefix(&active, text)?,
                Some(Arc::new(Revision::default())),
            ),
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
            let Some(previous) = previous
                .as_ref()
                .filter(|previous| previous.active == active)
            else {
                return Attachment::new(active, state.text()).map(Some);
            };
            if !update.changes().is_empty() {
                return match &previous.revision {
                    Some(revision) => Ok(Some(Arc::new(Attachment {
                        syntax: viewport::edit_prefix(&active, state.text())?,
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
                    GoUnitSyntax::coverage,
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
    Extension::group([
        unit_language::register_published(KIND, &SYNTAX, |value| {
            value.syntax.as_deref().map(GoUnitSyntax::tree)
        }),
        ACTIVE.of(ActiveGo { language, mode }),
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
}

impl GoUnitSyntax {
    fn from_tree(
        language: GoLanguage,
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
