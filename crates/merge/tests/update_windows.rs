//! Callback slices and chunk ranges from the SHA-512-verified merge 6.13.0 pin.
//! Regenerate with `tests/fixtures/merge_update_windows.mjs` and
//! `tests/fixtures/merge_unchanged_window_overlap.mjs`.

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, Mutex},
};

use codemirror_merge::{
    Chunk, DiffChange, DiffConfig, DiffOverride, MergeView, MergeViewConfig, Side,
    UnifiedMergeConfig, diff, get_chunks, get_original_doc, original_doc_change_effect,
    reject_chunk, unified_merge_view, unified_merge_view_with_override,
};
use codemirror_state::{
    Change, ChangeSet, ConfigurationError, EditError, EditorState, Text, Transaction,
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/merge_update_windows.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn array(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn texts(row: &Value) -> [Text; 2] {
    let pad = string(&row["pad"]).repeat(row["repeat"].as_u64().unwrap().try_into().unwrap());
    [0, 1].map(|index| Text::new(string(&row["template"][index]).replace("{pad}", &pad)))
}

fn edits(text: &Text, step: &Value) -> ChangeSet {
    ChangeSet::new(
        array(&step["edits"])
            .iter()
            .map(|edit| replacement(text, edit))
            .collect(),
    )
    .unwrap()
}

fn replacement(text: &Text, edit: &Value) -> Change {
    let needle = string(&edit[0]);
    let at = text.as_str().find(needle).unwrap();
    Change::new(at..at + needle.len(), string(&edit[1]))
}

fn snapshot(chunks: &[Chunk]) -> Value {
    let positions = |a: Range<usize>, b: Range<usize>| [a.start, a.end, b.start, b.end];
    json!(chunks
        .iter()
        .map(|chunk| json!({
            "range": positions(chunk.range(Side::A), chunk.range(Side::B)),
            "changes": chunk.changes().iter().map(|ch| positions(ch.a.clone(), ch.b.clone())).collect::<Vec<_>>(),
            "precise": chunk.precise(),
        }))
        .collect::<Vec<_>>())
}

struct Call {
    a: String,
    b: String,
    script: Option<Vec<DiffChange>>,
}

type Calls = Arc<Mutex<VecDeque<Call>>>;

fn prepare(calls: &Calls, step: &Value, [a, b]: &[Text; 2]) {
    for call in array(&step["calls"]) {
        let expected = if call["units"].is_array() {
            // The pin passed a lone surrogate. Native code must rebuild with
            // complete scalars instead, and still validate the returned ranges.
            Call {
                a: a.as_str().into(),
                b: b.as_str().into(),
                script: None,
            }
        } else {
            let [fa, ta, fb, tb]: [usize; 4] =
                serde_json::from_value(call["window"].clone()).unwrap();
            Call {
                a: a.as_str()[fa..ta].into(),
                b: b.as_str()[fb..tb].into(),
                script: Some(
                    array(&call["raw"])
                        .iter()
                        .map(|raw| {
                            let [fa, ta, fb, tb]: [usize; 4] =
                                serde_json::from_value(raw.clone()).unwrap();
                            DiffChange {
                                a: fa..ta,
                                b: fb..tb,
                            }
                        })
                        .collect(),
                ),
            }
        };
        calls.lock().unwrap().push_back(expected);
    }
}

fn callback(calls: &Calls, name: &str) -> DiffOverride {
    let calls = calls.clone();
    let name = name.to_owned();
    DiffOverride::new(move |a, b| {
        let expected = calls
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected diff callback");
        assert_eq!(
            (a.len(), b.len()),
            (expected.a.len(), expected.b.len()),
            "{name}: callback lengths"
        );
        assert!(
            a == expected.a && b == expected.b,
            "{name}: callback text differs"
        );
        expected.script.unwrap_or_else(|| diff(a, b).changes)
    })
}

#[test]
fn pair_replays_pinned_windows_in_callback_order() {
    for row in cases() {
        let name = string(&row["name"]);
        let mut docs = texts(&row);
        let steps = array(&row["steps"]);
        let calls = Calls::default();
        prepare(&calls, &steps[0], &docs);
        let [a, b] = docs.clone().map(EditorState::from_text);
        let mut pair =
            MergeView::new_with_override(a, b, MergeViewConfig::default(), callback(&calls, name))
                .unwrap();
        assert!(calls.lock().unwrap().is_empty(), "{name}: build");
        assert_eq!(snapshot(pair.chunks()), steps[0]["chunks"], "{name}: build");
        for step in &steps[1..] {
            let (side, index) = if step["side"] == "A" {
                (Side::A, 0)
            } else {
                (Side::B, 1)
            };
            let transactions = array(&step["edits"])
                .iter()
                .map(|edit| {
                    let changes = ChangeSet::single(replacement(&docs[index], edit)).unwrap();
                    changes.apply_to(&mut docs[index]).unwrap();
                    Transaction::new(changes)
                })
                .collect::<Vec<_>>();
            prepare(&calls, step, &docs);
            pair.dispatch_batch(side, transactions).unwrap();
            assert!(calls.lock().unwrap().is_empty(), "{name}: {side:?}");
            if step["chunks"].is_array() {
                assert_eq!(snapshot(pair.chunks()), step["chunks"], "{name}: {side:?}");
            } else {
                assert_eq!(pair.chunks(), Chunk::build(&docs[0], &docs[1]), "{name}");
            }
            let [a, b] = [Side::A, Side::B].map(|side| pair.state(side).text());
            assert_eq!([a, b], docs.each_ref(), "{name}: edited bytes");
            assert_chunk_round_trip(pair.chunks(), a, b, name);
        }
    }
}

#[test]
fn session_keeps_retained_chunks_before_a_rediff_separate() {
    assert_retained_chunks("retain-adjacent-before-window", Side::B);
}

#[test]
fn session_keeps_retained_chunks_after_a_rediff_separate() {
    assert_retained_chunks("retain-nearby-after-window-crlf", Side::A);
}

fn assert_retained_chunks(name: &str, side: Side) {
    let row = cases().find(|row| row["name"] == name).unwrap();
    let [a, b] = texts(&row);
    let [initial, step] = array(&row["steps"]) else {
        panic!("expected build and one edit for {name}");
    };
    let mut unified = EditorState::with_extensions(
        b.as_str(),
        unified_merge_view(UnifiedMergeConfig::new(a.clone())),
    )
    .unwrap();
    let mut pair = MergeView::new(
        EditorState::from_text(a.clone()),
        EditorState::from_text(b),
        MergeViewConfig::default(),
    )
    .unwrap();
    let cached = pair.chunks().to_vec();
    assert_eq!(snapshot(&cached), initial["chunks"]);
    let target = pair.state(side).text();
    let changes = edits(target, step);
    let desc = changes.desc(target.len()).unwrap();
    pair.dispatch(side, Transaction::new(changes.clone()))
        .unwrap();
    let tx = match side {
        Side::A => Transaction::default()
            .with_effects([original_doc_change_effect(&unified, changes).unwrap()]),
        Side::B => Transaction::new(changes),
    };
    unified.update(tx).unwrap();
    assert_eq!(snapshot(pair.chunks()), step["chunks"], "{name}: pair");
    let (chunks, _) = get_chunks(&unified).unwrap().unwrap();
    assert_eq!(snapshot(&chunks), step["chunks"], "{name}: unified");

    let (a, b) = (pair.state(Side::A).text(), pair.state(Side::B).text());
    let fresh = Chunk::build(a, b);
    assert_eq!(fresh.len(), 1, "{name}: full build still groups changes");
    assert_eq!(
        Chunk::update(&cached, a, b, side, &desc, DiffConfig::default()),
        fresh,
        "{name}: standalone update still coalesces chunks"
    );
    assert_chunk_round_trip(&chunks, a, b, name);
}

fn assert_chunk_round_trip(chunks: &[Chunk], a: &Text, b: &Text, name: &str) {
    let (mut into_a, mut into_b) = (a.clone(), b.clone());
    for chunk in chunks.iter().rev() {
        into_a = chunk.apply(&into_a, b, Side::A).unwrap();
        into_b = chunk.apply(a, &into_b, Side::B).unwrap();
    }
    assert_eq!((&into_a, &into_b), (b, a), "{name}: original bytes");
}

#[test]
fn unified_joins_adjacent_edits_before_checking_context_boundaries() {
    for cut in ["right", "left"] {
        let name = format!("adjacent-edits-skip-interior-surrogate-cut-on-{cut}");
        let row = cases().find(|row| row["name"] == name).unwrap();
        let mut docs = texts(&row);
        let steps = array(&row["steps"]);
        let calls = Calls::default();
        prepare(&calls, &steps[0], &docs);
        let mut state = EditorState::with_extensions(
            docs[1].as_str(),
            unified_merge_view_with_override(
                UnifiedMergeConfig::new(docs[0].clone()),
                callback(&calls, &name),
            ),
        )
        .unwrap();
        for step in &steps[1..] {
            let index = usize::from(step["side"] == "B");
            let edits = edits(&docs[index], step);
            let desc = edits.desc(docs[index].len()).unwrap();
            assert_eq!(desc.changed_ranges().count(), 2);
            edits.apply_to(&mut docs[index]).unwrap();
            prepare(&calls, step, &docs);
            let tx = if index == 0 {
                Transaction::default()
                    .with_effects([original_doc_change_effect(&state, edits).unwrap()])
            } else {
                Transaction::new(edits)
            };
            state.update(tx).unwrap();
            assert!(calls.lock().unwrap().is_empty(), "{name}");
            let (chunks, _) = get_chunks(&state).unwrap().unwrap();
            assert_eq!(snapshot(&chunks), step["chunks"], "{name}");
            let original = get_original_doc(&state).unwrap().unwrap();
            assert_eq!(
                [&original, state.text()],
                docs.each_ref(),
                "{name}: edited bytes"
            );
            assert_chunk_round_trip(&chunks, &original, state.text(), &name);
        }
    }
}

#[test]
fn unified_uses_the_previous_text_for_each_side_of_one_transaction() {
    let name = "disjoint-windows-retain-shifted-chunks";
    let row = cases().find(|row| row["name"] == name).unwrap();
    let mut docs = texts(&row);
    let steps = array(&row["steps"]);
    let calls = Calls::default();
    prepare(&calls, &steps[0], &docs);
    let mut state = EditorState::with_extensions(
        docs[1].as_str(),
        unified_merge_view_with_override(
            UnifiedMergeConfig::new(docs[0].clone()),
            callback(&calls, name),
        ),
    )
    .unwrap();
    assert!(calls.lock().unwrap().is_empty());
    let a = edits(&docs[0], &steps[1]);
    let b = edits(&docs[1], &steps[2]);
    let effect = original_doc_change_effect(&state, a.clone()).unwrap();
    a.apply_to(&mut docs[0]).unwrap();
    prepare(&calls, &steps[1], &docs);
    b.apply_to(&mut docs[1]).unwrap();
    prepare(&calls, &steps[2], &docs);
    state
        .update(Transaction::new(b).with_effects([effect]))
        .unwrap();
    assert!(calls.lock().unwrap().is_empty());
    let (chunks, side) = get_chunks(&state).unwrap().unwrap();
    assert_eq!(side, Side::B);
    assert_eq!(snapshot(&chunks), steps[2]["chunks"]);
}

#[test]
fn editing_half_a_crlf_falls_back_and_still_checks_the_override() {
    let pad = "😀 keep\r\n".repeat(300);
    let before = format!("{pad}mark\r\n{pad}");
    let at = pad.len() + "mark".len();
    let mut after = before.clone();
    after.remove(at);
    let calls = Calls::default();
    let mut pair = MergeView::new(
        EditorState::new(&before),
        EditorState::new(&before),
        MergeViewConfig::default(),
    )
    .unwrap();
    pair.reconfigure_diff_override(Some(callback(&calls, "CRLF fallback")));
    let tx = Transaction::new(ChangeSet::single(Change::new(at..at + 1, "")).unwrap());
    calls.lock().unwrap().push_back(Call {
        a: before.clone(),
        b: after.clone(),
        script: Some(Vec::new()),
    });
    assert!(matches!(
        pair.dispatch(Side::B, tx.clone()),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(pair.state(Side::B).text().as_str(), before);
    assert!(pair.chunks().is_empty());
    calls.lock().unwrap().push_back(Call {
        a: before.clone(),
        b: after.clone(),
        script: None,
    });
    pair.dispatch(Side::B, tx).unwrap();
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(pair.state(Side::B).text().as_str(), after);
    assert_eq!(
        pair.chunks(),
        Chunk::build(pair.state(Side::A).text(), pair.state(Side::B).text())
    );
}

#[test]
fn unchanged_shared_window_context_keeps_reject_local() {
    assert_unchanged_window_overlap("default");
}

#[test]
fn unchanged_shared_window_context_preserves_exact_callback_windows() {
    assert_unchanged_window_overlap("traced");
}

fn assert_unchanged_window_overlap(mode: &str) {
    let row = include_str!("fixtures/merge_unchanged_window_overlap.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["mode"] == mode)
        .unwrap();
    let tail = format!("{}c\n{}\nd", "s".repeat(1000), "p".repeat(1999));
    let mut docs = [
        Text::new(format!("A\n{tail}")),
        Text::new(format!("B\n{tail}")),
    ];
    let [build, edit, reject] = array(&row["steps"]) else {
        panic!("expected build, edit, and reject");
    };
    let calls = Calls::default();
    let config = UnifiedMergeConfig::new(docs[0].clone());
    let extension = if mode == "traced" {
        prepare(&calls, build, &docs);
        unified_merge_view_with_override(config, callback(&calls, mode))
    } else {
        unified_merge_view(config)
    };
    let mut state = EditorState::with_extensions(docs[1].as_str(), extension).unwrap();
    let (initial, _) = get_chunks(&state).unwrap().unwrap();
    assert!(calls.lock().unwrap().is_empty());

    let changes = ChangeSet::new(
        array(&row["edits"])
            .iter()
            .map(|edit| {
                let pos = |i: usize| edit[i].as_u64().unwrap().try_into().unwrap();
                Change::new(pos(0)..pos(1), string(&edit[2]))
            })
            .collect(),
    )
    .unwrap();
    changes.apply_to(&mut docs[1]).unwrap();
    prepare(&calls, edit, &docs);
    state.update(Transaction::new(changes)).unwrap();
    let (after_edit, _) = get_chunks(&state).unwrap().unwrap();
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(state.text(), &docs[1]);

    docs[1] = docs[1].replace(0..1, "A").unwrap();
    prepare(&calls, reject, &docs);
    let transaction = reject_chunk(&state, Some(0)).unwrap().unwrap();
    state.update(transaction).unwrap();
    let (after_reject, _) = get_chunks(&state).unwrap().unwrap();
    let sample: String = array(&row["sampleAt"])
        .iter()
        .map(|pos| {
            let pos = usize::try_from(pos.as_u64().unwrap()).unwrap();
            state.text().slice(pos..pos + 1).unwrap()
        })
        .collect();
    assert_eq!(sample, row["sample"], "{mode}: reject at 0");
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(state.text(), &docs[1]);

    let mut previous: &[Chunk] = &[];
    for (step, chunks) in
        [build, edit, reject]
            .into_iter()
            .zip([&initial, &after_edit, &after_reject])
    {
        assert_eq!(snapshot(chunks), step["chunks"], "{mode}: chunk geometry");
        let retained: Vec<_> = chunks
            .iter()
            .map(|chunk| previous.iter().any(|old| old.shares_changes_with(chunk)))
            .collect();
        assert_eq!(json!(retained), step["retained"], "{mode}: chunk identity");
        previous = chunks;
    }
}

#[test]
fn disjoint_windows_on_one_line_take_the_full_rebuild_path() {
    let pad = "x".repeat(2_400);
    let before = format!("head\n{pad}-cat-{pad}-dog-{pad}\nfoot");
    let after = before.replace("cat", "lynx").replace("dog", "fox");
    let mut pair = MergeView::new(
        EditorState::new(&before),
        EditorState::new(&before),
        MergeViewConfig::default(),
    )
    .unwrap();
    let calls = Calls::default();
    pair.reconfigure_diff_override(Some(callback(&calls, "overlapping line padding")));
    calls.lock().unwrap().push_back(Call {
        a: before.clone(),
        b: after,
        script: None,
    });
    let edits = ChangeSet::new(
        [("cat", "lynx"), ("dog", "fox")]
            .map(|(needle, insert)| {
                let start = before.find(needle).unwrap();
                Change::new(start..start + needle.len(), insert)
            })
            .to_vec(),
    )
    .unwrap();
    pair.dispatch(Side::B, Transaction::new(edits)).unwrap();
    assert!(calls.lock().unwrap().is_empty());
    let (a, b) = (pair.state(Side::A).text(), pair.state(Side::B).text());
    assert_eq!(pair.chunks(), Chunk::build(a, b));
    assert_eq!(pair.chunks()[0].apply(a, b, Side::A).unwrap(), *b);
}

#[test]
fn invalid_second_exact_window_does_not_retry_or_publish() {
    let name = "disjoint-windows-retain-shifted-chunks";
    let row = cases().find(|row| row["name"] == name).unwrap();
    let mut docs = texts(&row);
    let start = docs[0].clone();
    let steps = array(&row["steps"]);
    let calls = Calls::default();
    prepare(&calls, &steps[0], &docs);
    let [a, b] = docs.clone().map(EditorState::from_text);
    let mut pair =
        MergeView::new_with_override(a, b, MergeViewConfig::default(), callback(&calls, name))
            .unwrap();
    let edits = edits(&docs[0], &steps[1]);
    edits.apply_to(&mut docs[0]).unwrap();
    prepare(&calls, &steps[1], &docs);
    calls.lock().unwrap().back_mut().unwrap().script = Some(Vec::new());
    assert!(matches!(
        pair.dispatch(Side::A, Transaction::new(edits)),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    ));
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(pair.state(Side::A).text(), &start);
    assert_eq!(snapshot(pair.chunks()), steps[0]["chunks"]);
}
