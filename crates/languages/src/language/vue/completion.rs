use crate::{
    language::html::{template_tag_input_utf16, utf16::stock_completion_support},
    utf16::Extension,
};

use super::vue_utf16_extension;

/// Attach stock Vue syntax and positional HTML, CSS, and JavaScript completion
/// sources. Vue text and directives mask HTML data. JavaScript expressions use
/// the fixed catalog and their own local scopes, not names from script blocks.
/// Install HTML tag closing for direct input in markup. Use
/// [`vue_utf16_extension`] for syntax alone. This bundle does not install a
/// completion session.
pub fn vue_extension() -> Extension {
    static BASE_SUPPORT: std::sync::LazyLock<Extension> =
        std::sync::LazyLock::new(stock_completion_support);
    Extension::group([
        vue_utf16_extension(),
        BASE_SUPPORT.clone(),
        template_tag_input_utf16(),
    ])
}
