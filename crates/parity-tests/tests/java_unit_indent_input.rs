use codemirror_rs::{
    Assoc,
    language::{
        java::JavaTop,
        utf16::{INDENT_UNIT, IndentStyle, indent_on_input},
    },
    language_data::java_language,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[test]
fn unit_java_reindents_typed_and_completed_prefixes() {
    for line in include_str!("fixtures/java_unit_indent_input.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let at = row["at"].as_u64().unwrap() as usize;
        let token: Vec<u16> = serde_json::from_value(row["token"].clone()).unwrap();
        let top = match row["top"].as_str().unwrap() {
            "Program" => JavaTop::Program,
            "ClassContent" => JavaTop::ClassContent,
            _ => unreachable!(),
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(at, at),
            Extension::group([
                java_language()
                    .configure(Some(top), None, None)
                    .utf16_extension(),
                INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
                if row["enable"] == true {
                    indent_on_input()
                } else {
                    Extension::default()
                },
            ]),
        )
        .unwrap();
        let changes = ChangeSet::of(
            doc.len(),
            [Change::new(at..at, Text::from_lines(&[&token]).unwrap())],
        )
        .unwrap();
        let selection = EditorSelection::new(
            vec![EditorSelection::cursor(
                at + token.len(),
                Some(Assoc::Before),
                None,
                None,
            )],
            0,
        )
        .unwrap();
        let result = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                selection: Some(&selection),
                user_event: row["userEvent"].as_str(),
                scroll_into_view: true,
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            json!(result.state.text().to_lines()),
            row["result"],
            "{name}"
        );
        assert_eq!(
            json!(result.state.selection().main().head()),
            row["head"],
            "{name}"
        );
        assert_eq!(json!(result.scroll_into_view), row["scroll"], "{name}");
        assert_eq!(
            result.inverse.apply(result.state.text()).unwrap(),
            doc,
            "{name}"
        );
    }
}
