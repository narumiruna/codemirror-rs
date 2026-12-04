//! YAML front matter parsing and attachment with exact UTF-16 positions.

use std::{
    ops::Range,
    sync::{Arc, LazyLock, OnceLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        css::utf16::Options as CssOptions,
        lezer::{
            LanguageFacet, ParseError, SyntaxNode, SyntaxTree, unit_bracket_provider,
            unit_quote_provider,
        },
        unit_language,
        utf16::{FoldSyntax, IndentSyntax, fold_syntax_provider, indent_syntax_provider},
    },
    language_data::{YamlLanguage, yaml_language},
    utf16::{EditorState, Extension, Facet, StateContext, StateField, Text},
};

/// A nested tree and its range in the outer document. Its own node ranges
/// start at zero, including for an empty mount.
#[derive(Debug)]
pub struct FrontmatterMount {
    pub range: Range<usize>,
    pub tree: SyntaxTree,
}

impl FrontmatterMount {
    /// Read the effective data facet of this mounted parser's root.
    pub fn data_facet(&self) -> Option<&LanguageFacet> {
        self.tree.root().node_type()?.data_facet()
    }
}

/// The outer syntax and direct mounts of `yamlFrontmatter`. The trees are
/// separate; this type does not install a parser in an editor state.
#[derive(Debug)]
pub struct YamlUnitFrontmatter {
    pub wrapper: SyntaxTree,
    pub header: Option<FrontmatterMount>,
    pub body: Option<FrontmatterMount>,
}

impl YamlUnitFrontmatter {
    /// Parse stored breaks as one LF and preserve content units. Only the
    /// outer grammar's `FrontmatterContent` and `Body` are parsed as mounts.
    /// Pass a configured body parser that returns a tree with local ranges
    /// for the supplied input. It is also called for an empty body node.
    /// Nested parse errors use positions in the outer document.
    pub fn parse(
        text: &Text,
        content: impl FnOnce(&[u16]) -> Result<SyntaxTree, ParseError>,
    ) -> Result<Self, ParseError> {
        Self::parse_with_header(text, yaml_language(), content)
    }

    fn parse_with_header(
        text: &Text,
        header: &YamlLanguage,
        content: impl FnOnce(&[u16]) -> Result<SyntaxTree, ParseError>,
    ) -> Result<Self, ParseError> {
        let source = text.to_units();
        let wrapper = super::tree::parse_utf16(&source)?;
        let node = wrapper.root();
        let header = node
            .children()
            .find(|n| n.name() == "Frontmatter")
            .and_then(|n| n.children().find(|n| n.name() == "FrontmatterContent"))
            .map(|n| parse_mount(&source, n.range(), |input| header.parse_utf16(input)))
            .transpose()?;
        let body = node
            .children()
            .find(|n| n.name() == "Body")
            .map(|n| parse_mount(&source, n.range(), content))
            .transpose()?;
        Ok(Self {
            wrapper,
            header,
            body,
        })
    }

    pub(crate) fn mounts(&self) -> impl Iterator<Item = &FrontmatterMount> {
        [&self.header, &self.body].into_iter().flatten()
    }

    /// Resolve a direct mount at a UTF-16 position. At a nonempty mount's
    /// edge, `Before` enters at its end and `After` enters at its start.
    /// Empty mounts and positions in wrapper syntax do not contain a cursor.
    pub fn mount_at(&self, position: usize, side: Assoc) -> Option<&FrontmatterMount> {
        self.mounts().find(|mount| {
            let range = &mount.range;
            range.start < range.end
                && match side {
                    Assoc::Before => range.start < position && position <= range.end,
                    Assoc::After => range.start <= position && position < range.end,
                }
        })
    }

    // Completion uses a left-biased lookup and never enters the header.
    // The projected tree must cover exactly the body mount.
    pub(in crate::language) fn body_root_before(
        &self,
        position: usize,
        accepts: impl FnOnce(&FrontmatterMount) -> bool,
    ) -> Option<SyntaxNode<'_>> {
        let body = self.mount_at(position, Assoc::Before)?;
        if !std::ptr::eq(self.body.as_ref()?, body) || !accepts(body) {
            return None;
        }
        body.tree
            .root_at(body.range.start)
            .filter(|root| root.range() == body.range)
    }
}

type BodyParser = dyn Fn(&[u16]) -> Result<SyntaxTree, ParseError> + Send + Sync;

struct Parsers {
    header: YamlLanguage,
    content: Box<BodyParser>,
}

/// An installable YAML front matter wrapper. The content parser supplies the
/// body tree and its configured root facet. Clones share parser identity.
#[derive(Clone)]
pub struct YamlUnitFrontmatterLanguage(Arc<Parsers>);

impl YamlUnitFrontmatterLanguage {
    /// Use the stock YAML header parser.
    pub fn new(
        content: impl Fn(&[u16]) -> Result<SyntaxTree, ParseError> + Send + Sync + 'static,
    ) -> Self {
        Self::with_header(yaml_language().clone(), content)
    }

    /// Use this YAML header parser and its configured node properties.
    pub fn with_header(
        header: YamlLanguage,
        content: impl Fn(&[u16]) -> Result<SyntaxTree, ParseError> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Parsers {
            header,
            content: Box::new(content),
        }))
    }

    /// Track syntax, positional root data, highlights, and direct-mount folds
    /// in the winning wrapper. Indentation uses the direct mounts' LR rules
    /// with absolute UTF-16 positions. A separately installed bracket input
    /// handler can use the mounted syntax for quote decisions.
    ///
    /// Bracket queries use marked siblings and compare node types for plain
    /// candidates. A plain pair can cross mounts when both share a node type.
    /// Results use document UTF-16 positions.
    ///
    /// Parser errors reject the transaction without publishing a new tree.
    pub fn extension(&self) -> Extension {
        static METADATA: LazyLock<Extension> = LazyLock::new(unit_language::metadata_provider);
        static FOLDS: LazyLock<Extension> = LazyLock::new(|| {
            fold_syntax_provider(|state| {
                yaml_frontmatter_syntax_utf16(state)
                    .expect("resolved YAML front matter unit syntax")
                    .map(|syntax| syntax as Arc<dyn FoldSyntax>)
            })
        });
        static INDENTATION: LazyLock<Extension> = LazyLock::new(|| {
            indent_syntax_provider(|state| {
                yaml_frontmatter_syntax_utf16(state)
                    .expect("resolved YAML front matter unit syntax")
                    .map(|syntax| syntax as Arc<dyn IndentSyntax>)
            })
        });
        Extension::group([
            unit_language::register_frontmatter(),
            PARSER.of(self.0.clone()),
            METADATA.clone(),
            FOLDS.clone(),
            INDENTATION.clone(),
            unit_bracket_provider(),
            unit_quote_provider(),
        ])
    }
}

pub(in crate::language) fn unit_syntax_field() -> Extension {
    (&*ATTACHED).into()
}

static PARSER: LazyLock<Facet<Arc<Parsers>, Option<Arc<Parsers>>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Arc<Parsers>]| inputs.first().map(|input| (*input).clone()))
});

pub(in crate::language) struct Attachment {
    parsers: Arc<Parsers>,
    pub(in crate::language) syntax: Arc<YamlUnitFrontmatter>,
    // The direct CSS body has no standalone CSS syntax field. Cache large
    // variable lists on the attachment that owns the mounted tree instead.
    pub(in crate::language) css_variables: OnceLock<CssOptions>,
}

fn active_parser(state: &StateContext<'_>) -> Result<Option<Arc<Parsers>>, ConfigurationError> {
    if unit_language::frontmatter_is_active(state)? {
        Ok(state.facet(&PARSER)?.as_ref().clone())
    } else {
        Ok(None)
    }
}

fn parse_attached(
    text: &Text,
    parsers: Arc<Parsers>,
) -> Result<Arc<Attachment>, ConfigurationError> {
    let syntax = YamlUnitFrontmatter::parse_with_header(text, &parsers.header, &*parsers.content)
        .map_err(ConfigurationError::StrictSyntax)?;
    Ok(Arc::new(Attachment {
        parsers,
        syntax: Arc::new(syntax),
        css_variables: OnceLock::new(),
    }))
}

static ATTACHED: LazyLock<StateField<Option<Arc<Attachment>>>> = LazyLock::new(|| {
    StateField::new(
        |state| {
            active_parser(state)?
                .map(|parsers| parse_attached(state.text(), parsers))
                .transpose()
        },
        |old: &Option<Arc<Attachment>>, update| {
            let state = update.state();
            let Some(parsers) = active_parser(state)? else {
                return Ok(None);
            };
            if update.changes().is_empty()
                && old
                    .as_ref()
                    .is_some_and(|old| Arc::ptr_eq(&old.parsers, &parsers))
            {
                return Ok(old.clone());
            }
            parse_attached(state.text(), parsers).map(Some)
        },
    )
});

/// Read the retained wrapper and its direct mounts, if this attachment won.
pub fn yaml_frontmatter_syntax_utf16(
    state: &EditorState,
) -> Result<Option<Arc<YamlUnitFrontmatter>>, ConfigurationError> {
    Ok(state
        .field(&ATTACHED)?
        .and_then(|value| value.as_ref().as_ref().map(|a| a.syntax.clone())))
}

pub(in crate::language) fn attachment(
    state: &EditorState,
) -> Result<Option<Arc<Attachment>>, ConfigurationError> {
    Ok(state
        .field(&ATTACHED)?
        .and_then(|value| value.as_ref().clone()))
}

pub(crate) fn data_at(
    state: &StateContext<'_>,
    position: usize,
    side: Assoc,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    let value = state.field(&ATTACHED)?;
    let facet = value
        .as_deref()
        .and_then(Option::as_ref)
        .and_then(|a| a.syntax.mount_at(position, side))
        .and_then(FrontmatterMount::data_facet);
    facet.map_or_else(|| Ok(Vec::new()), |facet| facet.read_utf16(state))
}

fn parse_mount(
    source: &[u16],
    range: Range<usize>,
    parse: impl FnOnce(&[u16]) -> Result<SyntaxTree, ParseError>,
) -> Result<FrontmatterMount, ParseError> {
    let tree =
        parse(&source[range.clone()]).map_err(|error| error.map_offset(|pos| range.start + pos))?;
    Ok(FrontmatterMount { range, tree })
}
