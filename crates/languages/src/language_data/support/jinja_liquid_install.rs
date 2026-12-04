use std::sync::{Arc, LazyLock};

use crate::{
    EditorState, Extension,
    autocomplete::session::{CompletionItem, SourceResult},
    language::{
        LanguageData,
        html::HtmlBase,
        jinja::{completion as jinja, plan_percent_brace_input},
        line_projection::splits_crlf,
        liquid::completion as liquid,
    },
    view::input::headless_input_handler,
};

use super::{
    CloseBracketData, LrDataFacet, NativeLanguage, NativeSyntax, ScriptCompletionSource,
    attached_language_snapshot, html_install, metadata, tracked::html_base_attachment,
};

pub(super) fn facet(language: NativeLanguage) -> &'static LrDataFacet {
    static JINJA: LazyLock<LrDataFacet> =
        LazyLock::new(|| LrDataFacet::new(Some(metadata(NativeLanguage::Jinja))));
    static LIQUID: LazyLock<LrDataFacet> =
        LazyLock::new(|| LrDataFacet::new(Some(metadata(NativeLanguage::Liquid))));
    match language {
        NativeLanguage::Jinja => &JINJA,
        NativeLanguage::Liquid => &LIQUID,
        _ => unreachable!("stock Jinja or Liquid bundle"),
    }
}

pub(super) fn extension(language: NativeLanguage) -> Extension {
    static JINJA: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([jinja_language_extension(), support(NativeLanguage::Jinja)])
    });
    static LIQUID: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([liquid_language_extension(), support(NativeLanguage::Liquid)])
    });
    match language {
        NativeLanguage::Jinja => JINJA.clone(),
        NativeLanguage::Liquid => LIQUID.clone(),
        _ => unreachable!("stock Jinja or Liquid bundle"),
    }
}

/// Install the stock HTML and template completion and input extensions, without a parser.
pub(super) fn support(language: NativeLanguage) -> Extension {
    static JINJA: LazyLock<Extension> = LazyLock::new(|| {
        install_support(
            TemplateSource::jinja(&[], &[], None),
            html_install::support(),
        )
    });
    static LIQUID: LazyLock<Extension> = LazyLock::new(|| {
        install_support(
            TemplateSource::liquid(&[], &[], &[], None),
            html_install::support(),
        )
    });
    match language {
        NativeLanguage::Jinja => JINJA.clone(),
        NativeLanguage::Liquid => LIQUID.clone(),
        _ => unreachable!("stock Jinja or Liquid bundle"),
    }
}

/// Install the stock Jinja parser and positional metadata without completion
/// sources, HTML tag input, or the percent-brace input handler.
pub fn jinja_language_extension() -> Extension {
    static BARE: LazyLock<Extension> =
        LazyLock::new(|| NativeLanguage::Jinja.support().tracked_syntax_extension());
    BARE.clone()
}

/// Install the stock Liquid parser and positional metadata without completion
/// sources, HTML tag input, or the percent-brace input handler.
pub fn liquid_language_extension() -> Extension {
    static BARE: LazyLock<Extension> =
        LazyLock::new(|| NativeLanguage::Liquid.support().tracked_syntax_extension());
    BARE.clone()
}

/// Install Jinja with the given base HTML dialect, routes and tag-input policy.
pub fn jinja_with_html_base(base: HtmlBase) -> Extension {
    jinja_configured(JinjaSupportConfig {
        base,
        ..Default::default()
    })
}

/// Install Liquid with the given base HTML dialect, routes and tag-input policy.
pub fn liquid_with_html_base(base: HtmlBase) -> Extension {
    liquid_configured(LiquidSupportConfig {
        base,
        ..Default::default()
    })
}

/// Return options for a template object path. The callback sees the query's
/// immutable editor state, UTF-8 position and explicit-activation flag.
pub type TemplatePropertySource =
    Arc<dyn Fn(&[&str], &EditorState, usize, bool) -> Vec<CompletionItem> + Send + Sync>;

/// Jinja support with an HTML base and additional completion options.
#[derive(Clone, Default)]
pub struct JinjaSupportConfig<'a> {
    pub base: HtmlBase,
    pub tags: &'a [CompletionItem],
    pub variables: &'a [CompletionItem],
    pub properties: Option<TemplatePropertySource>,
}

/// Liquid support with an HTML base and additional completion options.
#[derive(Clone, Default)]
pub struct LiquidSupportConfig<'a> {
    pub base: HtmlBase,
    pub tags: &'a [CompletionItem],
    pub variables: &'a [CompletionItem],
    pub filters: &'a [CompletionItem],
    pub properties: Option<TemplatePropertySource>,
}

/// Install configured Jinja support. Copy the extra options before the stock
/// ones in each category, including duplicate labels.
pub fn jinja_configured(config: JinjaSupportConfig<'_>) -> Extension {
    with_base(
        TemplateSource::jinja(config.tags, config.variables, config.properties),
        config.base,
    )
}

/// Install configured Liquid support. Copy the extra options before the
/// stock ones. The built-in `forloop` and `tablerowloop` properties still win.
pub fn liquid_configured(config: LiquidSupportConfig<'_>) -> Extension {
    with_base(
        TemplateSource::liquid(
            config.tags,
            config.variables,
            config.filters,
            config.properties,
        ),
        config.base,
    )
}

enum TemplateSource {
    Jinja(jinja::Catalog, Option<TemplatePropertySource>),
    Liquid(liquid::Catalog, Option<TemplatePropertySource>),
}

impl TemplateSource {
    fn jinja(
        tags: &[CompletionItem],
        variables: &[CompletionItem],
        properties: Option<TemplatePropertySource>,
    ) -> Self {
        Self::Jinja(jinja::Catalog::with_extras(tags, variables), properties)
    }

    fn liquid(
        tags: &[CompletionItem],
        variables: &[CompletionItem],
        filters: &[CompletionItem],
        properties: Option<TemplatePropertySource>,
    ) -> Self {
        Self::Liquid(
            liquid::Catalog::with_extras(tags, variables, filters),
            properties,
        )
    }

    fn language(&self) -> NativeLanguage {
        match self {
            Self::Jinja(..) => NativeLanguage::Jinja,
            Self::Liquid(..) => NativeLanguage::Liquid,
        }
    }

    fn complete(
        &self,
        syntax: &NativeSyntax,
        state: &EditorState,
        at: usize,
        explicit: bool,
    ) -> Option<SourceResult> {
        let lookup = |callback: &Option<TemplatePropertySource>, path: &[&str]| {
            callback
                .as_ref()
                .map_or_else(Vec::new, |complete| complete(path, state, at, explicit))
        };
        match (self, syntax) {
            (Self::Jinja(catalog, callback), NativeSyntax::Jinja(doc)) => {
                jinja::complete(doc, at, explicit, catalog, &|path| lookup(callback, path))
            }
            (Self::Liquid(catalog, callback), NativeSyntax::Liquid(doc)) => {
                liquid::complete(doc, at, explicit, catalog, &|path| lookup(callback, path))
            }
            _ => None,
        }
    }
}

fn with_base(source: TemplateSource, base: HtmlBase) -> Extension {
    let html_support = html_install::support_for_base(&base);
    let parser = html_base_attachment(source.language(), base);
    Extension::group([parser, install_support(source, html_support)])
}

fn install_support(source: TemplateSource, html_support: Extension) -> Extension {
    let language = source.language();
    let source: ScriptCompletionSource = Arc::new(move |state, at, explicit| {
        let active = attached_language_snapshot(state)?;
        let text = active.text();
        if !text.is_char_boundary(at) || splits_crlf(text.as_str(), at) {
            return None;
        }
        // The facet selects the source. The callable resolves left-biased
        // template syntax even when the facet was selected from the right.
        let result = source.complete(active.syntax(), state, at, explicit)?;
        text.is_valid_range(result.from..result.to.unwrap_or(at))
            .then_some(result)
    });
    Extension::group([
        html_support,
        facet(language).of(LanguageData::default().with("autocomplete", source)),
        html_install::data_input(LanguageData::default().with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(&["{"]),
                ..Default::default()
            },
        )),
        headless_input_handler(plan_percent_brace_input),
    ])
}
