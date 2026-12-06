use std::{
    num::NonZeroUsize,
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_commands::utf16::CommentTokens;

use crate::{
    ConfigurationError, LanguageData,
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
    language_data::{JavaLanguage, NativeLanguage},
    utf16::{EditorState, Extension, Facet, StateContext, StateEffectType, StateField, Text},
};

use super::{BLOCK_COMMENT, LINE_COMMENT};

const KIND: NativeLanguage = NativeLanguage::Java;

mod viewport;
pub use viewport::{
    JavaUnitClockScheduler, JavaUnitIdleClock, JavaUnitIdleStep, JavaUnitIdleWork,
    JavaUnitViewport, JavaUnitViewportError,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JavaUnitMode {
    Direct,
    ManualViewport,
    StockViewport { edit_rounds: NonZeroUsize },
}

#[derive(Clone, PartialEq, Eq)]
struct ActiveJava {
    language: JavaLanguage,
    mode: JavaUnitMode,
}

static ACTIVE: LazyLock<Facet<ActiveJava, Option<ActiveJava>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&ActiveJava]| inputs.first().map(|value| (**value).clone()))
});

static PUBLISH: LazyLock<StateEffectType<Publication<JavaUnitSyntax>>> =
    LazyLock::new(Publication::effect_type);

struct Attachment {
    active: ActiveJava,
    syntax: Option<Arc<JavaUnitSyntax>>,
    revision: Option<Arc<Revision>>,
}

impl Attachment {
    fn new(active: ActiveJava, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let (syntax, revision) = match active.mode {
            JavaUnitMode::Direct => {
                let tree = active
                    .language
                    .parse_utf16(&text.to_units())
                    .map_err(ConfigurationError::StrictSyntax)?;
                let syntax = JavaUnitSyntax::from_tree(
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
                    JavaUnitSyntax::coverage,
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

fn active(state: &StateContext<'_>) -> Result<Option<ActiveJava>, ConfigurationError> {
    if unit_language::is_active(state, KIND)? {
        Ok(state.facet(&ACTIVE)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*SYNTAX).into()
}

pub(crate) fn install_java_utf16(
    language: JavaLanguage,
    metadata: Extension,
    mode: JavaUnitMode,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            java_syntax_utf16(state)
                .expect("resolved Java unit syntax")
                .map(|snapshot| snapshot as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            java_syntax_utf16(state)
                .expect("resolved Java unit syntax")
                .map(|snapshot| snapshot as Arc<dyn IndentSyntax>)
        })
    });
    Extension::group([
        unit_language::register_published(KIND, &SYNTAX, |value| {
            value.syntax.as_deref().map(JavaUnitSyntax::tree)
        }),
        ACTIVE.of(ActiveJava { language, mode }),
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
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
}

fn indent_on_input(prefix: &[u16]) -> bool {
    let after_space = prefix
        .iter()
        .copied()
        .skip_while(|&unit| is_indent_whitespace(unit));
    [b"case ".as_slice(), b"default:", b"{", b"}"]
        .into_iter()
        .any(|token| after_space.clone().eq(token.iter().copied().map(u16::from)))
}

/// Java syntax for one lossless editor snapshot.
/// Ranges count exact UTF-16 units, including one LF per stored break.
pub struct JavaUnitSyntax {
    language: JavaLanguage,
    text: Text,
    tree: SyntaxTree,
    parsed_to: usize,
    complete: bool,
}

impl JavaUnitSyntax {
    fn from_tree(
        language: JavaLanguage,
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
    pub fn language(&self) -> &JavaLanguage {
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

impl FoldSyntax for JavaUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_tree(&self.tree, state, line, self.complete, self.text.len())
    }
}

impl IndentSyntax for JavaUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        (position <= self.tree.root().range().end).then_some(())?;
        unit_indent::indentation(&self.tree, context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::bracket_gap(&self.tree, position)
    }
}

/// Read synchronous or published syntax if Java is the active unit language.
/// This does not parse or return staged trees or trees mounted in another language.
pub fn java_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<JavaUnitSyntax>>, ConfigurationError> {
    Ok(attachment(state)?.and_then(|value| value.syntax.clone()))
}
