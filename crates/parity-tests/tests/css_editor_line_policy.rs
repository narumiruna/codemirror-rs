use codemirror_rs::language_data::NativeLanguage;

const LANGUAGE: NativeLanguage = NativeLanguage::Css;

#[path = "support/stylesheet_editor_line_policy.rs"]
mod policy;

#[test]
fn stock_css_parses_and_indents_with_the_effective_editor_policy() {
    policy::check_services(LANGUAGE);
}

#[test]
fn changed_effective_css_policy_rebuilds_but_equivalent_explicit_separators_reuse() {
    policy::check_reconfigure(LANGUAGE);
}

#[test]
fn basic_setup_css_indent_on_input_uses_host_lines_and_one_history_step() {
    policy::check_setup_input(LANGUAGE);
}

#[test]
fn direct_css_input_support_uses_host_lines_without_setup() {
    policy::check_direct_input(LANGUAGE);
}
