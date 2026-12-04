use codemirror_rs::{
    EditError, Transaction,
    utf16::{
        ChangeSet, ChangeSpec, EditorSelection, EditorState, StateConfig, Text, TextInput,
        TransactionChanges, TransactionSpec,
        view::{ANNOUNCE, EditorView, TransactionStep},
    },
};
use serde_json::{Value, json};

fn number(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn start() -> EditorState {
    let text = Text::from_json(r#"["\ud83d\ude00a","\ud800b"]"#).unwrap();
    EditorState::new_with_config(
        TextInput::Text(&text),
        EditorSelection::single(1, 1),
        StateConfig::new(&[124, 124], false),
    )
    .unwrap()
}

#[test]
fn view_publishes_composed_changes_from_an_exact_chain() {
    for line in include_str!("fixtures/utf16_view_batch.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let start = start();
        let mut current = start.clone();
        let mut view = EditorView::new(start.clone());
        let mut steps = Vec::new();
        for (index, spec) in row["steps"].as_array().unwrap().iter().enumerate() {
            let input: Vec<u16> =
                serde_json::from_value(spec["change"]["insert"].clone()).unwrap_or_default();
            let change = (!spec["change"].is_null()).then(|| {
                let from = number(&spec["change"]["from"]);
                ChangeSpec {
                    range: from..spec["change"].get("to").map_or(from, number),
                    insert: TextInput::Units(&input),
                }
            });
            let selection = spec["selection"].get("anchor").map(|value| {
                let anchor = number(value);
                EditorSelection::single(anchor, anchor)
            });
            let messages: Vec<Vec<u16>> = serde_json::from_value(spec["messages"].clone()).unwrap();
            let effects: Vec<_> = messages
                .into_iter()
                .map(|message| ANNOUNCE.of(message))
                .collect();
            let candidate = if row["rejected"] == true && index > 0 {
                &start
            } else {
                &current
            }
            .prepare_transaction(&[TransactionSpec {
                changes: change
                    .as_ref()
                    .map(|spec| TransactionChanges::Specs(std::slice::from_ref(spec))),
                selection: selection.as_ref(),
                user_event: spec["event"].as_str(),
                scroll_into_view: spec["reveal"] == true,
                effects: &effects,
                ..TransactionSpec::default()
            }])
            .unwrap();
            let step = TransactionStep::apply(candidate).unwrap();
            current = step.transaction().state.clone();
            steps.push(step);
        }
        let result = view.update(steps);
        assert_eq!(
            json!(view.state().text().to_lines()),
            row["lines"],
            "{name}"
        );
        assert_eq!(
            json!(view.state().selection().main().head()),
            row["selection"],
            "{name}"
        );
        if row["rejected"] == true {
            assert!(
                matches!(result, Err(EditError::MismatchedSnapshot)),
                "{name}"
            );
            assert!(view.state().same_snapshot(&start), "{name}");
            continue;
        }
        let update = result.unwrap().unwrap();
        assert!(update.start_state().same_snapshot(&start), "{name}");
        assert!(update.state().same_snapshot(&current), "{name}");
        assert!(view.state().same_snapshot(update.state()), "{name}");
        let report = &row["report"];
        assert_eq!(json!(update.doc_changed()), report["docChanged"], "{name}");
        assert_eq!(
            json!(update.selection_set()),
            report["selectionSet"],
            "{name}"
        );
        assert_eq!(
            update.changes(),
            &ChangeSet::from_json(report["changes"].as_str().unwrap()).unwrap(),
            "{name}"
        );
        let ranges: Vec<_> = update
            .changes()
            .desc()
            .changed_range_groups()
            .map(|(a, b)| [a.start, a.end, b.start, b.end])
            .collect();
        assert_eq!(json!(ranges), report["ranges"], "{name}");
        let shown: Vec<_> = update
            .transactions()
            .iter()
            .map(|step| {
                assert_eq!(
                    step.changes().apply(step.start().text()).unwrap(),
                    *step.transaction().state.text()
                );
                let applied = step.transaction();
                json!({"event": applied.annotation(Transaction::user_event_annotation()),
                "changed": applied.doc_changed(), "reveal": applied.scroll_into_view,
                "selectionSet": step.selection_set(), "messages": applied.effects.iter()
                .map(|effect| effect.get(&ANNOUNCE).unwrap()).collect::<Vec<_>>()})
            })
            .collect();
        assert_eq!(json!(shown), report["steps"], "{name}");
        let expected: Vec<_> = report["steps"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|step| step["messages"].as_array().unwrap())
            .collect();
        assert_eq!(
            json!(update.announcements().collect::<Vec<_>>()),
            json!(expected),
            "{name}"
        );
    }
}

#[test]
fn dispatch_requires_the_current_snapshot_and_keeps_the_result_cache() {
    let start = start();
    let mut view = EditorView::new(start.clone());
    assert!(view.update([]).unwrap().is_none());
    let equal_but_separate = self::start();
    assert_eq!(equal_but_separate.text(), start.text());
    assert!(matches!(
        view.dispatch_prepared(equal_but_separate.prepare_transaction(&[]).unwrap()),
        Err(EditError::MismatchedSnapshot)
    ));
    assert!(view.state().same_snapshot(&start));
    let prepared = start.prepare_transaction(&[]).unwrap();
    let cached = prepared.state().unwrap().clone();
    let report = view.dispatch_prepared(prepared).unwrap();
    assert!(!report.doc_changed());
    assert!(!report.selection_set());
    assert!(report.state().same_snapshot(&cached));
    assert!(view.state().same_snapshot(&cached));
}
