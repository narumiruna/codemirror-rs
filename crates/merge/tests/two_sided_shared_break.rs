//! Replay chunk subchanges from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{
    Chunk, DiffChange, DiffConfig, DiffOverride, MergeView, MergeViewConfig, Side,
    UnifiedMergeConfig, accept_chunk, get_chunks, get_original_doc, original_doc_change_effect,
    reject_chunk, unified_merge_view, unified_merge_view_with_override,
};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn two_sided_changes_keep_a_shared_break_inside_the_chunk() {
    replay(false);
}

#[test]
fn a_shared_break_before_the_chunk_stays_outside_it() {
    replay(true);
}

fn replay(before_chunk: bool) {
    for line in include_str!("fixtures/merge_two_sided_shared_break.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if name.ends_with("chunk start") != before_chunk {
            continue;
        }
        let separator = row["separator"].as_str().unwrap();
        let raw = strings(&row["raw"]);
        let [a, b] = raw.map(Text::new);
        let checked = row["checked"].as_bool().unwrap().then(checked_override);
        let mut expected = row["chunks"].clone();
        if before_chunk {
            // The pin allows negative offsets relative to the chunk start.
            // The native range API clips a shared break outside the chunk.
            for side in [0, 2] {
                let from = byte(&expected[0]["changes"][0][side]);
                let chunk_start = byte(&expected[0]["ranges"][side]);
                assert_eq!(raw[side / 2].get(from..chunk_start), Some(separator));
                expected[0]["changes"][0][side] = json!(chunk_start);
            }
        }
        let check = |actual: &[Chunk], path: &str| {
            assert_eq!(geometry(actual), expected, "{name} {separator:?}: {path}");
        };
        check(&build(&a, &b, checked.as_ref()), "fresh build");
        let state = unified(raw, checked.as_ref());
        check(&get_chunks(&state).unwrap().unwrap().0, "fresh unified");
        for (i, side) in [Side::A, Side::B].into_iter().enumerate() {
            let step = &row["steps"][i];
            let initial = strings(&step["initial"]);
            let [old_a, old_b] = initial.map(Text::new);
            let from = byte(&step["from"]);
            let insert = step["insert"].as_str().unwrap();
            let edit = ChangeSet::single(Change::new(from..from + 1, insert)).unwrap();
            let desc = edit.desc(initial[i].len()).unwrap();
            let old = build(&old_a, &old_b, checked.as_ref());
            let updated = match &checked {
                Some(over) => Chunk::update_with_override(&old, &a, &b, side, &desc, over).unwrap(),
                None => Chunk::update(&old, &a, &b, side, &desc, DiffConfig::default()),
            };
            check(&updated, "standalone update");

            let [left, right] = initial.map(EditorState::new);
            let config = MergeViewConfig::default();
            let mut pair = match &checked {
                Some(over) => MergeView::new_with_override(left, right, config, over.clone()),
                None => MergeView::new(left, right, config),
            }
            .unwrap();
            pair.dispatch(side, Transaction::new(edit.clone())).unwrap();
            check(pair.chunks(), "side-by-side edit");
            assert_eq!(
                [Side::A, Side::B].map(|s| pair.state(s).text().as_str()),
                raw
            );

            let mut updated = unified(initial, checked.as_ref());
            let tx = if side == Side::A {
                Transaction::default()
                    .with_effects([original_doc_change_effect(&updated, edit).unwrap()])
            } else {
                Transaction::new(edit)
            };
            updated.update(tx).unwrap();
            check(&get_chunks(&updated).unwrap().unwrap().0, "unified edit");
            assert_eq!(get_original_doc(&updated).unwrap().unwrap(), a);
            assert_eq!(updated.text(), &b);
        }
        let at = Some(byte(&expected[0]["ranges"][2]));
        for (i, action) in [accept_chunk(&state, at), reject_chunk(&state, at)]
            .into_iter()
            .enumerate()
        {
            let mut acted = state.clone();
            acted.update(action.unwrap().unwrap()).unwrap();
            assert!(get_chunks(&acted).unwrap().unwrap().0.is_empty());
            let original = get_original_doc(&acted).unwrap().unwrap();
            assert_eq!(
                [original.as_str(), acted.text().as_str()],
                strings(&row["actions"][i])
            );
        }
    }
}

fn build(a: &Text, b: &Text, checked: Option<&DiffOverride>) -> Vec<Chunk> {
    match checked {
        Some(over) => Chunk::build_with_override(a, b, over).unwrap(),
        None => Chunk::build(a, b),
    }
}

fn unified([a, b]: [&str; 2], checked: Option<&DiffOverride>) -> EditorState {
    let config = UnifiedMergeConfig::new(Text::new(a));
    let extension = match checked {
        Some(over) => unified_merge_view_with_override(config, over.clone()),
        None => unified_merge_view(config),
    };
    EditorState::with_extensions(b, extension).unwrap()
}

fn checked_override() -> DiffOverride {
    DiffOverride::new(|a, b| {
        let lf = a.find('\n').unwrap();
        let from = lf - usize::from(a.as_bytes()[lf - 1] == b'\r');
        let word = from..lf + 4;
        let mut changes = Vec::new();
        if a.as_bytes()[0] != b.as_bytes()[0] {
            changes.push(DiffChange { a: 0..1, b: 0..1 });
        }
        if a[word.clone()] != b[word.clone()] {
            changes.push(DiffChange {
                a: word.clone(),
                b: word,
            });
        }
        changes
    })
}

fn geometry(chunks: &[Chunk]) -> Value {
    json!(chunks.iter().map(|chunk| {
        let [a, b] = [Side::A, Side::B].map(|side| chunk.range(side));
        json!({
            "ranges": [a.start, a.end, b.start, b.end],
            "precise": chunk.precise(),
            "changes": chunk.absolute_changes().map(|c| [c.a.start, c.a.end, c.b.start, c.b.end]).collect::<Vec<_>>(),
        })
    }).collect::<Vec<_>>())
}

fn strings(value: &Value) -> [&str; 2] {
    [0, 1].map(|i| value[i].as_str().unwrap())
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}
