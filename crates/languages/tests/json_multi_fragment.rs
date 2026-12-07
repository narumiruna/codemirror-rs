use std::num::NonZeroUsize;

use codemirror_languages::{
    language::json::{JsonUnitClockScheduler, JsonUnitIdleClock, json_syntax_utf16},
    language_data::json_language,
};
use codemirror_state::utf16::{
    ChangePermission, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig, TextInput,
    TransactionChanges, TransactionSpec,
};
use codemirror_syntax::{SyntaxNode, SyntaxTree};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Value {
    let mut pending = vec![(0, tree.root())];
    let mut rows = Vec::new();
    while let Some((depth, node)) = pending.pop() {
        let r = node.range();
        rows.push([depth, usize::from(node.term()), r.start, r.end]);
        pending.extend(node.children().rev().map(|c| (depth + 1, c)));
    }
    json!(rows)
}

fn containers(tree: &SyntaxTree) -> Vec<SyntaxNode<'_>> {
    tree.root()
        .children()
        .next()
        .unwrap()
        .children()
        .filter(|n| matches!(n.name(), "Object" | "Array"))
        .collect()
}

fn publish(view: &mut EditorView, target: usize) {
    let worker = JsonUnitClockScheduler::view_worker();
    view.set_viewport(Viewport::new(view.state().text(), 0..target, []).unwrap())
        .unwrap();
    let ticket = worker.pending(view).unwrap().unwrap();
    let step = worker
        .run(
            view,
            &ticket,
            8192,
            JsonUnitIdleClock {
                now_ms: &mut || 1000,
                time_remaining_ms: None,
                input_pending: None,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(step.target, target);
    assert!(step.published);
}

fn document() -> String {
    let val = format!("\"{}\"", "x".repeat(1020));
    let gap = " ".repeat(60);
    let mut doc = format!(
        "[0,{gap}0,{{\"v\":{val}}},0,{gap}2,{gap}0,[{val},1],0,{gap}3,{gap}0,{{\"w\":{val}}},0"
    );
    doc.push_str(&" ".repeat(7900 - doc.len()));
    doc.push_str(",0]");
    doc
}

#[test]
fn view_worker_publishes_three_mapped_container_records() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/json_multi_fragment.json")).unwrap();
    let doc = document();
    let edits: Vec<usize> = serde_json::from_value(pin["edits"].clone()).unwrap();
    for strict in [false, true] {
        for (successive, allow) in [(false, false), (true, false), (true, true)] {
            let middle = pin["middle"].as_u64().unwrap() as usize;
            let filter = StateConfig::default().with_change_filter(move |_, _| {
                if allow {
                    ChangePermission::Allow
                } else {
                    ChangePermission::Protect(std::iter::once(middle..middle + 1).collect())
                }
            });
            let state = EditorState::new_with_extensions(
                TextInput::Units(&doc.encode_utf16().collect::<Vec<_>>()),
                EditorSelection::single(0, 0),
                Extension::group([
                    json_language()
                        .configure(Some(strict), None)
                        .stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap()),
                    filter.into(),
                ]),
            )
            .unwrap();
            let mut view = EditorView::new(state);
            publish(&mut view, pin["seedCut"].as_u64().unwrap() as usize);
            let seed = json_syntax_utf16(view.state()).unwrap().unwrap();
            assert_eq!(rows(seed.tree().raw()), pin["seed"]);
            assert!(seed.tree().raw().has_fragment_objects());
            let replace = |at| ChangeSpec {
                range: at..at + 1,
                insert: TextInput::Units(&[32, 49]),
            };
            if successive {
                for &at in edits.iter().rev() {
                    view.dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[replace(at)])),
                        ..Default::default()
                    }])
                    .unwrap();
                }
            } else {
                let changes: Vec<_> = edits.iter().copied().map(replace).collect();
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&changes)),
                    ..Default::default()
                }])
                .unwrap();
            }
            let before = json_syntax_utf16(view.state()).unwrap().unwrap();
            let update = view
                .dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                        range: middle..middle + 1,
                        insert: TextInput::Units(&[121]),
                    }])),
                    ..Default::default()
                }])
                .unwrap();
            assert_eq!(update.doc_changed(), allow);
            let edited = json_syntax_utf16(view.state()).unwrap().unwrap();
            if !allow {
                assert!(std::sync::Arc::ptr_eq(&before, &edited));
            }
            let prefix = rows(edited.tree().raw());
            let target = pin[if successive { "inside" } else { "cutoff" }]
                .as_u64()
                .unwrap() as usize;
            publish(&mut view, target);
            let hot = json_syntax_utf16(view.state()).unwrap().unwrap();
            assert_eq!(hot.parsed_to(), target);
            assert_eq!(rows(hot.tree().raw()), pin["warm"]);
            let identity: Vec<_> = containers(hot.tree().raw())
                .into_iter()
                .zip(containers(seed.tree().raw()))
                .map(|(a, b)| a.shares_record(b))
                .collect();
            assert_eq!(
                json!(identity),
                pin[if allow {
                    "changedIdentity"
                } else {
                    "identities"
                }]
            );
            assert_eq!(rows(edited.tree().raw()), prefix);
            assert_eq!(rows(seed.tree().raw()), pin["seed"]);
        }
    }
}

#[test]
fn synchronous_json_reuses_all_verified_interior_gaps() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/json_multi_fragment.json")).unwrap();
    let doc = document();
    let text = doc.encode_utf16().collect::<Vec<_>>();
    let mut edits: Vec<usize> = serde_json::from_value(pin["edits"].clone()).unwrap();
    edits.push(text.len() - 2);
    for strict in [false, true] {
        let state = EditorState::new_with_extensions(
            TextInput::Units(&text),
            EditorSelection::single(0, 0),
            json_language()
                .configure(Some(strict), None)
                .utf16_extension(),
        )
        .unwrap();
        let old = json_syntax_utf16(&state).unwrap().unwrap();
        let changes: Vec<_> = edits
            .iter()
            .map(|&at| ChangeSpec {
                range: at..at + 1,
                insert: TextInput::Units(if at == text.len() - 2 {
                    &[49]
                } else {
                    &[32, 49]
                }),
            })
            .collect();
        let next = state
            .prepare_transaction(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&changes)),
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        let hot = json_syntax_utf16(&next).unwrap().unwrap();
        assert_eq!(rows(hot.tree().raw()), pin["full"]);
        assert_eq!(hot.tree().raw().reused_subtrees(), 3);
        assert!(
            containers(hot.tree().raw())
                .iter()
                .zip(containers(old.tree().raw()))
                .all(|(a, b)| a.shares_record(b))
        );
    }
}
