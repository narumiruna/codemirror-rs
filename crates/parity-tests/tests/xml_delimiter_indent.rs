//! Configured XML indentation from the pinned editor. Replay:
//! `fixtures/xml_delimiter_indent.mjs`.

use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Transaction,
    language::{
        IndentOptions, get_indentation,
        lezer::{CLOSED_BY, INDENT, LrIndentStrategy},
    },
    language_data::{XmlLanguage, xml_language},
    view::EditorView,
};
use serde_json::{Value, json};

fn language(mode: &str) -> XmlLanguage {
    let stock = xml_language();
    let closer = CLOSED_BY.add(|row| {
        row.is("AttributeName")
            .then(|| vec!["AttributeValue".into()])
    });
    match mode {
        "stock" => stock.clone(),
        "value-closer" => stock.with_node_props(&[closer]),
        "empty-list" => {
            stock.with_node_props(&[CLOSED_BY.add(|row| row.is("AttributeName").then(Vec::new))])
        }
        "explicit-indent" => {
            let strategy: LrIndentStrategy = Arc::new(|cx| Some(cx.continue_indent()? + 11));
            stock.with_node_props(&[
                closer,
                INDENT.add(move |row| row.is("Attribute").then(|| Some(strategy.clone()))),
            ])
        }
        _ => unreachable!(),
    }
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn check(state: &EditorState, stage: &Value, mode: &str) {
    assert_eq!(state.text().as_str(), stage["doc"].as_str().unwrap());
    for query in stage["queries"].as_array().unwrap() {
        let at = byte(&query["at"]);
        let simulate = query["simulate"].as_str();
        let options = IndentOptions {
            simulate_break: simulate.map(|_| at),
            simulate_double_break: simulate == Some("double"),
            ..IndentOptions::default()
        };
        assert_eq!(
            json!(get_indentation(state, at, options, None).unwrap()),
            query["column"],
            "{mode}: {} at {at}",
            query["name"],
        );
    }
}

#[test]
fn published_xml_replaces_its_indent_adapter_when_delimiter_rows_change() {
    for line in include_str!("fixtures/xml_delimiter_indent.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let [before, after] = row["steps"].as_array().unwrap().as_slice() else {
            panic!("expected before and after snapshots");
        };
        let slot = Compartment::new();
        let state = EditorState::with_extensions(
            before["doc"].as_str().unwrap(),
            slot.of(xml_language().viewport_extension()),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        let pos = byte(&before["queries"][0]["at"]);
        // Populate the cache for the stock publication before replacing it.
        get_indentation(view.state(), pos, IndentOptions::default(), None).unwrap();
        view.update(
            Transaction::default()
                .with_effects([slot.reconfigure(language(mode).viewport_extension())]),
            (),
            |_| (None, ()),
        )
        .unwrap();
        let retained = view.state().clone();
        check(&retained, before, mode);
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            byte(&edit[0])..byte(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        view.update(Transaction::new(changes), (), |_| (None, ()))
            .unwrap();
        check(view.state(), after, mode);
        check(&retained, before, mode);
    }
}

#[test]
fn configured_closed_by_controls_xml_delimiter_indentation() {
    for line in include_str!("fixtures/xml_delimiter_indent.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let [before, after] = row["steps"].as_array().unwrap().as_slice() else {
            panic!("expected before and after snapshots");
        };
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            before["doc"].as_str().unwrap(),
            slot.of(xml_language().extension()),
        )
        .unwrap();
        state
            .update(
                Transaction::default().with_effects([slot.reconfigure(language(mode).extension())]),
            )
            .unwrap();
        check(&state, before, mode);
        let retained = state.clone();
        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            byte(&edit[0])..byte(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        state.update(Transaction::new(changes)).unwrap();
        check(&state, after, mode);
        check(&retained, before, mode);
    }
}
