use std::sync::{Arc, LazyLock};

use crate::{
    Extension, Text,
    language::{
        StreamSettings,
        html::HtmlBase,
        lezer::ParseError,
        php::{PhpDocument, PhpOptions},
    },
};

use super::{
    LrDataFacet, NativeLanguage, NativeSyntax, SupportedDocument, html_base::check_mounts,
    html_install, metadata, tracked::php_attachment,
};

pub(super) static DATA: LazyLock<LrDataFacet> =
    LazyLock::new(|| LrDataFacet::new(Some(metadata(NativeLanguage::Php))));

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
    /// Parse `Program`, starting in PHP. A closing `?>` can still expose base text.
    pub plain: bool,
    pub base: PhpBase,
}

/// Install PHP's unmounted template grammar and language data without HTML
/// support, as in the upstream bare `phpLanguage` extension.
pub fn php_language_extension() -> Extension {
    static BARE: LazyLock<Extension> = LazyLock::new(|| {
        install_parser(PhpSupportConfig {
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
    let stock_html = matches!(&config.base, PhpBase::Default);
    let parser = install_parser(config);
    if stock_html {
        Extension::group([parser, html_install::support()])
    } else {
        parser
    }
}

fn install_parser(config: PhpSupportConfig) -> Extension {
    let options = PhpOptions {
        plain: config.plain,
        html: !matches!(&config.base, PhpBase::None),
    };
    let base = match config.base {
        PhpBase::Html(base) => Some(Arc::new(base)),
        _ => None,
    };
    php_attachment(PhpAttachment { options, base })
}

pub(super) fn extension() -> Extension {
    static STOCK: LazyLock<Extension> =
        LazyLock::new(|| Extension::group([language_extension(), support()]));
    STOCK.clone()
}

/// Install the stock catalog parser, including the HTML overlay on template text.
pub(super) fn language_extension() -> Extension {
    static MIXED: LazyLock<Extension> =
        LazyLock::new(|| install_parser(PhpSupportConfig::default()));
    MIXED.clone()
}

/// Install the stock HTML support, without the PHP parser or its HTML overlay.
pub(super) fn support() -> Extension {
    static SUPPORT: LazyLock<Extension> = LazyLock::new(html_install::support);
    SUPPORT.clone()
}

pub(super) struct PhpAttachment {
    options: PhpOptions,
    base: Option<Arc<HtmlBase>>,
}

impl PhpAttachment {
    pub(super) fn parse(
        &self,
        text: Text,
        settings: StreamSettings,
    ) -> Result<SupportedDocument, ParseError> {
        let doc = match &self.base {
            Some(base) => base.with_nesting(|routes| {
                PhpDocument::parse_with_html_nesting(text, self.options, base.options, routes)
            }),
            None => PhpDocument::parse_with_options(text, self.options),
        };
        let syntax = NativeSyntax::Php(Box::new(doc));
        if self.base.is_some() {
            check_mounts(&syntax)?;
        }
        Ok(SupportedDocument {
            language: NativeLanguage::Php,
            syntax,
            settings,
            html_base: self.base.clone(),
            markdown_parser: None,
            markdown_mounts: Vec::new(),
            strict_parser: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Assoc, EditorState, Transaction,
        language_data::{ScriptCompletionSource, attached_language_snapshot},
    };

    #[test]
    fn catalog_php_parts_keep_the_mixed_parser_and_share_support_identity() {
        let text = "<?php echo $x; ?><main>ok</main>";
        let at = text.find("main").unwrap() + 1;
        let sources = |state: &EditorState| {
            state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before)
        };
        let mut state = EditorState::with_extensions(text, language_extension()).unwrap();
        let parser_only = attached_language_snapshot(&state).unwrap();
        let NativeSyntax::Php(doc) = parser_only.syntax() else {
            panic!("expected PHP syntax");
        };
        assert_eq!(doc.root().name(), "Template");
        assert_eq!(
            parser_only.language_at(at, Assoc::Before),
            Some(NativeLanguage::Html)
        );
        assert!(sources(&state).is_empty());

        let combined = Extension::group([extension(), support(), language_extension()]);
        state
            .update(Transaction::default().with_effects([combined.reconfigure()]))
            .unwrap();
        assert!(Arc::ptr_eq(
            &parser_only,
            &attached_language_snapshot(&state).unwrap()
        ));
        assert_eq!(sources(&state).len(), 1);

        let support_only = EditorState::with_extensions(text, support()).unwrap();
        assert!(attached_language_snapshot(&support_only).is_none());
    }
}
