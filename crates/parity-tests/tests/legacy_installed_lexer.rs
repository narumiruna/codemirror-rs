#[path = "../../legacy-modes/tests/fixtures/installed.rs"]
mod installed;

#[test]
fn published_utf16_fields_match_the_installed_browser_extension() {
    for row in installed::rows() {
        let mut session = installed::Installed::new(row);
        session.check(0);
        session.edit(false);
        session.check(1);
        session.edit(true);
        session.check(2);
    }
}
