//! Relative change identity from SHA-512-verified @codemirror/merge 6.13.0.
//! Regenerate with `tests/fixtures/merge_retained_changes.mjs`.

use std::sync::Arc;

use codemirror_merge::{
    Chunk, DiffOverride, MergeView, MergeViewConfig, Side, UnifiedMergeConfig, accept_chunk, diff,
    get_chunks, get_original_doc, original_doc_change_effect, reject_chunk, unified_merge_view,
};
use codemirror_state::{Change, ChangeSet, EditorSelection, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn keeps_relative_change_identity_through_edits_and_chunk_actions() {
    for row in include_str!("fixtures/merge_retained_changes.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let separator = row["separator"].as_str().unwrap();
        let pad = row["pad"]
            .as_str()
            .unwrap()
            .repeat(row["repeat"].as_u64().unwrap().try_into().unwrap());
        let raw = [0, 1].map(|i| {
            row["template"][i]
                .as_str()
                .unwrap()
                .replace("{pad}", &pad)
                .replace('\n', separator)
        });
        let edited = if row["edited"] == "A" {
            Side::A
        } else {
            Side::B
        };
        let pane = usize::from(edited == Side::B);
        let [a, b] = raw.each_ref().map(Text::new);
        let mut pair = MergeView::new(
            EditorState::from_text(a.clone()),
            EditorState::from_text(b.clone()),
            MergeViewConfig {
                revert_to: Some(edited),
                ..MergeViewConfig::default()
            },
        )
        .unwrap();
        let mut unified =
            EditorState::create_from_text(b, None, unified_merge_view(UnifiedMergeConfig::new(a)))
                .unwrap();
        let mut old_pair: Arc<[Chunk]> = Arc::default();
        let mut old_unified: Arc<[Chunk]> = Arc::default();
        let mut expected_docs = raw.clone();
        for step in row["steps"].as_array().unwrap() {
            let action = step["action"].as_str().unwrap();
            let name = format!("{edited:?} {action}");
            match action {
                "build" => {
                    // Independent sessions have equal chunk values, not shared widget keys.
                    let (chunks, _) = get_chunks(&unified).unwrap().unwrap();
                    assert_eq!(pair.chunks(), &*chunks);
                    assert!(!pair.chunks()[0].shares_changes_with(&chunks[0]));
                }
                "selection" => {
                    let select =
                        Transaction::default().with_selection(EditorSelection::single(1, 1));
                    pair.dispatch(Side::B, select.clone()).unwrap();
                    unified.update(select).unwrap();
                }
                "insert" | "replace" => {
                    let old = &expected_docs[pane];
                    let (range, insert) = if action == "insert" {
                        let needle = row["needle"].as_str().unwrap();
                        let at = old.find(needle).unwrap();
                        (
                            at..at + needle.len(),
                            row["insert"].as_str().unwrap().into(),
                        )
                    } else {
                        (0..old.len(), old.replace("finish", "final"))
                    };
                    expected_docs[pane].replace_range(range.clone(), &insert);
                    let changes = ChangeSet::single(Change::new(range, insert)).unwrap();
                    pair.dispatch(edited, Transaction::new(changes.clone()))
                        .unwrap();
                    let tx = match edited {
                        Side::A => Transaction::default()
                            .with_effects([original_doc_change_effect(&unified, changes).unwrap()]),
                        Side::B => Transaction::new(changes),
                    };
                    unified.update(tx).unwrap();
                }
                "restore" => {
                    let control = pair.revert_controls().nth(2).unwrap();
                    let position = Some(control.positions[1]);
                    assert!(pair.revert(control.chunk).unwrap());
                    let tx = match edited {
                        Side::A => accept_chunk(&unified, position),
                        Side::B => reject_chunk(&unified, position),
                    };
                    unified.update(tx.unwrap().unwrap()).unwrap();
                    expected_docs.clone_from(&raw);
                }
                _ => unreachable!(),
            }
            let (pair_chunks, side_a) = get_chunks(pair.state(Side::A)).unwrap().unwrap();
            let (peer_chunks, side_b) = get_chunks(pair.state(Side::B)).unwrap().unwrap();
            assert_eq!([side_a, side_b], [Side::A, Side::B]);
            assert!(Arc::ptr_eq(&pair_chunks, &peer_chunks), "{name}");
            assert_eq!(pair_chunks.as_ref(), pair.chunks(), "{name}");
            let (unified_chunks, side) = get_chunks(&unified).unwrap().unwrap();
            assert_eq!(side, Side::B);
            assert_snapshot(&old_pair, &pair_chunks, step, &format!("pair {name}"));
            assert_snapshot(
                &old_unified,
                &unified_chunks,
                step,
                &format!("unified {name}"),
            );
            (old_pair, old_unified) = (pair_chunks, unified_chunks);

            let original = get_original_doc(&unified).unwrap().unwrap();
            let pair_docs = [Side::A, Side::B].map(|side| pair.state(side).text().as_str());
            let expected_docs = expected_docs.each_ref().map(String::as_str);
            assert_eq!(pair_docs, expected_docs, "{name}");
            assert_eq!(
                [original.as_str(), unified.text().as_str()],
                expected_docs,
                "{name}"
            );
        }
    }
}

#[test]
fn standalone_join_does_not_change_the_retained_snapshot() {
    let pad = "x".repeat(1001);
    let a = Text::new(format!("left A\n{pad}cat !\nfoot"));
    let mut b = Text::new(format!("left B\n{pad}cat !\nfoot"));
    let cached = Chunk::build(&a, &b);
    assert_eq!(cached.len(), 1);
    let old_changes = cached[0].changes().to_vec();
    let at = b.as_str().find("cat").unwrap();
    let change = ChangeSet::single(Change::new(at..at + 3, "tiger")).unwrap();
    let desc = change.desc(b.len()).unwrap();
    change.apply_to(&mut b).unwrap();
    let diff_override = DiffOverride::new(|a, b| {
        assert!(
            a.starts_with('x') && b.starts_with('x'),
            "retained prefix excluded"
        );
        diff(a, b).changes
    });
    let joined =
        Chunk::update_with_override(&cached, &a, &b, Side::B, &desc, &diff_override).unwrap();
    assert_eq!(joined, Chunk::build(&a, &b));
    assert_eq!(joined.len(), 1);
    assert_eq!(&joined[0].changes()[..old_changes.len()], old_changes);
    assert!(joined[0].changes().len() > old_changes.len());
    assert_eq!(cached[0].changes(), old_changes);
    assert!(!cached[0].shares_changes_with(&joined[0]));
}

fn assert_snapshot(previous: &Arc<[Chunk]>, chunks: &Arc<[Chunk]>, step: &Value, name: &str) {
    assert_eq!(
        json!(Arc::ptr_eq(previous, chunks)),
        step["sameList"],
        "{name}"
    );
    let snapshot: Vec<_> = chunks
        .iter()
        .map(|chunk| {
            let key = previous
                .iter()
                .position(|old| old.shares_changes_with(chunk));
            let [a, b] = [Side::A, Side::B].map(|side| chunk.range(side));
            let changes: Vec<_> = chunk
                .absolute_changes()
                .map(|c| [c.a.start, c.a.end, c.b.start, c.b.end])
                .collect();
            json!({
                "previous": key.map_or(-1, |idx| isize::try_from(idx).unwrap()),
                "range": [a.start, a.end, b.start, b.end],
                "changes": changes,
            })
        })
        .collect();
    assert_eq!(json!(snapshot), step["chunks"], "{name}");
}
