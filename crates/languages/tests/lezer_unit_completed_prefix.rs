use std::ops::Range;

use codemirror_languages::{
    language::lezer_grammar::{LezerUnitSyntax, LezerUnitViewport, lezer_syntax_utf16},
    language_data::lezer_language,
};
use codemirror_state::utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput};
use serde_json::{Value, json};

const ALL_ROUNDS: usize = 65_536;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/lezer_unit_completed_prefix.jsonl")).unwrap()
}

fn original(row: &Value) -> EditorState {
    let item: Vec<u16> = serde_json::from_value(row["item"].clone()).unwrap();
    let tail: Vec<u16> = serde_json::from_value(row["tail"].clone()).unwrap();
    let count = row["count"].as_u64().unwrap() as usize;
    let lines: Vec<_> = std::iter::repeat_n(item.as_slice(), count)
        .chain([tail.as_slice()])
        .collect();
    EditorState::new_with_extensions(
        TextInput::Text(&Text::from_lines(&lines).unwrap()),
        EditorSelection::single(0, 0),
        lezer_language().viewport_extension_utf16(),
    )
    .unwrap()
}

fn edit(old: &EditorState, range: Range<usize>, insert: &[u16]) -> EditorState {
    let changes = ChangeSet::of(
        old.text().len(),
        [Change::new(range, old.to_text(insert).unwrap())],
    )
    .unwrap();
    old.update(&changes, None).unwrap().state
}

fn nodes(syntax: &LezerUnitSyntax) -> Value {
    let mut pending = vec![syntax.tree().root().children().next_back().unwrap()];
    let mut rows = Vec::new();
    while let Some(node) = pending.pop() {
        let r = node.range();
        let units: Vec<_> = syntax.text().iter_units(r.clone()).unwrap().collect();
        rows.push(json!([node.name(), r.start, r.end, units]));
        pending.extend(node.children().rev());
    }
    json!(rows)
}

#[test]
fn completed_viewport_reuses_its_private_exact_prefix_on_a_tail_edit() {
    let row = fixture();
    let start = original(&row);
    let cut = row["cut"].as_u64().unwrap() as usize;
    let mut hot = LezerUnitViewport::default();
    let old_prefix = hot.ensure(&start, cut, ALL_ROUNDS).unwrap().1.unwrap();
    assert_eq!(old_prefix.parsed_to(), cut);
    assert!(lezer_syntax_utf16(&start).unwrap().is_none());
    let old = hot
        .force(&start, start.text().len(), ALL_ROUNDS)
        .unwrap()
        .unwrap()
        .state;
    let retained = lezer_syntax_utf16(&old).unwrap().unwrap();
    assert!(retained.complete());

    let [from, to]: [usize; 2] = serde_json::from_value(row["edit"].clone()).unwrap();
    let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
    let next = edit(&old, from..to, &insert);
    let len = next.text().len();
    assert_eq!(json!(len), row["length"]);
    assert!(lezer_syntax_utf16(&next).unwrap().is_none());
    let (cold_rounds, cold) = LezerUnitViewport::default()
        .ensure(&next, len, ALL_ROUNDS)
        .unwrap();
    let cold = cold.unwrap();
    assert!(cold.complete());
    let budget = cold_rounds - 1;
    let (rounds, hot_tree) = hot.ensure(&next, len, budget).unwrap();
    let hot_tree = hot_tree.expect("a verified completed prefix saves work on this edit");
    assert!(rounds < budget);
    assert_eq!(nodes(&hot_tree), row["nodes"]);
    assert_eq!(nodes(&hot_tree), nodes(&cold));
    assert!(lezer_syntax_utf16(&next).unwrap().is_none());
    let publication = hot.publication_plan(&next).unwrap().unwrap();
    let published = next
        .prepare_transaction(&[publication.as_spec()])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(
        nodes(&lezer_syntax_utf16(&published).unwrap().unwrap()),
        row["nodes"]
    );
    assert_eq!(retained.text(), old.text());
    assert_eq!(
        lezer_syntax_utf16(&old).unwrap().unwrap().parsed_to(),
        old.text().len()
    );
}

#[test]
fn an_edited_prefix_or_a_job_without_a_stage_starts_cold() {
    let row = fixture();
    let [from, to]: [usize; 2] = serde_json::from_value(row["edit"].clone()).unwrap();
    let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
    let cut = row["cut"].as_u64().unwrap() as usize;
    for change_at_prefix in [false, true] {
        let start = original(&row);
        let mut worker = LezerUnitViewport::default();
        if change_at_prefix {
            worker.ensure(&start, cut, ALL_ROUNDS).unwrap().1.unwrap();
        }
        let old = worker
            .force(&start, start.text().len(), ALL_ROUNDS)
            .unwrap()
            .unwrap()
            .state;
        let edited = if change_at_prefix {
            edit(&old, 0..3, &[65, 108, 116])
        } else {
            edit(&old, from..to, &insert)
        };
        let len = edited.text().len();
        let (cold, _) = LezerUnitViewport::default()
            .ensure(&edited, len, ALL_ROUNDS)
            .unwrap();
        let (actual, result) = worker.ensure(&edited, len, ALL_ROUNDS).unwrap();
        assert!(result.unwrap().complete());
        assert_eq!(actual, cold, "edit at prefix: {change_at_prefix}");
        if change_at_prefix {
            assert_eq!(
                json!(edited.text().line(1).unwrap().text.to_units()),
                row["early"]
            );
        }
    }
}
