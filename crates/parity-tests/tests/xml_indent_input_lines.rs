use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    commands::Indentation,
    language_data::{NativeLanguage, xml_language},
    setup::basic_setup,
    view::keymap::KeyPlatform,
};
use serde_json::Value;

#[test]
fn stock_xml_input_checks_the_prefix_and_indent_on_effective_lines() {
    for row in include_str!("fixtures/xml_indent_input_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let head = serde_json::from_value(row["head"].clone()).unwrap();
        let policy = row["separator"]
            .as_str()
            .map_or_else(Extension::default, |value| {
                LINE_SEPARATOR.of(value.to_owned())
            });
        let state = EditorState::create_from_text(
            Text::new(row["source"].as_str().unwrap()),
            Some(EditorSelection::single(head, head)),
            Extension::group([policy, xml_language().extension()]),
        )
        .unwrap();
        let mut setup = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let input = setup
            .view()
            .state()
            .replace_selection(row["insert"].as_str().unwrap())
            .unwrap()
            .with_user_event(row["event"].as_str().unwrap());
        let before = setup.view().state();
        let planned = NativeLanguage::Xml
            .support()
            .reindent_input(before, input.clone(), Indentation::for_state(before))
            .unwrap();
        let mut text = before.text().clone();
        planned.changes().apply_to(&mut text).unwrap();
        assert_eq!(
            text.as_str(),
            row["result"],
            "direct input: {} {}",
            row["name"],
            row["separator"]
        );
        setup.view_mut().update(input, (), |_| (None, ())).unwrap();
        let state = setup.view().state();
        assert_eq!(
            state.text().as_str(),
            row["result"],
            "{} {}",
            row["name"],
            row["separator"]
        );
        let caret: usize = serde_json::from_value(row["caret"].clone()).unwrap();
        assert_eq!(state.selection().main().head(), caret);
        assert_eq!(setup.view().undo_depth(), 1);
        assert_eq!(setup.view_mut().undo(), Some(()));
        assert_eq!(setup.view().state().text().as_str(), row["source"]);
    }
}
