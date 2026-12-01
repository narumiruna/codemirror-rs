use codemirror_rs::{language::sass::SassDialect, language_data::NativeLanguage};

const SCSS: NativeLanguage = NativeLanguage::Sass(SassDialect::Scss);
const INDENTED: NativeLanguage = NativeLanguage::Sass(SassDialect::Indented);

#[path = "support/stylesheet_editor_line_policy.rs"]
mod policy;

#[test]
fn sass_and_scss_parse_and_indent_with_the_effective_editor_policy() {
    for language in [SCSS, INDENTED] {
        policy::check_services(language);
    }
}

#[test]
fn changed_sass_policy_rebuilds_but_equivalent_explicit_separators_reuse() {
    for language in [SCSS, INDENTED] {
        policy::check_reconfigure(language);
    }
}

#[test]
fn basic_setup_scss_input_uses_host_lines_and_one_history_step() {
    policy::check_setup_input(SCSS);
}

#[test]
fn direct_scss_input_support_uses_host_lines_without_setup() {
    policy::check_direct_input(SCSS);
}
