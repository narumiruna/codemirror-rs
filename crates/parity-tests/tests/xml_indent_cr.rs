use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{IndentOptions, StreamSettings, get_indentation, xml::XmlDocument},
    language_data::{NativeSyntax, attached_language_snapshot, xml_language},
};
use serde_json::{Value, json};

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/xml_indent_cr.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn edit(row: &Value) -> ChangeSet {
    let edit = &row["edit"];
    ChangeSet::single(Change::new(
        byte(&edit[0])..byte(&edit[1]),
        edit[2].as_str().unwrap(),
    ))
    .unwrap()
}

fn check_queries(
    row: &Value,
    stage: &str,
    mut indentation: impl FnMut(usize, IndentOptions<'_>) -> Option<usize>,
) {
    for query in row[stage]["queries"].as_array().unwrap() {
        let from = byte(&query[0]);
        let reference = query[1].as_u64().map(|_| byte(&query[1]));
        let override_indent = |at| (reference == Some(at)).then_some(8);
        let options = IndentOptions {
            override_indentation: Some(&override_indent),
            ..IndentOptions::default()
        };
        assert_eq!(
            json!(indentation(from, options)),
            query[2],
            "{}: {stage} at {from}, override={reference:?}",
            row["name"]
        );
    }
}

#[test]
fn stock_xml_indentation_uses_lone_cr_as_a_logical_break() {
    for row in fixtures() {
        let doc = XmlDocument::parse(Text::new(row["before"]["source"].as_str().unwrap()));
        let next = doc.reparse(&edit(&row)).unwrap();
        let fresh = XmlDocument::parse(next.text().clone());
        for (stage, doc) in [("before", &doc), ("after", &next), ("after", &fresh)] {
            assert_eq!(doc.text().as_str(), row[stage]["source"].as_str().unwrap());
            check_queries(&row, stage, |pos, options| {
                doc.indentation(pos, StreamSettings::default(), options)
            });
        }
    }
}

#[test]
fn attached_xml_indentation_uses_current_logical_lines_after_edits() {
    for row in fixtures() {
        let mut state = EditorState::with_extensions(
            row["before"]["source"].as_str().unwrap(),
            xml_language().extension(),
        )
        .unwrap();
        let original = state.clone();
        state.update(Transaction::new(edit(&row))).unwrap();
        for (stage, state) in [("after", &state), ("before", &original)] {
            let snapshot = attached_language_snapshot(state).unwrap();
            assert!(matches!(snapshot.syntax(), NativeSyntax::Xml(_)));
            assert_eq!(
                state.text().as_str(),
                row[stage]["source"].as_str().unwrap()
            );
            check_queries(&row, stage, |pos, options| {
                get_indentation(state, pos, options, None).unwrap()
            });
        }
    }
}
