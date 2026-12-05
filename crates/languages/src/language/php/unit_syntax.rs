use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use codemirror_autocomplete::autocomplete::brackets::utf16::CloseBracketData;
use codemirror_commands::utf16::CommentTokens;

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        lezer::{
            LanguageFacet, NodeType, SyntaxTree, UnitNode, fold_unit_node, unit_bracket_provider,
            unit_indent, unit_quote_provider,
        },
        unit_language,
        utf16::{
            FoldSyntax, IndentContext, IndentSyntax, fold_syntax_provider, indent_syntax_provider,
        },
    },
    language_data::NativeLanguage,
    utf16::{EditorState, Extension, Facet, StateContext, StateField, Text},
};

use super::{
    BLOCK_COMMENT, LINE_COMMENT, PhpLanguage, PhpUnitHtml, STRING_PREFIXES, WORD_CHARS,
    unit_rows::trim_space,
};

const KIND: NativeLanguage = NativeLanguage::Php;

static ACTIVE: LazyLock<Facet<PhpLanguage, Option<PhpLanguage>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&PhpLanguage]| inputs.first().map(|value| (**value).clone()))
});

static SYNTAX: LazyLock<StateField<Option<Arc<PhpUnitSyntax>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active(state)?
                .map(|language| PhpUnitSyntax::parse(language, state.text()))
                .transpose()
        },
        |previous: &Option<Arc<PhpUnitSyntax>>, update| {
            let state = update.state();
            let Some(language) = active(state)? else {
                return Ok(None);
            };
            if update.changes().is_empty()
                && let Some(previous) = previous
                && previous.language.same_configuration(&language)
            {
                return Ok(Some(previous.clone()));
            }
            PhpUnitSyntax::parse(language, state.text()).map(Some)
        },
    )
});

fn active(state: &StateContext<'_>) -> Result<Option<PhpLanguage>, ConfigurationError> {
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
    language: PhpLanguage,
    root_data: Option<&LanguageFacet>,
    metadata: Extension,
) -> Extension {
    static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
        fold_syntax_provider(|state| {
            php_syntax_utf16(state)
                .expect("resolved PHP unit syntax")
                .map(|syntax| syntax as Arc<dyn FoldSyntax>)
        })
    });
    static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
        indent_syntax_provider(|state| {
            php_syntax_utf16(state)
                .expect("resolved PHP unit syntax")
                .map(|syntax| syntax as Arc<dyn IndentSyntax>)
        })
    });
    Extension::group([
        unit_language::register(KIND, root_data),
        ACTIVE.of(language),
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
        .with("wordChars", units(WORD_CHARS))
        .with("indentOnInput", indent_on_input as fn(&[u16]) -> bool)
        .with(
            "closeBrackets",
            CloseBracketData {
                string_prefixes: STRING_PREFIXES.into_iter().map(units).collect(),
                ..Default::default()
            },
        )
}

fn indent_on_input(prefix: &[u16]) -> bool {
    let prefix = trim_space(prefix);
    [
        "case ",
        "default:",
        "endif",
        "endfor",
        "endforeach",
        "endswitch",
        "endwhile",
        "else",
        "elseif",
        "{",
        "}",
    ]
    .iter()
    .any(|trigger| prefix.iter().copied().eq(trigger.encode_utf16()))
}

/// Synchronous PHP syntax for one lossless editor snapshot.
/// Ranges count UTF-16 units, with one LF per stored break.
pub struct PhpUnitSyntax {
    language: PhpLanguage,
    text: Text,
    tree: SyntaxTree,
    html: Option<PhpUnitHtml>,
}

impl PhpUnitSyntax {
    fn parse(language: PhpLanguage, text: &Text) -> Result<Arc<Self>, ConfigurationError> {
        let units = text.to_units();
        let tree = language
            .parse_utf16(&units)
            .map_err(ConfigurationError::StrictSyntax)?;
        let html = if let Some(base) = language.html_base() {
            PhpUnitHtml::parse(&tree, text, &units, base)
                .map_err(ConfigurationError::StrictSyntax)?
        } else {
            None
        };
        Ok(Arc::new(Self {
            language,
            text: text.clone(),
            tree,
            html,
        }))
    }

    pub fn language(&self) -> &PhpLanguage {
        &self.language
    }

    /// The original stored lines, including all content units.
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The unmounted PHP tree in document coordinates.
    pub fn tree(&self) -> &SyntaxTree {
        &self.tree
    }

    /// The HTML overlay, if enabled and the template has nonempty text ranges.
    pub fn html(&self) -> Option<&PhpUnitHtml> {
        self.html.as_ref()
    }

    pub(in crate::language) fn data_facet_at(
        &self,
        position: usize,
        side: Assoc,
    ) -> Option<&LanguageFacet> {
        match self
            .html()
            .filter(|html| html.contains(position, Some(side)))
        {
            Some(html) => html.0.data_facet_at(position, side),
            None => self.tree.root().node_type().and_then(NodeType::data_facet),
        }
    }

    pub(in crate::language) fn data_at(
        &self,
        state: &StateContext<'_>,
        position: usize,
        side: Assoc,
    ) -> Result<Vec<Arc<crate::LanguageData>>, ConfigurationError> {
        if let Some(html) = self
            .html()
            .filter(|html| html.contains(position, Some(side)))
        {
            return html.0.data_at(state, position, side);
        }
        match self.tree.root().node_type().and_then(NodeType::data_facet) {
            Some(facet) => facet.read_utf16(state),
            None => Ok(Vec::new()),
        }
    }
}

impl FoldSyntax for PhpUnitSyntax {
    fn foldable(&self, state: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
        fold_unit_node(UnitNode::php(self), state, line, true, self.text.len())
    }
}

impl IndentSyntax for PhpUnitSyntax {
    fn indentation(&self, context: &IndentContext<'_>, position: usize) -> Option<usize> {
        unit_indent::indent_node(UnitNode::php(self), context, position)
    }

    fn bracket_gap(&self, position: usize) -> Option<Range<usize>> {
        unit_indent::node_bracket_gap(UnitNode::php(self), position)
    }
}

/// Read the synchronous snapshot if PHP is the active unit language. Does not parse.
pub fn php_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<PhpUnitSyntax>>, ConfigurationError> {
    syntax_in_context(&state.context())
}

pub(in crate::language) fn syntax_in_context(
    state: &StateContext<'_>,
) -> Result<Option<Arc<PhpUnitSyntax>>, ConfigurationError> {
    Ok(state
        .field(&SYNTAX)?
        .and_then(|value| value.as_ref().clone()))
}
