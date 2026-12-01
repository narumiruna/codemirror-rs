use codemirror_rs::language_data::NativeLanguage;

#[path = "support/mounted_lr_line_policy.rs"]
mod mounted_lr_line_policy;

const LANGUAGE: NativeLanguage = NativeLanguage::LezerGrammar;

#[test]
fn lezer_markdown_fences_parse_the_hosts_editor_lines() {
    mounted_lr_line_policy::check_edits(LANGUAGE, "markdown-");
}

#[test]
fn lezer_frontmatter_bodies_parse_the_hosts_editor_lines() {
    mounted_lr_line_policy::check_edits(LANGUAGE, "yaml-");
}

#[test]
fn configured_lezer_mount_strict_errors_keep_parent_byte_offsets() {
    mounted_lr_line_policy::check_strict_errors(LANGUAGE);
}

#[test]
fn deferred_lezer_fence_publishes_with_the_retained_editor_line_policy() {
    mounted_lr_line_policy::check_deferred(LANGUAGE);
}

#[test]
fn lezer_mounts_rebuild_on_effective_separator_changes_without_touching_prior_states() {
    mounted_lr_line_policy::check_reconfigure(LANGUAGE);
}
