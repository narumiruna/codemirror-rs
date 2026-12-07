use std::sync::{Arc, LazyLock, OnceLock};

use crate::{
    Assoc, EditorState, Extension,
    autocomplete::session::SourceResult,
    language::{
        LanguageData,
        css::{CssPropertySnapshot, css_completion_source_with_properties, stock_unit_data},
        html::HtmlEmbeddedDocument,
        less,
        line_projection::splits_crlf,
        markdown::markdown_snapshot,
        sass::{self, SassDialect},
        yaml::frontmatter_language::YamlFrontmatterDocument,
    },
};

use super::{
    LrDataFacet, NativeLanguage, attached_language_snapshot, metadata,
    route::{self, HtmlDataSite},
};

/// A callable stylesheet `autocomplete` value. Positions are original UTF-8 bytes.
pub type StylesheetCompletionSource =
    Arc<dyn Fn(&EditorState, usize, bool) -> Option<SourceResult> + Send + Sync>;

impl NativeLanguage {
    /// The stock stylesheet language data facet, or `None` for other languages.
    /// Indented Sass and SCSS use the same facet but different parsers.
    pub fn stylesheet_data_facet(self) -> Option<&'static LrDataFacet> {
        static CSS: LazyLock<LrDataFacet> = LazyLock::new(|| {
            LrDataFacet::with_utf16_default(
                Some(metadata(NativeLanguage::Css)),
                Some(stock_unit_data()),
            )
        });
        static LESS: LazyLock<LrDataFacet> = LazyLock::new(|| {
            LrDataFacet::with_utf16_default(
                Some(metadata(NativeLanguage::Less)),
                Some(less::stock_unit_data()),
            )
        });
        static SASS: LazyLock<LrDataFacet> = LazyLock::new(|| {
            LrDataFacet::with_utf16_default(
                Some(metadata(NativeLanguage::Sass(SassDialect::Scss))),
                Some(sass::stock_unit_data()),
            )
        });
        Some(match self {
            Self::Css => &*CSS,
            Self::Less => &*LESS,
            Self::Sass(_) => &*SASS,
            _ => return None,
        })
    }

    /// Install the stock completion datum without selecting a parser. Use this
    /// with Markdown fences and as body support for YAML front matter. The
    /// source uses the active stylesheet facet and verified original byte ranges.
    /// Sass and SCSS share the callback. Return `None` for other languages.
    pub fn stylesheet_support_extension(self) -> Option<Extension> {
        static CSS: OnceLock<StylesheetCompletionSource> = OnceLock::new();
        static LESS: OnceLock<StylesheetCompletionSource> = OnceLock::new();
        static SASS: OnceLock<StylesheetCompletionSource> = OnceLock::new();
        let facet = self.stylesheet_data_facet()?;
        let source = match self {
            Self::Css => &CSS,
            Self::Less => &LESS,
            Self::Sass(_) => &SASS,
            _ => return None,
        };
        let source = Arc::clone(source.get_or_init(|| completion_source(facet)));
        Some(facet.of(LanguageData::default().with("autocomplete", source)))
    }
}

struct StockBundle {
    parser: Extension,
    support: Extension,
    combined: Extension,
}

fn stock(language: NativeLanguage) -> &'static StockBundle {
    static CSS: OnceLock<StockBundle> = OnceLock::new();
    static LESS: OnceLock<StockBundle> = OnceLock::new();
    static SASS: OnceLock<StockBundle> = OnceLock::new();
    static SCSS: OnceLock<StockBundle> = OnceLock::new();
    let bundle = match language {
        NativeLanguage::Css => &CSS,
        NativeLanguage::Less => &LESS,
        NativeLanguage::Sass(SassDialect::Indented) => &SASS,
        NativeLanguage::Sass(SassDialect::Scss) => &SCSS,
        _ => unreachable!("stock stylesheet catalog bundle"),
    };
    bundle.get_or_init(|| {
        let parser = language.support().tracked_syntax_extension();
        let support = language
            .stylesheet_support_extension()
            .expect("stock stylesheet");
        let combined = Extension::group([parser.clone(), support.clone()]);
        StockBundle {
            parser,
            support,
            combined,
        }
    })
}

pub(super) fn language_extension(language: NativeLanguage) -> Extension {
    stock(language).parser.clone()
}

pub(super) fn stock_support(language: NativeLanguage) -> Extension {
    stock(language).support.clone()
}

pub(super) fn extension(language: NativeLanguage) -> Extension {
    stock(language).combined.clone()
}

pub(super) fn css_support() -> Extension {
    NativeLanguage::Css
        .stylesheet_support_extension()
        .expect("stock CSS")
}

fn completion_source(facet: &'static LrDataFacet) -> StylesheetCompletionSource {
    Arc::new(move |state, at, explicit| {
        if splits_crlf(state.text().as_str(), at) {
            return None;
        }
        let properties = CssPropertySnapshot::source_for(state);
        let Some(active) = attached_language_snapshot(state).or_else(|| markdown_snapshot(state))
        else {
            let wrapper = YamlFrontmatterDocument::state_snapshot(state)?;
            let (start, document) = wrapper.as_ref().as_ref()?.stylesheet_body_at(at, facet)?;
            let mut result = document
                .indexed_completions_with_css_properties(
                    at - start,
                    explicit,
                    properties.as_deref(),
                )
                .next()?
                .1;
            result.from += start;
            result.to = result.to.map(|at| at + start);
            return Some(result);
        };
        if let Some(site) = route::html_data_site(&active, at, Assoc::Before)
            && !matches!(site, HtmlDataSite::MarkdownRoot)
        {
            let HtmlDataSite::Mount(mount, query) = site else {
                return None;
            };
            let properties = properties
                .as_deref()
                .unwrap_or_else(|| CssPropertySnapshot::stock());
            if let Some(style) = mount.configured_stylesheet() {
                if query.at == 0 || style.kind.stylesheet_data_facet()? != facet {
                    return None;
                }
                return active
                    .project_completion(&query, style.complete(query.at, explicit, properties)?);
            }
            let HtmlEmbeddedDocument::Css(doc) = mount.document() else {
                return None;
            };
            // The callable is present at the left bracket, but its
            // left-biased syntax query does not see the CSS tree there.
            if query.at == 0 || NativeLanguage::Css.stylesheet_data_facet()? != facet {
                return None;
            }
            let result =
                css_completion_source_with_properties(doc, query.at, explicit, properties)?;
            return active.project_completion(&query, result);
        }
        let language = active.language_at(at, Assoc::Before)?;
        if language.stylesheet_data_facet()? != facet {
            return None;
        }
        active
            .indexed_completions_with_css_properties(at, explicit, properties.as_deref())
            .next()
            .map(|(_, result)| result)
    })
}
