use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    commands::Indentation,
    language::java::JavaTop,
    language_data::{NativeLanguage, java_language},
    setup::{SetupEditor, basic_setup},
    view::keymap::KeyPlatform,
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/java_indent_input_lines.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
}

#[test]
fn synchronous_java_input_uses_the_snapshots_line_policy() {
    for case in fixtures() {
        let top = match case["top"].as_str().unwrap() {
            "Program" => JavaTop::Program,
            "ClassContent" => JavaTop::ClassContent,
            name => panic!("unknown top rule {name}"),
        };
        let policy = case["separator"]
            .as_str()
            .map_or_else(Extension::default, |sep| LINE_SEPARATOR.of(sep.to_owned()));
        let source = case["source"].as_str().unwrap();
        let head = serde_json::from_value(case["head"].clone()).unwrap();
        let state = EditorState::create_from_text(
            Text::new(source),
            Some(EditorSelection::single(head, head)),
            Extension::group([
                java_language().configure(Some(top), None, None).extension(),
                policy,
            ]),
        )
        .unwrap();
        let mut editor = basic_setup::<()>(state, KeyPlatform::Linux).unwrap();
        let input = editor
            .view()
            .state()
            .replace_selection("}")
            .unwrap()
            .with_user_event(case["event"].as_str().unwrap());
        editor.view_mut().update(input, (), |_| (None, ())).unwrap();

        let check = |editor: &SetupEditor<()>, step: &str, text: &str| {
            let view = editor.view();
            let label = format!("{} ({}), {step}", case["name"], case["separator"]);
            assert_eq!(view.state().text().as_str(), text, "{label}");
            assert_eq!(
                json!([
                    view.state().selection().main().head(),
                    view.undo_depth(),
                    view.redo_depth()
                ]),
                case[step],
                "{label}"
            );
        };
        let result = case["result"].as_str().unwrap();
        check(&editor, "applied", result);
        assert_eq!(editor.view_mut().undo(), Some(()));
        check(&editor, "undone", source);
        assert_eq!(editor.view_mut().redo(), Some(()));
        check(&editor, "redone", result);
    }
}

#[test]
fn direct_java_input_retains_lone_cr_projection_without_a_java_attachment() {
    let case = fixtures()
        .find(|row| row["name"] == "closer after lone CR" && row["separator"].is_null())
        .unwrap();
    let head = serde_json::from_value(case["head"].clone()).unwrap();
    let mut state = EditorState::create_from_text(
        Text::new(case["source"].as_str().unwrap()),
        Some(EditorSelection::single(head, head)),
        LINE_SEPARATOR.of("||".to_owned()),
    )
    .unwrap();
    let input = state
        .replace_selection("}")
        .unwrap()
        .with_user_event(case["event"].as_str().unwrap());
    let filtered = NativeLanguage::Java
        .support()
        .reindent_input(&state, input, Indentation::for_state(&state))
        .unwrap();
    state.update(filtered).unwrap();
    assert_eq!(state.text().as_str(), case["result"].as_str().unwrap());
    assert_eq!(json!(state.selection().main().head()), case["applied"][0]);
}
