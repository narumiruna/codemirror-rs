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
    language_data::{CppLanguage, NativeLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{BLOCK_COMMENT, LINE_COMMENT, STRING_PREFIXES};

const KIND: NativeLanguage = NativeLanguage::Cpp;

mod viewport;
pub use viewport::{
    CppUnitClockScheduler, CppUnitIdleClock, CppUnitIdleStep, CppUnitIdleWork, CppUnitScheduler,
    CppUnitViewport, CppUnitViewportError,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CppUnitMode {
    Direct,
    ColdViewport,
    StockViewport { edit_rounds: NonZeroUsize },
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveCpp {
    language: CppLanguage,
    mode: CppUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveCpp, Option<ActiveCpp>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveCpp]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<CppUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

struct Attachment {
    active: ActiveCpp,
    syntax: Option<Arc<CppUnitSyntax>>,
    revision: Option<Arc<Revision>>,
}

impl Attachment {
    fn new(active: ActiveCpp, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let (syntax, revision) = match active.mode {
            CppUnitMode::Direct => {
                let tree = active
                    .language
                    .parse_utf16(&text.to_units())
                    .map_err(ConfigurationError::StrictSyntax)?;
                let syntax =
                    CppUnitSyntax::from_tree(active.language.clone(), text, tree, text.len(), true);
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
            let Some(previous) = previous.as_ref().filter(|old| old.active == active) else {
                return Attachment::new(active, state.text()).map(Some);
            };
            if !update.changes().is_empty() {
                return match &previous.revision {
                    Some(revision) => Ok(Some(Arc::new(Attachment {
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
                    CppUnitSyntax::coverage,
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

fn active(state: &StateContext<'_>) -> Result<Option<ActiveCpp>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_cpp_utf16(
    language: CppLanguage,
    metadata: Extension,
    mode: CppUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            cpp_syntax_utf16(state)
                .expect("resolved C++ unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            cpp_syntax_utf16(state)
                .expect("resolved C++ unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        })
    });
    let input = |mode| {
        ACTIVE.of(ActiveCpp {
            language: language.clone(),
            mode,
        })
    };
    Extension::group([
        unit_language::register_published(
            KIND,
            &SYNTAX,
            |value| value.syntax.as_deref().map(CppUnitSyntax::tree),
            input(mode),
            input(CppUnitMode::Direct),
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
    let start = prefix
        .iter()
        .take_while(|&&unit| is_indent_whitespace(unit))
        .count();
    ["case ", "default:", "{", "}"]
        .into_iter()
        .any(|trigger| trigger.encode_utf16().eq(prefix[start..].iter().copied()))
}

/// C and C++ syntax for one lossless editor snapshot.
/// Ranges count UTF-16 units, with one LF per stored break.
pub struct CppUnitSyntax {
    language: CppLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
}

impl CppUnitSyntax {
    fn from_tree(
        language: CppLanguage,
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
    pub fn language(&self) -> &CppLanguage {
        &self.language
    }

    /// The original stored lines, including all content units.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The C or C++ tree in document coordinates, possibly a partial tree.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }
}

impl FoldSyntax for CppUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for CppUnitSyntax {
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

/// Read synchronous or published syntax if C or C++ is the active unit
/// language. This does not parse or return private stages or mounted trees.
pub fn cpp_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<CppUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
