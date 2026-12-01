//! The text-content cutoff uses document positions. The whitespace check uses
//! the configured output separator, as in the pinned XML completion source.
//! Replay: `fixtures/xml_schema_separator.mjs`.

use codemirror_rs::{
    Assoc, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::xml::{XmlElementSpec, XmlSchema},
    language_data::{XmlCompletionSource, xml_extension, xml_schema_source},
};
use serde_json::{Value, json};

#[test]
fn schema_text_content_checks_the_configured_separator_without_changing_the_window() {
    let schema = XmlSchema {
        elements: &[
            XmlElementSpec {
                name: "root",
                children: Some(&["child"]),
                text_content: &["one", "two"],
                ..Default::default()
            },
            XmlElementSpec {
                name: "child",
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let standalone = xml_schema_source(schema);
    for line in include_str!("fixtures/xml_schema_separator.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let label = row["name"].as_str().unwrap();
        let doc = row["doc"].as_str().unwrap();
        let head = usize::try_from(row["head"].as_u64().unwrap()).unwrap();
        let policy = Compartment::new();
        let mut state = EditorState::create_from_text(
            Text::new(doc),
            Some(EditorSelection::single(head, head)),
            Extension::group([
                xml_extension(schema, false),
                policy.of(Extension::default()),
            ]),
        )
        .unwrap();
        let check = |state: &EditorState, step: &Value| {
            assert_eq!(state.text().as_str(), doc, "{label}");
            assert_eq!(state.selection().main().head(), head, "{label}");
            let sources =
                state.language_data_at::<XmlCompletionSource>("autocomplete", head, Assoc::Before);
            assert_eq!(sources.len(), 1, "{label}");
            for source in [&sources[0], &standalone] {
                let result = source(state, head, true).unwrap();
                assert_eq!(
                    json!({"from": result.from, "to": result.to,
                        "options": result.options.iter().map(|item| (&item.label, &item.kind)).collect::<Vec<_>>() }),
                    step["result"],
                    "{label}, separator {:?}",
                    step["separator"],
                );
            }
        };
        let steps = row["steps"].as_array().unwrap();
        let mut snapshots = Vec::new();
        for step in steps {
            let separator = step["separator"]
                .as_str()
                .map_or_else(Extension::default, |text| {
                    LINE_SEPARATOR.of(text.to_owned())
                });
            state
                .update(Transaction::default().with_effects([policy.reconfigure(separator)]))
                .unwrap();
            check(&state, step);
            snapshots.push(state.clone());
        }
        for (snapshot, step) in snapshots.iter().zip(steps) {
            check(snapshot, step);
        }
    }
}
