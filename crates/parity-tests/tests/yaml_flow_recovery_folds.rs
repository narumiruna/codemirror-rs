use std::ops::Range;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, Text, Transaction,
    language::{
        fold::foldable_in_state,
        yaml::{YamlDocument, frontmatter_language::YamlFrontmatterLanguage},
    },
    language_data::yaml_language,
};
use serde_json::Value;

fn assert_folds(row: &Value, query: impl Fn(usize, usize) -> Option<Range<usize>>) {
    for line in row["lines"].as_array().unwrap() {
        let (start, end, expected): (usize, usize, Option<[usize; 2]>) =
            serde_json::from_value(line.clone()).unwrap();
        assert_eq!(
            query(start, end),
            expected.map(|[from, to]| from..to),
            "{} {:?} at {start}..{end}",
            row["mode"].as_str().unwrap(),
            row["source"].as_str().unwrap(),
        );
    }
}

fn replay(mode: &str, extension: Extension, check_direct: impl Fn(&Value, &Text)) {
    let mut state = EditorState::new("");
    for line in include_str!("fixtures/yaml_flow_recovery_folds.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["mode"] != mode {
            continue;
        }
        let source = row["source"].as_str().unwrap();
        if let Some((from, to, insert)) =
            serde_json::from_value::<Option<(usize, usize, String)>>(row["edit"].clone()).unwrap()
        {
            let edit = ChangeSet::single(Change::new(from..to, insert)).unwrap();
            state.update(Transaction::new(edit)).unwrap();
        } else {
            state = EditorState::with_extensions(source, extension.clone()).unwrap();
        }
        assert_eq!(state.text().as_str(), source);
        assert_folds(&row, |start, end| foldable_in_state(&state, start, end));
        check_direct(&row, state.text());
    }
}

#[test]
fn standalone_flow_recovery_folds_match_pinned_editor() {
    replay("standalone", yaml_language().extension(), |row, text| {
        let document = YamlDocument::parse(text.clone());
        assert_folds(row, |start, end| document.foldable(start, end));
    });
}

#[test]
fn mounted_flow_recovery_folds_match_pinned_editor() {
    let language = YamlFrontmatterLanguage::with_yaml(yaml_language().clone());
    let field = language.state_field(Extension::default());
    replay("frontmatter", field.extension(), |row, text| {
        let document = language.parse(text.clone()).unwrap();
        assert_folds(row, |start, end| document.foldable(start, end));
    });
}
