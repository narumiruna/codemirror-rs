//! Exact-unit completion on published Jinja and Liquid syntax.

use std::sync::{Arc, LazyLock};

use crate::{
    EditError, LanguageData,
    autocomplete::{
        brackets::utf16::CloseBracketData,
        session::CompletionItem,
        utf16::{Completion, CompletionSource, CompletionSourceResult, PickedCompletion},
    },
    utf16::{EditorState, Extension},
};

use super::{
    UnitMountParser,
    html::{
        HtmlLanguage, auto_close_tag_input_utf16, html_language, utf16::stock_completion_support,
    },
    jinja::{self, jinja_language},
    lezer::{GROUP, LanguageFacet, UnitNode},
    liquid::{self, liquid_language},
    unit_language::{self, UnitSyntax},
};

type Options = Arc<[Arc<PickedCompletion>]>;

/// Receive the member path, exact snapshot, query unit offset, and explicit flag.
/// Liquid string subscripts contribute their unquoted units. Other subscripts
/// contribute `[]`. Liquid's direct loop properties take precedence.
pub type TemplateUnitProperties =
    dyn Fn(&[Vec<u16>], &EditorState, usize, bool) -> Vec<Arc<PickedCompletion>> + Send + Sync;

/// Add options ahead of the stock choices without changing their order.
#[derive(Clone, Default)]
pub struct TemplateUnitCompletionConfig {
    pub tags: Options,
    pub variables: Options,
    /// Liquid uses these filters; Jinja only uses its stock filters.
    pub filters: Options,
    pub properties: Option<Arc<TemplateUnitProperties>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Dialect {
    Jinja,
    Liquid,
}

struct Catalog {
    tags: Options,
    variables: Options,
    filters: Options,
}

fn options(items: &[CompletionItem]) -> Options {
    items
        .iter()
        .map(|item| {
            let label: Vec<_> = item.label.encode_utf16().collect();
            let kind: Option<Vec<_>> = item
                .kind
                .as_deref()
                .map(|kind| kind.encode_utf16().collect());
            let mut option = Completion::new(&label);
            option.kind = kind.as_deref();
            Arc::new((&option).into())
        })
        .collect()
}

impl Dialect {
    fn catalog(self) -> &'static Catalog {
        static JINJA: LazyLock<Catalog> = LazyLock::new(|| Catalog {
            tags: options(&jinja::completion::BUILTINS.tags),
            variables: options(&jinja::completion::BUILTINS.expressions),
            filters: options(&jinja::completion::FILTERS),
        });
        static LIQUID: LazyLock<Catalog> = LazyLock::new(|| Catalog {
            tags: options(&liquid::completion::BUILTINS.tags),
            variables: options(&liquid::completion::BUILTINS.expressions),
            filters: options(&liquid::completion::BUILTINS.filters),
        });
        match self {
            Self::Jinja => &JINJA,
            Self::Liquid => &LIQUID,
        }
    }

    fn language(self) -> &'static super::template_units::TemplateLanguage {
        match self {
            Self::Jinja => jinja_language(),
            Self::Liquid => liquid_language(),
        }
    }
}

/// The stock completion source for published lossless Jinja syntax.
pub fn jinja_completion_source_utf16() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(|| {
        jinja_completion_source_with_utf16(TemplateUnitCompletionConfig::default())
    });
    &SOURCE
}

/// The stock completion source for published lossless Liquid syntax.
pub fn liquid_completion_source_utf16() -> &'static CompletionSource {
    static SOURCE: LazyLock<CompletionSource> = LazyLock::new(|| {
        liquid_completion_source_with_utf16(TemplateUnitCompletionConfig::default())
    });
    &SOURCE
}

/// Make a configured source for published lossless Jinja syntax.
pub fn jinja_completion_source_with_utf16(
    config: TemplateUnitCompletionConfig,
) -> CompletionSource {
    source(Dialect::Jinja, config)
}

/// Make a configured source for published lossless Liquid syntax.
pub fn liquid_completion_source_with_utf16(
    config: TemplateUnitCompletionConfig,
) -> CompletionSource {
    source(Dialect::Liquid, config)
}

/// Install stock lossless Jinja syntax, its HTML base and completion sources,
/// tag closing, and percent-brace input. The host drives completion and input.
pub fn jinja_utf16_extension() -> Extension {
    jinja_utf16_with_completion(Default::default())
}

/// Install stock lossless Liquid syntax, its HTML base and completion sources,
/// tag closing, and percent-brace input. The host drives completion and input.
pub fn liquid_utf16_extension() -> Extension {
    liquid_utf16_with_completion(Default::default())
}

/// Install the lossless Jinja bundle with configured template completions.
pub fn jinja_utf16_with_completion(config: TemplateUnitCompletionConfig) -> Extension {
    stock_support(Dialect::Jinja, jinja_completion_source_with_utf16(config))
}

/// Install the lossless Liquid bundle with configured template completions.
pub fn liquid_utf16_with_completion(config: TemplateUnitCompletionConfig) -> Extension {
    stock_support(Dialect::Liquid, liquid_completion_source_with_utf16(config))
}

/// Install Jinja with a caller-supplied base parser and its support.
/// Pass the base language's data facet to scope the extra brace rule.
pub fn jinja_utf16_with_base_parser(
    parser: UnitMountParser,
    base_data: &LanguageFacet,
    base_support: Extension,
    config: TemplateUnitCompletionConfig,
) -> Extension {
    install_support(
        Dialect::Jinja,
        jinja_language().with_base_parser(parser).utf16_extension(),
        base_data,
        base_support,
        jinja_completion_source_with_utf16(config),
    )
}

/// Install lossless Jinja with a configured HTML base. Pass the base's
/// support extensions separately. Do not include its parser attachment.
pub fn jinja_utf16_with_html_base(
    base: &HtmlLanguage,
    base_support: Extension,
    config: TemplateUnitCompletionConfig,
) -> Extension {
    install_support(
        Dialect::Jinja,
        jinja_language().with_html_base(base).utf16_extension(),
        base.data_facet(),
        base_support,
        jinja_completion_source_with_utf16(config),
    )
}

/// Install Liquid with a caller-supplied base parser and its support.
/// Pass the base language's data facet to scope the extra brace rule.
pub fn liquid_utf16_with_base_parser(
    parser: UnitMountParser,
    base_data: &LanguageFacet,
    base_support: Extension,
    config: TemplateUnitCompletionConfig,
) -> Extension {
    install_support(
        Dialect::Liquid,
        liquid_language().with_base_parser(parser).utf16_extension(),
        base_data,
        base_support,
        liquid_completion_source_with_utf16(config),
    )
}

/// Install lossless Liquid with a configured HTML base and its support.
/// Do not include the base's parser attachment in `base_support`.
pub fn liquid_utf16_with_html_base(
    base: &HtmlLanguage,
    base_support: Extension,
    config: TemplateUnitCompletionConfig,
) -> Extension {
    install_support(
        Dialect::Liquid,
        liquid_language().with_html_base(base).utf16_extension(),
        base.data_facet(),
        base_support,
        liquid_completion_source_with_utf16(config),
    )
}

fn stock_support(dialect: Dialect, source: CompletionSource) -> Extension {
    fn html_support() -> Extension {
        Extension::group([stock_completion_support(), auto_close_tag_input_utf16()])
    }
    // Each package builds its base HTML support once, but constructs a new
    // template completion source for each call to its factory.
    static JINJA_BASE: LazyLock<Extension> = LazyLock::new(html_support);
    static LIQUID_BASE: LazyLock<Extension> = LazyLock::new(html_support);
    let parser = dialect.language().with_html_overlay().utf16_extension();
    install_support(
        dialect,
        parser,
        html_language().data_facet(),
        match dialect {
            Dialect::Jinja => JINJA_BASE.clone(),
            Dialect::Liquid => LIQUID_BASE.clone(),
        },
        source,
    )
}

fn install_support(
    dialect: Dialect,
    parser: Extension,
    base_data: &LanguageFacet,
    base_support: Extension,
    source: CompletionSource,
) -> Extension {
    Extension::group([
        parser,
        base_support,
        dialect
            .language()
            .utf16_data(LanguageData::default().with("autocomplete", source)),
        base_data.of_utf16(LanguageData::default().with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(vec![vec![u16::from(b'{')]]),
                ..Default::default()
            },
        )),
        match dialect {
            Dialect::Jinja => jinja::close_percent_brace_input_utf16(),
            Dialect::Liquid => liquid::close_percent_brace_input_utf16(),
        },
    ])
}

fn source(dialect: Dialect, config: TemplateUnitCompletionConfig) -> CompletionSource {
    let stock = dialect.catalog();
    let prepend = |extra: &Options, stock: &Options| {
        if extra.is_empty() {
            stock.clone()
        } else {
            extra.iter().chain(stock.iter()).cloned().collect()
        }
    };
    let catalog = Catalog {
        tags: prepend(&config.tags, &stock.tags),
        variables: prepend(&config.variables, &stock.variables),
        filters: if dialect == Dialect::Liquid {
            prepend(&config.filters, &stock.filters)
        } else {
            stock.filters.clone()
        },
    };
    Arc::new(move |state, position, explicit| {
        if position > state.text().len() {
            return Ok(None);
        }
        // These exported sources use the active syntax tree, not the language
        // that registered the source. On an empty tree only matchBefore and
        // the explicit-expression fallback apply.
        let syntax = unit_language::syntax(state)?;
        let angular = super::angular::angular_syntax_utf16(state)?;
        let frontmatter =
            super::yaml::frontmatter_language::utf16::yaml_frontmatter_syntax_utf16(state)?;
        let root = match syntax.as_ref() {
            Some(UnitSyntax::Template(t)) => Some(UnitNode::template(t)),
            Some(UnitSyntax::Php(t)) => Some(UnitNode::php(t)),
            Some(other) => Some(other.unit_root()),
            None => angular
                .as_deref()
                .map(UnitNode::angular)
                .or_else(|| frontmatter.as_deref().map(UnitNode::frontmatter)),
        };
        let Some(root) = root else {
            return Ok(word_before(state, position)?
                .or(explicit.then_some(position))
                .and_then(|from| result(from, catalog.variables.clone())));
        };
        complete(
            root,
            state,
            position,
            explicit,
            dialect,
            &catalog,
            config.properties.as_deref(),
        )
    })
}

fn complete(
    root: UnitNode<'_>,
    state: &EditorState,
    position: usize,
    explicit: bool,
    dialect: Dialect,
    catalog: &Catalog,
    properties: Option<&TemplateUnitProperties>,
) -> Result<Option<CompletionSourceResult>, EditError> {
    let (node, parent) = resolve_before(root, position);
    let name = node.syntax().name();
    let before = child_before(node, position).map_or(name, |child| child.syntax().name());
    let filter = match dialect {
        Dialect::Jinja => matches!(before, "FilterOp" | "filter"),
        Dialect::Liquid => before == "|",
    };
    let (from, options) = if name == "FilterName" {
        (node.range().start, catalog.filters.clone())
    } else if explicit && filter {
        (position, catalog.filters.clone())
    } else if name == "TagName" {
        (node.range().start, catalog.tags.clone())
    } else if explicit && before == "{%" {
        (position, catalog.tags.clone())
    } else if let Some((target, from)) = member(node, parent, before, position) {
        let Some(options) =
            property_options(target, state, position, explicit, dialect, properties)?
        else {
            return Ok(None);
        };
        (from, options)
    } else {
        let from = if name == "VariableName" {
            node.range().start
        } else {
            if dialect == Dialect::Jinja
                && matches!(name, "Comment" | "StringLiteral" | "NumberLiteral")
            {
                return Ok(None);
            }
            let fallback = explicit
                && (dialect == Dialect::Jinja
                    || !matches!(
                        name,
                        "CommentText" | "StringLiteral" | "NumberLiteral" | "InlineComment"
                    ));
            let Some(from) = word_before(state, position)?.or(fallback.then_some(position)) else {
                return Ok(None);
            };
            from
        };
        (from, catalog.variables.clone())
    };
    Ok(result(from, options))
}

fn result(from: usize, options: Options) -> Option<CompletionSourceResult> {
    if options.is_empty() {
        return None;
    }
    static VALID: LazyLock<crate::autocomplete::utf16::CompletionValidity> =
        LazyLock::new(|| Arc::new(|units, _, _| units.iter().copied().all(word)));
    Some(CompletionSourceResult {
        from,
        to: None,
        options,
        filter: true,
        commit_characters: Vec::new(),
        valid_for: Some(VALID.clone()),
    })
}

fn child_before(node: UnitNode<'_>, position: usize) -> Option<UnitNode<'_>> {
    node.children()
        .rev()
        .find(|child| child.range().start < position)
}

fn resolve_before(mut node: UnitNode<'_>, position: usize) -> (UnitNode<'_>, Option<UnitNode<'_>>) {
    use crate::Assoc;

    let mut parent = None;
    while let Some(child) = node.enter(position, Some(Assoc::Before)) {
        parent = Some(node);
        node = child;
    }
    let mut scan = child_before(node, position).map(|child| (child, node));
    while let Some((child, outer)) = scan {
        let mut children = child.children().rev();
        let Some(last) = children
            .next()
            .filter(|last| last.range().end == child.range().end)
        else {
            break;
        };
        if last.syntax().is_error() && last.range().is_empty() {
            node = child;
            parent = Some(outer);
            scan = children.next().map(|next| (next, child));
        } else {
            scan = Some((last, child));
        }
    }
    (node, parent)
}

fn member<'a>(
    node: UnitNode<'a>,
    parent: Option<UnitNode<'a>>,
    before: &str,
    position: usize,
) -> Option<(UnitNode<'a>, usize)> {
    let (target, from) = match node.syntax().name() {
        "PropertyName" => (parent?, node.range().start),
        "." => (parent?, position),
        "MemberExpression" if before == "." => (node, position),
        _ => return None,
    };
    (target.syntax().name() == "MemberExpression").then_some((target, from))
}

fn property_options(
    mut target: UnitNode<'_>,
    state: &EditorState,
    position: usize,
    explicit: bool,
    dialect: Dialect,
    properties: Option<&TemplateUnitProperties>,
) -> Result<Option<Options>, EditError> {
    static FORLOOP: LazyLock<Options> = LazyLock::new(|| options(&liquid::completion::FORLOOP));
    static TABLEROWLOOP: LazyLock<Options> =
        LazyLock::new(|| options(&liquid::completion::TABLEROWLOOP));
    const FORLOOP_UNITS: &[u16] = &[102, 111, 114, 108, 111, 111, 112];
    const TABLEROWLOOP_UNITS: &[u16] = &[116, 97, 98, 108, 101, 114, 111, 119, 108, 111, 111, 112];
    let expression = |node: &UnitNode<'_>| {
        node.syntax()
            .prop(&GROUP)
            .is_some_and(|groups| groups.iter().any(|name| name == "Expression"))
    };
    let mut path = Vec::new();
    loop {
        let Some(object) = target.children().find(expression) else {
            return Ok(None);
        };
        match object.syntax().name() {
            name if name == "VariableName"
                || (dialect == Dialect::Liquid && matches!(name, "forloop" | "tablerowloop")) =>
            {
                let name = state.slice_doc(object.range())?;
                if dialect == Dialect::Liquid {
                    match name.as_slice() {
                        FORLOOP_UNITS => return Ok(path.is_empty().then(|| FORLOOP.clone())),
                        TABLEROWLOOP_UNITS => {
                            return Ok(path.is_empty().then(|| TABLEROWLOOP.clone()));
                        }
                        _ => (),
                    }
                }
                path.push(name);
                path.reverse();
                return Ok(properties.map(|f| f(&path, state, position, explicit).into()));
            }
            "MemberExpression" => {
                if let Some(name) = object
                    .children()
                    .find(|node| node.syntax().name() == "PropertyName")
                {
                    path.push(state.slice_doc(name.range())?);
                }
            }
            "SubscriptExpression" if dialect == Dialect::Liquid => {
                let key = object
                    .children()
                    .filter(expression)
                    .nth(1)
                    .filter(|node| node.syntax().name() == "StringLiteral");
                path.push(if let Some(key) = key {
                    let range = key.range();
                    let start = (range.start + 1).min(range.end);
                    state.slice_doc(start..range.end.saturating_sub(1).max(start))?
                } else {
                    vec![91, 93]
                });
            }
            _ => return Ok(None),
        }
        target = object;
    }
}

fn word(unit: u16) -> bool {
    matches!(unit, 0x30..=0x39 | 0x41..=0x5a | 0x5f | 0x61..=0x7a | 0xc0..=0xffff)
}

fn word_before(state: &EditorState, position: usize) -> Result<Option<usize>, EditError> {
    let line = state
        .text()
        .line_at(position)
        .ok_or(EditError::InvalidRange)?;
    let units = state.text().slice_units(
        line.range.start.max(position.saturating_sub(250))..position,
        &[10],
    )?;
    let width = units.iter().rev().take_while(|&&unit| word(unit)).count();
    Ok((width > 0).then_some(position - width))
}
