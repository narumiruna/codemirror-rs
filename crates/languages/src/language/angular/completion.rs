use crate::{
    language::html::{template_tag_input_utf16, utf16::stock_completion_support},
    utf16::Extension,
};

use super::angular_utf16_extension;

/// Attach stock Angular syntax and the inherited HTML, CSS, and JavaScript
/// completion sources. Angular-only roots mask stock HTML data. Embedded
/// expressions and statements get the fixed JavaScript catalog and local names
/// from their own script, not from the component or a separate mount.
/// Install HTML tag closing for direct input in markup. Use
/// [`angular_utf16_extension`] for syntax alone. This bundle does not install a
/// completion session.
pub fn angular_extension() -> Extension {
    static BASE_SUPPORT: std::sync::LazyLock<Extension> =
        std::sync::LazyLock::new(stock_completion_support);
    Extension::group([
        angular_utf16_extension(),
        BASE_SUPPORT.clone(),
        template_tag_input_utf16(),
    ])
}
