use std::sync::{Arc, LazyLock, OnceLock};

use crate::{Assoc, Extension, language::LanguageData};

use super::{
    CatalogBundle, LrDataFacet, NativeLanguageSupport, cpp_language, go_install, go_language,
    html_install, java_language, jinja_liquid_install, json_language, markdown_install,
    php_install, rust_language, script_install, sql_install, stylesheet_install, template_install,
    wast_language, xml_install, yaml_language,
};

impl super::route::Site<'_> {
    pub(super) fn catalog_template_fence_data(
        &self,
        at: usize,
        side: Assoc,
        read: impl FnOnce(&LrDataFacet) -> Vec<Arc<LanguageData>>,
    ) -> Option<Vec<Arc<LanguageData>>> {
        let mount = self.markdown_mount?;
        if !matches!(
            mount.language(),
            super::NativeLanguage::Vue
                | super::NativeLanguage::Angular
                | super::NativeLanguage::Jinja
                | super::NativeLanguage::Liquid
        ) {
            return None;
        }
        mount.catalog_root_data_facet()?;
        let map = mount.source_map();
        let reverse = match side {
            Assoc::Before => Assoc::After,
            Assoc::After => Assoc::Before,
        };
        let (source, local) = map
            .segment_at(at, side)
            .or_else(|| map.segment_at(at, reverse))?;
        let site =
            super::route::html_syntax_data_site(mount.syntax(), local + (at - source.start), side)?;
        Some(html_install::data_facet(site).map_or_else(Vec::new, read))
    }

    pub(super) fn catalog_markdown_fence_data(
        &self,
        side: Assoc,
        read: impl FnOnce(&LrDataFacet) -> Vec<Arc<LanguageData>>,
    ) -> Option<Vec<Arc<LanguageData>>> {
        let inner = self.markdown_mount?.stock_markdown()?;
        // The site already projected into the fence. The inner Markdown can
        // project that byte offset again through its HTML and script mounts.
        Some(
            super::route::html_data_site(inner, self.position.at, side)
                .and_then(html_install::data_facet)
                .map_or_else(Vec::new, read),
        )
    }

    pub(super) fn catalog_fence_data_facet(&self) -> Option<&'static LrDataFacet> {
        use super::NativeLanguage::{Css, Html, Javascript, Php};

        let mount = self.markdown_mount?;
        let root = mount.catalog_root_data_facet()?;
        Some(match (mount.language(), self.language) {
            (outer, inner) if outer == inner => root,
            (Php, Html) => &html_install::HTML_DATA,
            (Html | Php, Javascript(_)) => &script_install::JAVASCRIPT_DATA,
            (Html | Php, Css) => self.language.stylesheet_data_facet()?,
            _ => return None,
        })
    }
}

/// Metadata on the language returned by a stock catalog loader. The parser
/// name can differ from the description used for catalog lookup.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CatalogLanguageInfo {
    pub name: &'static str,
    pub allows_nesting: bool,
}

#[doc(hidden)]
#[derive(Debug, Default)]
pub struct CatalogInstallation {
    support: OnceLock<Extension>,
    combined: OnceLock<Extension>,
}

impl CatalogInstallation {
    pub const fn new() -> Self {
        Self {
            support: OnceLock::new(),
            combined: OnceLock::new(),
        }
    }
}

impl PartialEq for CatalogInstallation {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for CatalogInstallation {}

impl NativeLanguageSupport {
    #[doc(hidden)]
    pub fn with_catalog_language_info(
        mut self,
        info: CatalogLanguageInfo,
        installation: &'static CatalogInstallation,
    ) -> Self {
        self.catalog_language = Some(info);
        self.catalog_installation = Some(installation);
        self
    }

    /// Read the parser name and nesting flag captured for this stock entry.
    pub fn catalog_language_info(&self) -> Option<CatalogLanguageInfo> {
        self.catalog_language
    }

    /// Get the root language-data facet of the stock parser. Configured
    /// variants can share a facet without sharing a parser.
    pub fn catalog_data_facet(&self) -> Option<&'static LrDataFacet> {
        Some(match self.catalog_bundle? {
            CatalogBundle::Stream(bundle) => &bundle.get(*self).1,
            CatalogBundle::Angular | CatalogBundle::Html | CatalogBundle::Vue => {
                &html_install::HTML_DATA
            }
            CatalogBundle::Cpp => cpp_language().data_facet(),
            CatalogBundle::Go => go_language().data_facet(),
            CatalogBundle::Java => java_language().data_facet(),
            CatalogBundle::Javascript => &script_install::JAVASCRIPT_DATA,
            CatalogBundle::Jinja | CatalogBundle::Liquid => {
                jinja_liquid_install::facet(self.language)
            }
            CatalogBundle::Json => json_language().data_facet(),
            CatalogBundle::Markdown => &markdown_install::DATA,
            CatalogBundle::Php => &php_install::DATA,
            CatalogBundle::Python => &script_install::PYTHON_DATA,
            CatalogBundle::Rust => rust_language().data_facet(),
            CatalogBundle::Sql(dialect) => dialect.data_facet(),
            CatalogBundle::Stylesheet => self.language.stylesheet_data_facet()?,
            CatalogBundle::Wast => wast_language().data_facet(),
            CatalogBundle::Xml => super::xml_language().data_facet(),
            CatalogBundle::Yaml => yaml_language().data_facet(),
        })
    }

    /// Install the parser and the data supplied by the language itself, without
    /// the bundle's separate support extensions. For a loaded stream entry,
    /// this includes its own metadata and any completion list on that facet.
    /// Return `None` without a loaded stock catalog bundle.
    pub fn language_extension(&self) -> Option<Extension> {
        Some(match self.catalog_bundle? {
            CatalogBundle::Stream(bundle) => bundle.get(*self).0.clone(),
            CatalogBundle::Angular => template_install::angular_language_extension(),
            CatalogBundle::Cpp => cpp_language().extension(),
            CatalogBundle::Go => go_install::go_language_extension(),
            CatalogBundle::Html => html_install::language_extension(),
            CatalogBundle::Java => java_language().extension(),
            CatalogBundle::Javascript => {
                script_install::javascript_language_extension(self.language)
            }
            CatalogBundle::Jinja => jinja_liquid_install::jinja_language_extension(),
            CatalogBundle::Json => json_language().extension(),
            CatalogBundle::Liquid => jinja_liquid_install::liquid_language_extension(),
            CatalogBundle::Markdown => markdown_install::language_extension(),
            CatalogBundle::Php => php_install::language_extension(),
            CatalogBundle::Python => script_install::python_language_extension(),
            CatalogBundle::Rust => rust_language().extension(),
            CatalogBundle::Sql(dialect) => sql_install::sql_language_extension(dialect),
            CatalogBundle::Stylesheet => stylesheet_install::language_extension(self.language),
            CatalogBundle::Vue => template_install::vue_language_extension(),
            CatalogBundle::Wast => wast_language().extension(),
            CatalogBundle::Xml => xml_install::xml_language_extension(),
            CatalogBundle::Yaml => yaml_language().extension(),
        })
    }

    /// Install the separate support of a stock catalog bundle without selecting
    /// a parser. For example, completion data can be installed for a mounted
    /// language without replacing the outer parser. Install [`Self::extension`]
    /// to use the parser and support together in their stock order.
    /// Return `None` without a loaded stock catalog bundle.
    pub fn support_extension(&self) -> Option<Extension> {
        static EMPTY: LazyLock<Extension> = LazyLock::new(Extension::default);
        let support = match self.catalog_bundle? {
            CatalogBundle::Angular | CatalogBundle::Vue => template_install::support(self.language),
            CatalogBundle::Go => go_install::go_support_extension(),
            CatalogBundle::Html => html_install::stock_support(),
            CatalogBundle::Javascript => {
                script_install::javascript_support_extension(self.language)
            }
            CatalogBundle::Jinja | CatalogBundle::Liquid => {
                jinja_liquid_install::support(self.language)
            }
            CatalogBundle::Markdown => markdown_install::support(),
            CatalogBundle::Php => php_install::support(),
            CatalogBundle::Python => script_install::python_support_extension(),
            CatalogBundle::Sql(dialect) => sql_install::sql_support_extension(dialect),
            CatalogBundle::Stylesheet => stylesheet_install::stock_support(self.language),
            CatalogBundle::Xml => xml_install::xml_support_extension(),
            CatalogBundle::Stream(_)
            | CatalogBundle::Cpp
            | CatalogBundle::Java
            | CatalogBundle::Json
            | CatalogBundle::Rust
            | CatalogBundle::Wast
            | CatalogBundle::Yaml => EMPTY.clone(),
        };
        Some(match self.catalog_installation {
            Some(installation) => installation
                .support
                .get_or_init(|| Extension::group([support]))
                .clone(),
            None => support,
        })
    }

    /// Install an audited stock catalog bundle: the active parser, its metadata,
    /// and the default support extensions for this entry. Repeated calls for the
    /// same entry return the same extension.
    ///
    /// Installed stream modes use the editor's native line model. A nonempty
    /// `LINE_SEPARATOR` makes lone CR content; LF and CRLF remain line breaks.
    ///
    /// Return `None` if the bundle was not loaded through a stock catalog handle.
    pub fn extension(&self) -> Option<Extension> {
        let full = match self.catalog_bundle? {
            CatalogBundle::Stream(bundle) => bundle.get(*self).0.clone(),
            CatalogBundle::Cpp => cpp_language().extension(),
            CatalogBundle::Go => go_install::stock_extension(),
            CatalogBundle::Html => html_install::extension(),
            CatalogBundle::Java => java_language().extension(),
            CatalogBundle::Javascript => script_install::javascript_extension(self.language),
            CatalogBundle::Jinja | CatalogBundle::Liquid => {
                jinja_liquid_install::extension(self.language)
            }
            CatalogBundle::Json => json_language().extension(),
            CatalogBundle::Markdown => markdown_install::extension(),
            CatalogBundle::Php => php_install::extension(),
            CatalogBundle::Python => script_install::python_extension(),
            CatalogBundle::Rust => rust_language().extension(),
            CatalogBundle::Sql(dialect) => sql_install::sql_extension(dialect),
            CatalogBundle::Stylesheet => stylesheet_install::extension(self.language),
            CatalogBundle::Angular | CatalogBundle::Vue => {
                template_install::extension(self.language)
            }
            CatalogBundle::Wast => wast_language().extension(),
            CatalogBundle::Xml => xml_install::extension(),
            CatalogBundle::Yaml => yaml_language().extension(),
        };
        Some(match self.catalog_installation {
            Some(installation) => installation
                .combined
                .get_or_init(|| Extension::group([full]))
                .clone(),
            None => full,
        })
    }
}
