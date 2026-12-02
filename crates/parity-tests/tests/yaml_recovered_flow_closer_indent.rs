use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Transaction,
    language::{
        IndentOptions, get_indentation,
        lezer::{INDENT, LrIndentStrategy},
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::yaml_language,
    view::EditorView,
};
use serde_json::Value;

#[test]
fn configured_yaml_flow_indent_checks_the_text_not_the_closing_node() {
    check_queries(false);
}

#[test]
fn published_yaml_flow_indent_checks_the_text_not_the_closing_node() {
    check_queries(true);
}

fn check_queries(viewport: bool) {
    let literal: LrIndentStrategy = Arc::new(|_| Some(13));
    let configured =
        yaml_language()
            .with_node_props(&[INDENT
                .add(move |row| (row.name() == "BlockLiteral").then(|| Some(literal.clone())))]);
    for line in include_str!("fixtures/yaml_recovered_flow_closer_indent.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let wrapped = row["wrapped"].as_bool().unwrap();
        let extension = match (wrapped, viewport) {
            (true, true) => continue,
            (true, false) => YamlFrontmatterLanguage::with_yaml(configured.clone())
                .state_field(Extension::default())
                .extension(),
            (false, true) => configured.viewport_extension(),
            (false, false) => configured.extension(),
        };
        let before = &row["before"];
        let source = before["source"].as_str().unwrap();
        let mut view =
            EditorView::<()>::new(EditorState::with_extensions(source, extension).unwrap());
        let case = format!("{} (wrapped={wrapped}, viewport={viewport})", row["name"]);
        check_snapshot(view.state(), before, &case);
        for edit in row["edits"].as_array().unwrap() {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(edit["change"].clone()).unwrap();
            let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            view.update(Transaction::new(changes), (), |_| (None, ()))
                .unwrap();
            check_snapshot(view.state(), edit, &case);
        }
    }
}

fn check_snapshot(state: &EditorState, snapshot: &Value, case: &str) {
    assert_eq!(state.text().as_str(), snapshot["source"].as_str().unwrap());
    for probe in snapshot["probes"].as_array().unwrap() {
        let (at, mode, expected): (usize, u8, Option<usize>) =
            serde_json::from_value(probe.clone()).unwrap();
        let options = IndentOptions {
            simulate_break: (mode != 0).then_some(at),
            simulate_double_break: mode == 2,
            ..IndentOptions::default()
        };
        assert_eq!(
            get_indentation(state, at, options, None).unwrap(),
            expected,
            "{case} at byte {at}, mode {mode}, source {:?}",
            state.text().as_str()
        );
    }
}
