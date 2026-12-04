use std::sync::LazyLock;

use crate::{
    Extension,
    language::{
        LanguageData, angular,
        html::{HtmlBase, HtmlOptions},
        vue,
    },
};

use super::{CloseBracketData, NativeLanguage, html_install, tracked::html_base_attachment};

pub(super) fn extension(language: NativeLanguage) -> Extension {
    static VUE: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([vue_language_extension(), support(NativeLanguage::Vue)])
    });
    static ANGULAR: LazyLock<Extension> = LazyLock::new(|| {
        Extension::group([
            angular_language_extension(),
            support(NativeLanguage::Angular),
        ])
    });
    match language {
        NativeLanguage::Vue => VUE.clone(),
        NativeLanguage::Angular => ANGULAR.clone(),
        _ => unreachable!("stock HTML template bundle"),
    }
}

/// Install the stock HTML support and template-specific input data, without a parser.
pub(super) fn support(language: NativeLanguage) -> Extension {
    static VUE: LazyLock<Extension> =
        LazyLock::new(|| install_support(html_install::support(), vue_data()));
    static ANGULAR: LazyLock<Extension> =
        LazyLock::new(|| install_support(html_install::support(), angular_data()));
    match language {
        NativeLanguage::Vue => VUE.clone(),
        NativeLanguage::Angular => ANGULAR.clone(),
        _ => unreachable!("stock HTML template bundle"),
    }
}

/// Install the stock Angular parser and positional language data without
/// the HTML support sources, input handler, or Angular input settings.
pub fn angular_language_extension() -> Extension {
    static BARE: LazyLock<Extension> =
        LazyLock::new(|| NativeLanguage::Angular.support().tracked_syntax_extension());
    BARE.clone()
}

/// Install the stock Vue parser and positional language data, without the
/// HTML support sources or input handler and without Vue's bracket settings.
pub fn vue_language_extension() -> Extension {
    static BARE: LazyLock<Extension> =
        LazyLock::new(|| NativeLanguage::Vue.support().tracked_syntax_extension());
    BARE.clone()
}

/// Install the stock Angular parser and its HTML and template support.
pub fn angular_extension() -> Extension {
    extension(NativeLanguage::Angular)
}

/// Install the stock Vue parser and its HTML and template support.
pub fn vue_extension() -> Extension {
    extension(NativeLanguage::Vue)
}

/// Install Angular support with the given base HTML dialect instead of
/// Angular's stock self-closing dialect. Accepted edits retain these options.
/// This uses the stock HTML routes and support, not a custom base bundle.
pub fn angular_with_html_options(options: HtmlOptions) -> Extension {
    let mut base = HtmlBase::default();
    base.options = options;
    angular_with_html_base(base)
}

/// Install Angular using the base HTML dialect, routes and tag-input policy.
pub fn angular_with_html_base(base: HtmlBase) -> Extension {
    with_base(NativeLanguage::Angular, base, angular_data())
}

/// Install Vue using the base HTML routes and tag-input policy. Vue replaces
/// the base HTML dialect with its own closing-tag settings.
pub fn vue_with_html_base(base: HtmlBase) -> Extension {
    with_base(NativeLanguage::Vue, base, vue_data())
}

fn with_base(language: NativeLanguage, base: HtmlBase, overlay: LanguageData) -> Extension {
    let support = install_support(html_install::support_for_base(&base), overlay);
    Extension::group([html_base_attachment(language, base), support])
}

fn vue_data() -> LanguageData {
    LanguageData::default().with(
        "closeBrackets",
        CloseBracketData {
            brackets: Some(&vue::CLOSE_BRACKETS),
            ..Default::default()
        },
    )
}

fn angular_data() -> LanguageData {
    LanguageData::default()
        .with(
            "closeBrackets",
            CloseBracketData {
                brackets: Some(&["[", "{", "\""]),
                ..Default::default()
            },
        )
        .with(
            "indentOnInput",
            angular::template_indent_on_input as fn(&str) -> bool,
        )
}

fn install_support(html_support: Extension, overlay: LanguageData) -> Extension {
    Extension::group([html_support, html_install::data_input(overlay)])
}
