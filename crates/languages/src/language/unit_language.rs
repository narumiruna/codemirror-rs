use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

use crate::{
    Assoc, ConfigurationError, LanguageData,
    language::{
        angular::{self, angular_syntax_utf16},
        cpp::{self, CppUnitSyntax, cpp_syntax_utf16},
        css::{self, CssUnitSyntax, css_syntax_utf16},
        go::{self, GoUnitSyntax, go_syntax_utf16},
        html::{self, HtmlUnitSyntax, html_syntax_utf16},
        java::{self, JavaUnitSyntax, java_syntax_utf16},
        javascript::{self, JavascriptUnitSyntax, javascript_syntax_utf16},
        json::{self, JsonUnitSyntax, json_syntax_utf16},
        less::{self, LessUnitSyntax, less_syntax_utf16},
        lezer::{LanguageFacet, SyntaxTree},
        lezer_grammar::{self, LezerUnitSyntax, lezer_syntax_utf16},
        markdown::{
            self, MarkdownDialect, MarkdownHtml, MarkdownUnitCodeSelection, MarkdownUnitSyntax,
        },
        php::{self, PhpUnitSyntax, php_syntax_utf16},
        python::{self, PythonUnitSyntax, python_syntax_utf16},
        rust::{self, RustUnitSyntax, rust_syntax_utf16},
        sass::{self, SassUnitSyntax, sass_syntax_utf16},
        sql::{self, SqlLanguage, SqlUnitSyntax, sql_syntax_utf16},
        template_units::{self, TemplateUnitSyntax},
        vue::{self, VueUnitSyntax, vue_syntax_utf16},
        wast::{self, WastUnitSyntax, wast_syntax_utf16},
        xml::{self, XmlUnitSyntax, xml_syntax_utf16},
        yaml::{
            self, YamlUnitSyntax, frontmatter_language::utf16 as frontmatter, yaml_syntax_utf16,
        },
    },
    language_data::NativeLanguage,
    utf16::{
        EditorState, Extension, Facet, StateContext, StateField, language_data_provider_with_side,
    },
};

pub(crate) mod viewport;

type PublishedRootData =
    dyn Fn(&StateContext<'_>) -> Result<Option<LanguageFacet>, ConfigurationError> + Send + Sync;

#[derive(Clone)]
enum RootData {
    Installed(Option<LanguageFacet>),
    Published(Arc<PublishedRootData>, Arc<NumberTreeReader>),
}

type NumberTreeReader =
    dyn Fn(&crate::utf16::numeric::EditorState) -> Option<&SyntaxTree> + Send + Sync;

impl RootData {
    fn read(&self, state: &StateContext<'_>) -> Result<Option<LanguageFacet>, ConfigurationError> {
        match self {
            Self::Installed(facet) => Ok(facet.clone()),
            Self::Published(read, _) => read(state),
        }
    }
}

fn markdown_data_facet_at(
    state: &StateContext<'_>,
    position: usize,
    side: Assoc,
) -> Result<Option<LanguageFacet>, ConfigurationError> {
    if let Some(syntax) = markdown::syntax_in_context(state)? {
        if let Some(overlay) = syntax.code_overlay_at(position, side) {
            return Ok(overlay.data_facet().cloned());
        }
        if let Ok(Some(overlay)) = syntax.html_overlay_at(position, side) {
            return Ok(overlay.html.data_facet_at(position, side).cloned());
        }
    }
    Ok(Some(markdown::markdown_data_facet_utf16().clone()))
}

fn markdown_metadata(
    state: &StateContext<'_>,
    position: usize,
    side: Option<Assoc>,
    numeric_side: f64,
) -> Result<Vec<Arc<LanguageData>>, ConfigurationError> {
    if let Some(syntax) = markdown::syntax_in_context(state)? {
        return syntax.metadata_at(state, position, side, numeric_side);
    }
    markdown::markdown_data_facet_utf16().read_utf16(state)
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct ActiveMarkdown {
    pub dialect: MarkdownDialect,
    pub html: Option<MarkdownHtml>,
    pub code: Option<MarkdownUnitCodeSelection>,
}

#[derive(Clone)]
enum UnitLanguage {
    Native {
        kind: NativeLanguage,
        root_data: RootData,
    },
    Markdown(ActiveMarkdown),
    Foreign(StateField<Option<Arc<SyntaxTree>>>),
    Sql(SqlLanguage, bool),
    Frontmatter,
}

static ACTIVE: LazyLock<Facet<UnitLanguage, Option<UnitLanguage>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&UnitLanguage]| inputs.first().map(|value| (**value).clone()))
});

/// Whether a parser is registered in this Number snapshot. This checks only
/// the active facet, without advancing or publishing any parser work.
pub fn has_number_language(
    state: &crate::utf16::numeric::EditorState,
) -> Result<bool, ConfigurationError> {
    Ok(state.facet(&ACTIVE)?.is_some())
}

/// Use only the winning parser's published field. A registration without
/// a Number reader cannot be treated as the empty tree.
pub(super) fn number_tree(
    state: &crate::utf16::numeric::EditorState,
) -> Result<Option<&SyntaxTree>, crate::EditError> {
    match state.facet(&ACTIVE)?.as_ref() {
        None => Ok(None),
        Some(UnitLanguage::Native {
            root_data: RootData::Published(_, reader),
            ..
        }) => Ok(reader(state)),
        _ => Err(crate::EditError::InvalidSelection),
    }
}

/// Install alongside the grammar's parser input, at the same precedence.
pub(crate) fn register(
    kind: NativeLanguage,
    root_data: Option<&LanguageFacet>,
    input: Extension,
) -> Extension {
    register_unit_language(
        UnitLanguage::Native {
            kind,
            root_data: RootData::Installed(root_data.cloned()),
        },
        input,
        None,
    )
}

/// A stock template worker uses a direct parser in independent documents.
pub(super) fn register_direct_input(
    kind: NativeLanguage,
    root_data: Option<&LanguageFacet>,
    input: Extension,
    direct: Extension,
) -> Extension {
    register_unit_language(
        UnitLanguage::Native {
            kind,
            root_data: RootData::Installed(root_data.cloned()),
        },
        input,
        Some(direct),
    )
}

/// Read root data from the winning parser's state field, not its private worker.
pub(super) fn register_published<T: Send + Sync + 'static>(
    kind: NativeLanguage,
    field: &'static StateField<Option<Arc<T>>>,
    tree: fn(&T) -> Option<&SyntaxTree>,
    input: Extension,
    direct_input: Extension,
) -> Extension {
    register_unit_language(
        UnitLanguage::Native {
            kind,
            root_data: RootData::Published(
                Arc::new(move |state| {
                    let value = state.field(field)?;
                    Ok(value
                        .as_deref()
                        .and_then(Option::as_deref)
                        .and_then(tree)
                        .and_then(|tree| tree.root().node_type()?.data_facet().cloned()))
                }),
                Arc::new(move |state| tree(state.field(&field.reader())?.as_deref()?)),
            ),
        },
        input,
        Some(direct_input),
    )
}

pub(super) fn register_markdown(parser: ActiveMarkdown) -> Extension {
    register_unit_language(UnitLanguage::Markdown(parser), Extension::default(), None)
}

pub(super) fn active_markdown(
    state: &StateContext<'_>,
) -> Result<Option<ActiveMarkdown>, ConfigurationError> {
    Ok(match state.facet(&ACTIVE)?.as_ref() {
        Some(UnitLanguage::Markdown(parser)) => Some(parser.clone()),
        _ => None,
    })
}

pub(super) fn register_sql(
    language: SqlLanguage,
    strict: bool,
    mode: Extension,
    direct: Extension,
) -> Extension {
    register_unit_language(UnitLanguage::Sql(language, strict), mode, Some(direct))
}

pub(super) fn active_sql(
    state: &StateContext<'_>,
) -> Result<Option<(SqlLanguage, bool)>, ConfigurationError> {
    Ok(match state.facet(&ACTIVE)?.as_ref() {
        Some(UnitLanguage::Sql(language, strict)) => Some((language.clone(), *strict)),
        _ => None,
    })
}

/// Register a field that publishes a caller's tree in document UTF-16 offsets.
/// Direct Go completion queries can read this tree without running the parser.
/// As with stock languages, the first parser in extension order wins. The field
/// must return `None` before publication and must not retain stale document ranges.
pub fn published_tree_extension_utf16(field: &StateField<Option<Arc<SyntaxTree>>>) -> Extension {
    register_unit_language(UnitLanguage::Foreign(field.clone()), field.into(), None)
}

pub(super) fn foreign_tree(
    state: &EditorState,
) -> Result<Option<Arc<SyntaxTree>>, ConfigurationError> {
    match state.facet(&ACTIVE)?.as_ref() {
        Some(UnitLanguage::Foreign(field)) => {
            Ok(state.field(field)?.and_then(|value| (*value).clone()))
        }
        _ => Ok(None),
    }
}

pub(crate) fn register_frontmatter(input: Extension) -> Extension {
    register_unit_language(UnitLanguage::Frontmatter, input, None)
}

// Only the winning parser and its direct input are used for an independent document.
// Never install editor services, viewport jobs, user fields, or the merge itself.
static INDEPENDENT: LazyLock<Facet<Extension, Option<Extension>>> = LazyLock::new(|| {
    Facet::new(|inputs: &[&Extension]| inputs.first().map(|value| (**value).clone()))
});

pub(super) fn independent_parser(
    state: &EditorState,
) -> Result<Option<Extension>, ConfigurationError> {
    Ok(state.facet(&INDEPENDENT)?.as_ref().clone())
}

fn register_unit_language(
    language: UnitLanguage,
    input: Extension,
    direct: Option<Extension>,
) -> Extension {
    // The pin shares its parse field across languages. Reserve every slot
    // so a language switch updates the winner on the edited text. Inactive
    // slots do not parse. A state without a language reserves no slots.
    static SYNTAX_FIELDS: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            super::template_mixed::attachment::field(),
            cpp::unit_syntax_field(),
            css::unit_syntax_field(),
            go::unit_syntax_field(),
            html::unit_syntax_field(),
            java::unit_syntax_field(),
            javascript::unit_syntax_field(),
            json::unit_syntax_field(),
            less::unit_syntax_field(),
            lezer_grammar::unit_syntax_field(),
            markdown::unit_syntax_field(),
            python::unit_syntax_field(),
            rust::unit_syntax_field(),
            sass::unit_syntax_field(),
            sql::unit_syntax_field(),
            wast::unit_syntax_field(),
            xml::unit_syntax_field(),
            yaml::unit_syntax_field(),
            frontmatter::unit_syntax_field(),
        ])
    });
    let parser = Extension::group([ACTIVE.of(language), SYNTAX_FIELDS.clone()]);
    let independent = Extension::group([parser.clone(), direct.unwrap_or_else(|| input.clone())]);
    Extension::group([parser, input, INDEPENDENT.of(independent)])
}

pub(crate) fn frontmatter_is_active(state: &StateContext<'_>) -> Result<bool, ConfigurationError> {
    Ok(matches!(
        state.facet(&ACTIVE)?.as_ref(),
        Some(UnitLanguage::Frontmatter)
    ))
}

pub(crate) fn is_active(
    state: &StateContext<'_>,
    kind: NativeLanguage,
) -> Result<bool, ConfigurationError> {
    Ok(match state.facet(&ACTIVE)?.as_ref() {
        Some(UnitLanguage::Native { kind: active, .. }) => *active == kind,
        Some(UnitLanguage::Markdown(_)) => kind == NativeLanguage::Markdown,
        _ => false,
    })
}

pub(crate) fn is_active_at(
    state: &EditorState,
    facet: &LanguageFacet,
    position: usize,
    side: Assoc,
) -> Result<bool, ConfigurationError> {
    if position > state.text().len() {
        return Ok(false);
    }
    Ok(match state.facet(&ACTIVE)?.as_ref() {
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Angular,
            ..
        }) => {
            angular_syntax_utf16(state)?
                .as_deref()
                .and_then(|syntax| syntax.data_facet_at(position, side))
                == Some(facet)
        }
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Html,
            ..
        }) => {
            html_syntax_utf16(state)?
                .as_deref()
                .and_then(|syntax| syntax.data_facet_at(position, side))
                == Some(facet)
        }
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Php,
            ..
        }) => {
            php_syntax_utf16(state)?
                .as_deref()
                .and_then(|syntax| syntax.data_facet_at(position, side))
                == Some(facet)
        }
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Vue,
            ..
        }) => {
            vue_syntax_utf16(state)?
                .as_deref()
                .and_then(|syntax| syntax.data_facet_at(position, side))
                == Some(facet)
        }
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Jinja | NativeLanguage::Liquid,
            ..
        }) => {
            template_units::syntax_utf16(state)?
                .as_deref()
                .and_then(|syntax| syntax.data_facet_at(position, side))
                == Some(facet)
        }
        Some(UnitLanguage::Native { root_data, .. }) => {
            root_data.read(&state.context())?.as_ref() == Some(facet)
        }
        Some(UnitLanguage::Markdown(_)) => {
            markdown_data_facet_at(&state.context(), position, side)?.as_ref() == Some(facet)
        }
        Some(UnitLanguage::Sql(language, _)) => language.effective_utf16_data() == Some(facet),
        Some(UnitLanguage::Frontmatter) => {
            frontmatter::yaml_frontmatter_syntax_utf16(state)?
                .as_deref()
                .and_then(|syntax| syntax.mount_at(position, side))
                .and_then(frontmatter::FrontmatterMount::data_facet)
                == Some(facet)
        }
        Some(UnitLanguage::Foreign(_)) | None => false,
    })
}

pub(crate) fn find_regions(
    state: &EditorState,
    kind: NativeLanguage,
    facet: &LanguageFacet,
) -> Result<Vec<Range<usize>>, ConfigurationError> {
    Ok(match state.facet(&ACTIVE)?.as_ref() {
        // The active handle still owns the whole document if its root facet changed.
        Some(UnitLanguage::Native { kind: active, .. })
            if *active == kind
                || matches!(
                    (active, kind),
                    (NativeLanguage::Javascript(_), NativeLanguage::Javascript(_))
                ) =>
        {
            std::iter::once(0..state.text().len()).collect()
        }
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Angular,
            ..
        }) => {
            if facet == html::html_language().data_facet() {
                std::iter::once(0..state.text().len()).collect()
            } else {
                angular_syntax_utf16(state)?.map_or_else(Vec::new, |syntax| {
                    html::mount_regions(syntax.host().mounts(), facet)
                })
            }
        }
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Html,
            ..
        }) => html_syntax_utf16(state)?.map_or_else(Vec::new, |syntax| {
            html::mount_regions(syntax.mounts(), facet)
        }),
        Some(UnitLanguage::Markdown(_)) if kind == NativeLanguage::Markdown => {
            std::iter::once(0..state.text().len()).collect()
        }
        Some(UnitLanguage::Markdown(_)) => markdown::markdown_syntax_utf16(state)?
            .as_deref()
            .map_or_else(Vec::new, |syntax| markdown_regions(syntax, facet)),
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Php,
            ..
        }) => php_syntax_utf16(state)?
            .as_deref()
            .and_then(PhpUnitSyntax::base_overlay)
            .map_or_else(Vec::new, |html| sparse_html_regions(&html.syntax, facet)),
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Jinja | NativeLanguage::Liquid,
            ..
        }) => template_units::syntax_utf16(state)?
            .as_deref()
            .and_then(TemplateUnitSyntax::base_overlay)
            .map_or_else(Vec::new, |html| sparse_html_regions(&html.syntax, facet)),
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Vue,
            ..
        }) if facet == html::html_language().data_facet() => {
            std::iter::once(0..state.text().len()).collect()
        }
        Some(UnitLanguage::Native {
            kind: NativeLanguage::Vue,
            ..
        }) => vue_syntax_utf16(state)?.map_or_else(Vec::new, |syntax| {
            html::mount_regions(syntax.host().mounts(), facet)
        }),
        Some(UnitLanguage::Frontmatter) => frontmatter::yaml_frontmatter_syntax_utf16(state)?
            .iter()
            .flat_map(|syntax| syntax.mounts())
            .filter(|mount| mount.data_facet() == Some(facet))
            .map(|mount| mount.range.clone())
            .collect(),
        _ => Vec::new(),
    })
}

fn sparse_html_regions(html: &html::SparseHtml, facet: &LanguageFacet) -> Vec<Range<usize>> {
    if html
        .tree
        .root()
        .node_type()
        .and_then(|row| row.data_facet())
        == Some(facet)
    {
        return html.ranges.clone();
    }
    html::mount_regions(&html.mounts, facet)
}

fn markdown_regions(syntax: &MarkdownUnitSyntax, facet: &LanguageFacet) -> Vec<Range<usize>> {
    let mut regions: Vec<_> = syntax
        .code_overlays()
        .iter()
        .filter(|overlay| overlay.data_facet() == Some(facet))
        .flat_map(|overlay| overlay.included_ranges().iter().cloned())
        .collect();
    regions.extend(
        syntax
            .html_overlays()
            .unwrap_or_default()
            .iter()
            .flat_map(|overlay| sparse_html_regions(&overlay.html, facet)),
    );
    regions.sort_by_key(|range| range.start);
    regions
}

pub(crate) enum UnitSyntax {
    Cpp(Arc<CppUnitSyntax>),
    Css(Arc<CssUnitSyntax>),
    Go(Arc<GoUnitSyntax>),
    Html(Arc<HtmlUnitSyntax>),
    Java(Arc<JavaUnitSyntax>),
    Javascript(Arc<JavascriptUnitSyntax>),
    Json(Arc<JsonUnitSyntax>),
    Less(Arc<LessUnitSyntax>),
    Lezer(Arc<LezerUnitSyntax>),
    Php(Arc<PhpUnitSyntax>),
    Python(Arc<PythonUnitSyntax>),
    Rust(Arc<RustUnitSyntax>),
    Sass(Arc<SassUnitSyntax>),
    Sql(Arc<SqlUnitSyntax>),
    Template(Arc<TemplateUnitSyntax>),
    Vue(Arc<VueUnitSyntax>),
    Wast(Arc<WastUnitSyntax>),
    Xml(Arc<XmlUnitSyntax>),
    Yaml(Arc<YamlUnitSyntax>),
}

impl UnitSyntax {
    pub(in crate::language) fn unit_root(&self) -> super::lezer::UnitNode<'_> {
        match self {
            Self::Html(syntax) => super::lezer::UnitNode::html(syntax),
            Self::Vue(syntax) => super::lezer::UnitNode::vue(syntax),
            _ => super::lezer::UnitNode::unmounted(self.tree().root()),
        }
    }

    pub(crate) fn tree(&self) -> &SyntaxTree {
        match self {
            Self::Cpp(syntax) => syntax.tree(),
            Self::Css(syntax) => syntax.tree(),
            Self::Go(syntax) => syntax.tree(),
            Self::Html(syntax) => syntax.tree(),
            Self::Java(syntax) => syntax.tree(),
            Self::Javascript(syntax) => syntax.tree(),
            Self::Json(syntax) => syntax.tree(),
            Self::Less(syntax) => syntax.tree(),
            Self::Lezer(syntax) => syntax.tree(),
            Self::Php(syntax) => syntax.tree(),
            Self::Python(syntax) => syntax.tree(),
            Self::Rust(syntax) => syntax.tree(),
            Self::Sass(syntax) => syntax.tree(),
            Self::Sql(syntax) => syntax.tree(),
            Self::Template(syntax) => syntax.tree(),
            Self::Vue(syntax) => syntax.host().tree(),
            Self::Wast(syntax) => syntax.tree(),
            Self::Xml(syntax) => syntax.tree(),
            Self::Yaml(syntax) => syntax.tree(),
        }
    }
}

pub(crate) fn syntax(state: &EditorState) -> Result<Option<UnitSyntax>, ConfigurationError> {
    let active = state.facet(&ACTIVE)?;
    let kind = match active.as_ref() {
        Some(UnitLanguage::Native { kind, .. }) => kind,
        Some(UnitLanguage::Sql(..)) => return Ok(sql_syntax_utf16(state)?.map(UnitSyntax::Sql)),
        _ => return Ok(None),
    };
    match kind {
        NativeLanguage::Cpp => Ok(cpp_syntax_utf16(state)?.map(UnitSyntax::Cpp)),
        NativeLanguage::Css => Ok(css_syntax_utf16(state)?.map(UnitSyntax::Css)),
        NativeLanguage::Go => Ok(go_syntax_utf16(state)?.map(UnitSyntax::Go)),
        NativeLanguage::Html => Ok(html_syntax_utf16(state)?.map(UnitSyntax::Html)),
        NativeLanguage::Java => Ok(java_syntax_utf16(state)?.map(UnitSyntax::Java)),
        NativeLanguage::Javascript(_) => {
            Ok(javascript_syntax_utf16(state)?.map(UnitSyntax::Javascript))
        }
        NativeLanguage::Jinja | NativeLanguage::Liquid => {
            Ok(template_units::syntax_utf16(state)?.map(UnitSyntax::Template))
        }
        NativeLanguage::Json => Ok(json_syntax_utf16(state)?.map(UnitSyntax::Json)),
        NativeLanguage::Less => Ok(less_syntax_utf16(state)?.map(UnitSyntax::Less)),
        NativeLanguage::LezerGrammar => Ok(lezer_syntax_utf16(state)?.map(UnitSyntax::Lezer)),
        NativeLanguage::Php => Ok(php_syntax_utf16(state)?.map(UnitSyntax::Php)),
        NativeLanguage::Python => Ok(python_syntax_utf16(state)?.map(UnitSyntax::Python)),
        NativeLanguage::Rust => Ok(rust_syntax_utf16(state)?.map(UnitSyntax::Rust)),
        NativeLanguage::Sass(_) => Ok(sass_syntax_utf16(state)?.map(UnitSyntax::Sass)),
        NativeLanguage::Vue => Ok(vue_syntax_utf16(state)?.map(UnitSyntax::Vue)),
        NativeLanguage::Wast => Ok(wast_syntax_utf16(state)?.map(UnitSyntax::Wast)),
        NativeLanguage::Xml => Ok(xml_syntax_utf16(state)?.map(UnitSyntax::Xml)),
        NativeLanguage::Yaml => Ok(yaml_syntax_utf16(state)?.map(UnitSyntax::Yaml)),
        _ => Ok(None),
    }
}

/// Each distinct language handle installs a provider. All providers read the
/// winning root, including providers from handles whose parsers did not win.
pub(crate) fn metadata_provider() -> Extension {
    language_data_provider_with_side(|state, position, numeric_side| {
        let side = if numeric_side > 0.0 {
            Assoc::After
        } else {
            Assoc::Before
        };
        let syntax_side = (numeric_side != 0.0).then_some(side);
        let active = state.facet(&ACTIVE).expect("resolved active unit language");
        let data = match active.as_ref() {
            Some(UnitLanguage::Frontmatter) => frontmatter::data_at(state, position, numeric_side),
            Some(UnitLanguage::Native {
                kind: NativeLanguage::Angular,
                ..
            }) => angular::syntax_in_context(state).and_then(|syntax| match syntax {
                Some(syntax) => syntax.data_at(state, position, syntax_side, numeric_side),
                None => Ok(Vec::new()),
            }),
            Some(UnitLanguage::Native {
                kind: NativeLanguage::Html,
                ..
            }) => html::syntax_in_context(state).and_then(|syntax| match syntax {
                Some(syntax) => syntax.data_at(state, position, syntax_side, numeric_side),
                None => Ok(Vec::new()),
            }),
            Some(UnitLanguage::Native {
                kind: NativeLanguage::Php,
                ..
            }) => php::syntax_in_context(state).and_then(|syntax| match syntax {
                Some(syntax) => syntax.data_at(state, position, syntax_side),
                None => Ok(Vec::new()),
            }),
            Some(UnitLanguage::Native {
                kind: NativeLanguage::Vue,
                ..
            }) => vue::syntax_in_context(state).and_then(|syntax| match syntax {
                Some(syntax) => syntax.data_at(state, position, syntax_side, numeric_side),
                None => Ok(Vec::new()),
            }),
            Some(UnitLanguage::Native {
                kind: NativeLanguage::Jinja | NativeLanguage::Liquid,
                ..
            }) => template_units::syntax_in_context(state).and_then(|syntax| match syntax {
                Some(syntax) => syntax.data_at(state, position, syntax_side),
                None => Ok(Vec::new()),
            }),
            Some(UnitLanguage::Native { kind, root_data }) => {
                root_data.read(state).and_then(|facet| match (kind, facet) {
                    (NativeLanguage::Wast, Some(facet)) => {
                        wast::wast_data_at_utf16(&facet, state, position, numeric_side)
                    }
                    (NativeLanguage::Javascript(_), Some(facet)) => {
                        javascript::data_at_utf16(&facet, state, position, numeric_side)
                    }
                    (_, Some(facet)) => facet.read_utf16(state),
                    (_, None) => Ok(Vec::new()),
                })
            }
            Some(UnitLanguage::Markdown(_)) => {
                markdown_metadata(state, position, syntax_side, numeric_side)
            }
            Some(UnitLanguage::Sql(language, _)) => match language.effective_utf16_data() {
                Some(facet) => facet.read_utf16(state),
                None => Ok(Vec::new()),
            },
            _ => return Vec::new(),
        };
        data.expect("typed unit language data")
    })
}
