//! Replay deletion widget expansion and reuse from pinned @codemirror/merge 6.13.0.

use std::sync::Arc;

use codemirror_merge::{
    Chunk, Side, UnifiedMergeConfig, UnifiedMergeDeletionState, get_chunks, get_original_doc,
    original_doc_change_effect, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn expansion_follows_retained_widgets_but_not_rebuilt_chunks() {
    for record in include_str!("fixtures/merge_deleted_widget_lifecycle.jsonl").lines() {
        let trace: Value = serde_json::from_str(record).unwrap();
        let side = if trace["side"] == "A" {
            Side::A
        } else {
            Side::B
        };
        let ending = trace["ending"].as_str().unwrap();
        let prefix = trace["prefix"].as_str().unwrap().replace('\n', ending);
        let count = usize::try_from(trace["count"].as_u64().unwrap()).unwrap();
        let deleted = (0..count)
            .map(|i| format!("old {i} 🍏{ending}"))
            .collect::<String>();
        let tail = trace["tail"].as_str().unwrap();
        let original = format!("{prefix}{deleted}{tail}");
        let editor = format!("{prefix}{tail}");
        let mut state = EditorState::with_extensions(
            &editor,
            unified_merge_view(UnifiedMergeConfig::new(Text::new(&original))),
        )
        .unwrap();
        let start_chunks = chunks(&state);
        let saved = &start_chunks[0];
        let mut widgets = UnifiedMergeDeletionState::default();
        let mut independent = UnifiedMergeDeletionState::default();
        let mut previous: Option<Chunk> = None;
        let before = if side == Side::A { &original } else { &editor };

        for step in trace["steps"].as_array().unwrap() {
            let action = step["action"].as_str().unwrap();
            let label = format!("{side:?} {action}");
            match action {
                "initial" => {}
                "click" => {
                    let selection = state.selection().clone();
                    assert!(widgets.expand(&state, saved).unwrap());
                    assert!(!widgets.expand(&state, saved).unwrap());
                    assert!(Arc::ptr_eq(&start_chunks, &chunks(&state)));
                    assert_eq!(state.text().as_str(), editor);
                    assert_eq!(
                        get_original_doc(&state).unwrap().unwrap().as_str(),
                        original
                    );
                    assert_eq!(*state.selection(), selection);
                    assert!(
                        independent
                            .plan(&state, 0, true, false)
                            .unwrap()
                            .unwrap()
                            .gap
                            .is_some()
                    );
                }
                "selection" => {
                    state
                        .update(
                            Transaction::default().with_selection(EditorSelection::single(1, 1)),
                        )
                        .unwrap();
                }
                "move" => {
                    let at = prefix.find("dog").unwrap();
                    edit(&mut state, side, Change::new(at..at + 3, "lions 🦁"));
                    // A queued click from before the edit still finds this widget,
                    // not the new chunk at its former index.
                    assert!(!independent.expand(&state, &chunks(&state)[0]).unwrap());
                    assert!(independent.expand(&state, saved).unwrap());
                    assert!(
                        independent
                            .plan(&state, 1, true, false)
                            .unwrap()
                            .unwrap()
                            .gap
                            .is_none()
                    );
                }
                "rebuild" => {
                    let len = if side == Side::A {
                        get_original_doc(&state).unwrap().unwrap().len()
                    } else {
                        state.text().len()
                    };
                    edit(&mut state, side, Change::new(0..len, before));
                    assert_eq!(saved, &chunks(&state)[0], "equal bytes, new identity");
                    assert!(!widgets.expand(&state, saved).unwrap());
                    assert!(
                        !independent
                            .expand(&state, previous.as_ref().unwrap())
                            .unwrap()
                    );
                }
                _ => unreachable!("unknown step {action}"),
            }

            let current = chunks(&state);
            let original_now = get_original_doc(&state).unwrap().unwrap();
            let index = current
                .iter()
                .position(|chunk| {
                    original_now
                        .slice(chunk.range(Side::A))
                        .is_some_and(|text| text == deleted)
                })
                .unwrap();
            let chunk = &current[index];
            let block = widgets.plan(&state, index, true, true).unwrap().unwrap();
            let same = previous
                .as_ref()
                .is_some_and(|old| chunk.shares_changes_with(old));
            assert_eq!(json!(index), step["index"], "{label}");
            assert_eq!(
                json!([chunk.range(Side::A).start, block.at]),
                step["anchors"],
                "{label}"
            );
            assert_eq!(json!(same), step["sameChanges"], "{label}");
            assert_eq!(json!(same), step["sameWidget"], "{label}");
            assert_eq!(json!(block.gap.is_some()), step["gap"], "{label}");
            // The pin can split a row for a later chunk. Native plans always
            // use whole original rows, at their current byte positions.
            assert_eq!(
                block.lines.len(),
                if block.gap.is_some() { 2000 } else { count }
            );
            assert_eq!(block.lines[0].range.start, chunk.range(Side::A).start);
            if block.gap.is_none() {
                assert_eq!(
                    original_now.slice(block.lines[1000].range.clone()),
                    Some("old 1000 🍏")
                );
            }
            previous = Some(chunk.clone());
        }
    }
}

#[test]
fn no_expansion_for_absent_or_short_deletion_widgets() {
    let state = EditorState::with_extensions(
        "before cat after",
        unified_merge_view(UnifiedMergeConfig::new(Text::new("before dog after"))),
    )
    .unwrap();
    let inactive = EditorState::new("before cat after");
    let mut widgets = UnifiedMergeDeletionState::default();
    let current = chunks(&state);
    assert!(!widgets.expand(&inactive, &current[0]).unwrap());
    assert!(widgets.plan(&inactive, 0, true, true).unwrap().is_none());
    assert!(widgets.plan(&state, 1, true, true).unwrap().is_none());
    assert!(!widgets.expand(&state, &current[0]).unwrap());
    let block = widgets.plan(&state, 0, false, true).unwrap().unwrap();
    assert!(block.lines.is_empty());
    assert!(block.gap.is_none());
    let block = widgets.plan(&state, 0, false, false).unwrap().unwrap();
    assert_eq!(block.lines.len(), 1);
    assert!(block.gap.is_none());
}

fn chunks(state: &EditorState) -> Arc<[Chunk]> {
    get_chunks(state).unwrap().unwrap().0
}

fn edit(state: &mut EditorState, side: Side, change: Change) {
    let changes = ChangeSet::single(change).unwrap();
    let tx = if side == Side::B {
        Transaction::new(changes)
    } else {
        Transaction::default().with_effects([original_doc_change_effect(state, changes).unwrap()])
    };
    state.update(tx).unwrap();
}
