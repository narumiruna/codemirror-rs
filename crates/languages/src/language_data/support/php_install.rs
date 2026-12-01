use std::sync::{Arc, LazyLock};

use crate::{
    Extension, Text,
    language::{
        StreamSettings,
        html::HtmlBase,
        php::{PhpDocument, PhpOptions},
    },
};

use super::{
    NativeLanguage, NativeSyntax, SupportedDocument, html_install, tracked::php_attachment,
};

/// Which parser to use for text outside PHP in a template.
#[derive(Clone, Default)]
pub enum PhpBase {
    /// Install the stock HTML parser with closing-tag matching disabled, and
    /// install its completion sources and tag input handler.
    #[default]
    Default,
    /// Keep template text in the PHP tree with no HTML overlay.
    None,
    /// Mount the given HTML dialect and routes. Do not install its completion
    /// sources or input handler. In particular, `base.auto_close_tags` and
    /// `HtmlBase::with_completion` do not affect this attachment.
    Html(HtmlBase),
}

/// Configuration for the attached PHP parser and its HTML overlay.
#[derive(Clone, Default)]
pub struct PhpSupportConfig {
    /// Parse the `Program` root, without PHP delimiters or template mounts.
    pub plain: bool,
    pub base: PhpBase,
}

/// Install PHP's unmounted template grammar and language data without HTML
/// support, as in the upstream bare `phpLanguage` extension.
pub fn php_language_extension() -> Extension {
    static BARE: LazyLock<Extension> = LazyLock::new(|| {
        php_configured(PhpSupportConfig {
            plain: false,
            base: PhpBase::None,
        })
    });
    BARE.clone()
}

/// Create a configured PHP attachment with its own parser identity, even if
/// the settings match the stock catalog bundle. Clone and reuse the returned
/// extension to keep that identity. Accepted edits keep the root grammar,
/// base dialect and routes. PHP text never runs as part of parsing.
pub fn php_configured(config: PhpSupportConfig) -> Extension {
    let options = PhpOptions {
        plain: config.plain,
        html: !matches!(&config.base, PhpBase::None),
    };
    let stock_html = matches!(&config.base, PhpBase::Default);
    let base = match config.base {
        PhpBase::Html(base) => Some(Arc::new(base)),
        _ => None,
    };
    let parser = php_attachment(PhpAttachment { options, base });
    if stock_html {
        Extension::group([parser, html_install::support()])
    } else {
        parser
    }
}

pub(super) fn extension() -> Extension {
    static STOCK: LazyLock<Extension> =
        LazyLock::new(|| php_configured(PhpSupportConfig::default()));
    STOCK.clone()
}

pub(super) struct PhpAttachment {
    options: PhpOptions,
    base: Option<Arc<HtmlBase>>,
}

impl PhpAttachment {
    pub(super) fn parse(&self, text: Text, settings: StreamSettings) -> SupportedDocument {
        let doc = match &self.base {
            Some(base) => base.with_nesting(|routes| {
                PhpDocument::parse_with_html_nesting(text, self.options, base.options, routes)
            }),
            None => PhpDocument::parse_with_options(text, self.options),
        };
        SupportedDocument {
            language: NativeLanguage::Php,
            syntax: NativeSyntax::Php(Box::new(doc)),
            settings,
            html_base: self.base.clone(),
            markdown_parser: None,
            markdown_mounts: Vec::new(),
            strict_parser: None,
        }
    }
}
