use codemirror_rs::{
    Assoc,
    language::{
        utf16::{INDENT_UNIT, IndentStyle, indent_on_input},
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::json_language,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, History, StateConfig, Text,
        TextInput, TransactionChanges, TransactionSpec,
    },
};
use serde_json::{Value, json};

#[test]
fn optional_indent_on_input_matches_pinned_json_transactions() {
    for line in include_str!("fixtures/json_utf16_indent_input.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let units: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let heads: Vec<usize> = serde_json::from_value(row["heads"].clone()).unwrap();
        let start = EditorSelection::new(
            heads
                .iter()
                .map(|&head| EditorSelection::cursor(head, None, None, None))
                .collect(),
            0,
        )
        .unwrap();
        let enabled = row["enabled"].as_bool().unwrap();
        let language = if row["mounted"] == true {
            YamlUnitFrontmatterLanguage::new(|source| {
                json_language().parse_utf16(&Text::from_lines(&[source]).unwrap())
            })
            .extension()
        } else {
            json_language().utf16_extension()
        };
        let extension = Extension::group([
            language,
            StateConfig::new(&[], true).into(),
            INDENT_UNIT.of(IndentStyle::parse(row["style"].as_str().unwrap()).unwrap()),
            if enabled {
                indent_on_input()
            } else {
                Extension::default()
            },
        ]);
        let state =
            EditorState::new_with_extensions(TextInput::Text(&doc), start, extension).unwrap();
        let changes = ChangeSet::of(
            doc.len(),
            row["edits"].as_array().unwrap().iter().map(|edit| {
                let [from, to] = [0, 1].map(|i| edit[i].as_u64().unwrap() as usize);
                let units: Vec<u16> = serde_json::from_value(edit[2].clone()).unwrap();
                Change::new(from..to, Text::from_lines(&[&units]).unwrap())
            }),
        )
        .unwrap();
        let raw_selection = EditorSelection::from_json(&row["rawSelection"].to_string()).unwrap();
        let selection = EditorSelection::new(
            raw_selection
                .ranges()
                .iter()
                .map(|range| EditorSelection::cursor(range.head(), Some(Assoc::Before), None, None))
                .collect(),
            raw_selection.main_index(),
        )
        .unwrap();
        let spec = TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            selection: Some(&selection),
            user_event: row["event"].as_str(),
            scroll_into_view: true,
            ..TransactionSpec::default()
        };
        let transaction = state.prepare_transaction(&[spec]).unwrap();
        let wire: Value = serde_json::from_str(&transaction.plan().changes.to_json()).unwrap();
        let sections = wire
            .as_array()
            .unwrap()
            .iter()
            .map(|part| {
                let Some(parts) = part.as_array() else {
                    return part.clone();
                };
                Value::Array(
                    std::iter::once(parts[0].clone())
                        .chain(parts[1..].iter().map(|part| {
                            json!(part.as_str().unwrap().encode_utf16().collect::<Vec<_>>())
                        }))
                        .collect(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(json!(sections), row["changes"], "{name}");
        let result = transaction.apply().unwrap();
        assert_eq!(
            json!(result.state.text().to_lines()),
            row["result"],
            "{name}"
        );
        assert_eq!(json!(result.scroll_into_view), row["reveal"], "{name}");
        let selected: Value = serde_json::from_str(&result.state.selection().to_json()).unwrap();
        assert_eq!(selected, row["selection"], "{name}");
        assert_eq!(
            result.inverse.apply(result.state.text()).unwrap(),
            doc,
            "{name}"
        );
        let mut history = History::new(state);
        history.dispatch(&[spec]).unwrap();
        assert_eq!(history.state().text(), result.state.text(), "{name}");
        history.undo_transaction().unwrap().unwrap();
        assert_eq!(history.state().text(), &doc, "one undo for {name}");
        history.redo_transaction().unwrap().unwrap();
        assert_eq!(history.state().text(), result.state.text(), "{name}");
    }
}
