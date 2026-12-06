use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    ConfigurationError, LanguageData,
    language::{
        lezer::unit_indent,
        lezer::{SyntaxTree, fold_unit_tree, unit_bracket_provider, unit_quote_provider},
        unit_language::{self, viewport::Revision},
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
            is_indent_whitespace,
        },
    },
    language_data::{LezerLanguage, NativeLanguage},
    utf16::{ChangeDesc, EditorState, Extension, Facet, StateContext, StateField, Text},
};

use super::{BLOCK_COMMENT, LINE_COMMENT};

const KIND: NativeLanguage = NativeLanguage::LezerGrammar;

mod viewport;
pub use viewport::{
    LezerUnitClockScheduler, LezerUnitIdleClock, LezerUnitIdleStep, LezerUnitIdleWork,
    LezerUnitScheduler, LezerUnitViewport, LezerUnitViewportError,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LezerUnitMode {
    Direct,
    ColdViewport,
    StockViewport { edit_rounds: NonZeroUsize },
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveLezer {
    language: LezerLanguage,
    mode: LezerUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveLezer, Option<ActiveLezer>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveLezer]| inputs.first().map(|value| (**value).clone()))
});

struct Attachment {
    active: ActiveLezer,
    syntax: Option<Arc<LezerUnitSyntax>>,
    revision: Option<Arc<Revision>>,
}

impl Attachment {
    fn new(
        active: ActiveLezer,
        text: &Text,
        previous: Option<(&LezerUnitSyntax, &ChangeDesc)>,
    ) -> Result<Arc<Self>, ConfigurationError> {
        let (syntax, revision) = match active.mode {
            LezerUnitMode::Direct => {
                let tree = active
                    .language
                    .parse_utf16_attachment(
                        text,
                        previous.map(|(old, changes)| (&old.tree, &old.text, changes)),
                    )
                    .map_err(ConfigurationError::StrictSyntax)?;
                let syntax = LezerUnitSyntax::from_tree(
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
                .map(|active| Attachment::new(active, state.text(), None))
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
                return Attachment::new(active, state.text(), None).map(Some);
            };
            if let Some(revision) = &previous.revision {
                return viewport::update(previous, revision, update).map(Some);
            }
            if update.changes().is_empty() {
                return Ok(Some(previous.clone()));
            }
            let old = previous
                .syntax
                .as_deref()
                .expect("synchronous Lezer syntax");
            Attachment::new(active, state.text(), Some((old, update.changes()))).map(Some)
        },
    )
});

fn attachment(state: &EditorState) -> Result<Option<Arc<Attachment>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}

fn active(state: &StateContext<'_>) -> Result<Option<ActiveLezer>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_lezer_utf16(
    language: LezerLanguage,
    metadata: Extension,
    mode: LezerUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            lezer_syntax_utf16(state)
                .expect("resolved Lezer unit syntax")
                .map(|snapshot| snapshot as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            lezer_syntax_utf16(state)
                .expect("resolved Lezer unit syntax")
                .map(|snapshot| snapshot as Arc<dyn IndentSyntax>)
        })
    });
    Extension::group([
        unit_language::register_published(KIND, &SYNTAX, |value| {
            value.syntax.as_deref().map(LezerUnitSyntax::tree)
        }),
        ACTIVE.of(ActiveLezer { language, mode }),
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
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    matches!(prefix.split_last(), Some((125, start)) if start.iter().copied().all(is_indent_whitespace))
}

/// Synchronous or published Lezer grammar syntax for one lossless editor snapshot.
/// Ranges count exact units, including one LF for each stored break.
pub struct LezerUnitSyntax {
    language: LezerLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
}

impl LezerUnitSyntax {
    fn from_tree(
        language: LezerLanguage,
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
    pub fn language(&self) -> &LezerLanguage {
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

impl FoldSyntax for LezerUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for LezerUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (position <= self.tree.root().range().end).then_some(())?;
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

/// Read synchronous or published lossless syntax, if Lezer grammar is active.
/// A viewport's private staged tree is not visible here.
pub fn lezer_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<LezerUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
