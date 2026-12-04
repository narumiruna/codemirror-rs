//! Fresh chunks and revert plans from SHA-512-verified Merge 6.13.0 and State 6.7.6.
use codemirror_merge::{DiffConfig, Side, Utf16Chunk, Utf16Diff, Utf16DiffChange};
use codemirror_state::{
    EditError,
    utf16::{EditorSelection, EditorState, StateConfig, Text, TextInput},
};
use serde_json::{Value, from_value, json};

const FIXTURE: &str = include_str!("fixtures/merge_chunk_utf16.jsonl");

fn state(doc: &Value, separator: &Value) -> EditorState {
    let lines: Vec<Vec<u16>> = from_value(doc.clone()).unwrap();
    let lines = lines.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let text = Text::from_lines(&lines).unwrap();
    let separator: Vec<u16> = from_value(separator.clone()).unwrap();
    EditorState::new_with_config(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        StateConfig::new(&separator, false),
    )
    .unwrap()
}

fn change([from_a, to_a, from_b, to_b]: [usize; 4]) -> Utf16DiffChange {
    Utf16DiffChange {
        a: from_a..to_a,
        b: from_b..to_b,
    }
}

fn assert_chunks(states: [&EditorState; 2], chunks: &[Utf16Chunk], row: &Value) {
    let name = row["name"].as_str().unwrap();
    let docs = states.map(|state| state.text().to_units());
    let mut ends = [0, 0];
    let mut absolute = Vec::new();
    let snapshot: Vec<Value> = chunks
        .iter()
        .map(|chunk| {
            let [a, b] = [Side::A, Side::B].map(|side| chunk.range(side));
            let ends_in_doc = [chunk.end(Side::A), chunk.end(Side::B)];
            for (i, range) in [&a, &b].into_iter().enumerate() {
                assert!(range.start <= ends_in_doc[i] && ends_in_doc[i] <= docs[i].len(), "{name}");
                assert!(range.end <= docs[i].len() + 1, "{name}");
            }
            for ch in chunk.absolute_changes() {
                let [a, b] = [&ch.a, &ch.b];
                assert!(docs[0].get(a.clone()).is_some() && docs[1].get(b.clone()).is_some(), "{name}");
                assert!(ends[0] <= a.start && ends[1] <= b.start, "{name}");
                assert_eq!(docs[0][ends[0]..a.start], docs[1][ends[1]..b.start], "{name}");
                ends = [a.end, b.end];
                absolute.push([a.start, a.end, b.start, b.end]);
            }
            json!({
                "range": [a.start, a.end, b.start, b.end],
                "end": ends_in_doc,
                "changes": chunk.changes().iter().map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end]).collect::<Vec<_>>(),
                "precise": chunk.precise(),
            })
        })
        .collect();
    assert_eq!(docs[0][ends[0]..], docs[1][ends[1]..], "{name}");
    assert_eq!(json!(absolute), row["changes"], "{name}: absolute changes");
    assert_eq!(json!(snapshot), row["snapshot"], "{name}: chunks");
    for (i, chunk) in chunks.iter().enumerate() {
        for (dest, side) in [Side::A, Side::B].into_iter().enumerate() {
            let target = states[dest].text();
            let plan = chunk.revert_changes(states[0], states[1], side).unwrap();
            let oracle = &row["plans"][i][dest];
            let [from, to]: [usize; 2] = from_value(oracle["range"].clone()).unwrap();
            let insert: Vec<Vec<u16>> = from_value(oracle["insert"].clone()).unwrap();
            assert_eq!(plan.length(), target.len(), "{name}");
            let mut edits = plan.iter_changes(true);
            if from == to && insert == [Vec::<u16>::new()] {
                assert!(edits.next().is_none(), "{name}");
            } else {
                let (range, _, payload) = edits.next().unwrap();
                assert_eq!(range, from..to, "{name}");
                assert_eq!(payload.to_lines(), insert, "{name}");
                assert!(edits.next().is_none(), "{name}");
            }
            assert_eq!(
                json!(plan.apply(target).unwrap().to_lines()),
                oracle["result"],
                "{name}"
            );
        }
    }
}

#[test]
fn pinned_fresh_chunks_and_revert_plans() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let a = state(&row["docs"][0], &row["separators"][0]);
        let b = state(&row["docs"][1], &row["separators"][1]);
        let scan_limit = from_value(row["scanLimit"].clone()).unwrap();
        let diff = Utf16Diff {
            changes: from_value::<Vec<[usize; 4]>>(row["changes"].clone())
                .unwrap()
                .into_iter()
                .map(change)
                .collect(),
            precise: row["snapshot"][0]["precise"].as_bool().unwrap_or(true),
        };
        // Replay the pinned display ranges independently of the native search.
        let from_diff = Utf16Chunk::build_from_diff(a.text(), b.text(), diff).unwrap();
        assert_chunks([&a, &b], &from_diff, &row);
        if row["override"] == false {
            let config = DiffConfig { scan_limit };
            let stock = Utf16Chunk::build_with_config(a.text(), b.text(), config);
            assert_eq!(stock, from_diff, "{}: stock diff", row["name"]);
            if config == DiffConfig::default() {
                assert_eq!(Utf16Chunk::build(a.text(), b.text()), stock);
            }
        }
    }
}

#[test]
fn checked_unit_ranges_reject_invalid_scripts() {
    let a = Text::from_lines(&[&[0xd83d, 0xde00, 11, 12]]).unwrap();
    let b = Text::from_lines(&[&[0xd83d, 0xde01, 11, 13]]).unwrap();
    for script in [
        vec![[1, 5, 1, 4]],               // out of bounds
        vec![[1, 4, 1, 5]],               // out of bounds on B
        vec![[2, 1, 2, 3]],               // reversed
        vec![[1, 3, 1, 3], [2, 4, 2, 4]], // overlapping
        vec![[3, 4, 3, 4], [1, 2, 1, 2]], // unordered
        vec![[2, 4, 2, 4]],               // unequal prefix
        vec![[0, 1, 0, 1], [3, 4, 3, 4]], // unequal interior gap
        vec![[1, 2, 1, 2]],               // unequal suffix
        vec![[1, 4, 0, 4]],               // unequal gap length
        vec![],
    ] {
        let diff = Utf16Diff {
            changes: script.iter().copied().map(change).collect(),
            precise: true,
        };
        assert_eq!(
            Utf16Chunk::build_from_diff(&a, &b, diff),
            Err(EditError::InvalidRange),
            "{script:?}"
        );
    }
    let changes = vec![change([1, 2, 1, 2]), change([3, 4, 3, 4])];
    let diff = Utf16Diff {
        changes: changes.clone(),
        precise: false,
    };
    let chunks = Utf16Chunk::build_from_diff(&a, &b, diff).unwrap();
    assert!(!chunks[0].precise());
    assert_eq!(chunks[0].absolute_changes().collect::<Vec<_>>(), changes);
}
