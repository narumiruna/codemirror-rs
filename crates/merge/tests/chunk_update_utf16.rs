//! Warm chunk updates from SHA-512-verified Merge 6.13.0 and State 6.7.6.
use codemirror_merge::{DiffConfig, Side, Utf16Chunk};
use codemirror_state::{
    EditError,
    utf16::{Change, ChangeSet, Text},
};
use serde_json::{Value, from_value, json};

const FIXTURE: &str = include_str!("fixtures/merge_chunk_update_utf16.jsonl");

fn text(lines: &Value) -> Text {
    let lines: Vec<(Vec<u16>, usize)> = from_value(lines.clone()).unwrap();
    let lines = lines
        .iter()
        .map(|(units, repeat)| units.repeat(*repeat))
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Text::default();
    }
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn snapshot(chunks: &[Utf16Chunk]) -> Value {
    json!(chunks.iter().map(|chunk| {
        let a = chunk.range(Side::A);
        let b = chunk.range(Side::B);
        json!({
            "range": [a.start, a.end, b.start, b.end],
            "end": [chunk.end(Side::A), chunk.end(Side::B)],
            "changes": chunk.changes().iter().map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end]).collect::<Vec<_>>(),
            "precise": chunk.precise(),
        })
    }).collect::<Vec<_>>())
}

#[test]
fn pinned_warm_updates_match_ranges_precision_and_reuse() {
    for line in FIXTURE.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut docs = [text(&row["docs"][0]), text(&row["docs"][1])];
        let config = DiffConfig::default();
        let mut chunks = Utf16Chunk::build_with_config(
            &docs[0],
            &docs[1],
            DiffConfig {
                scan_limit: from_value(row["seedScan"].clone()).unwrap(),
            },
        );
        assert_eq!(snapshot(&chunks), row["seed"], "{name}: initial build");
        for (step, update) in row["updates"].as_array().unwrap().iter().enumerate() {
            let i = update["side"].as_u64().unwrap() as usize;
            let before = docs[i].clone();
            let edits = update["edits"].as_array().unwrap().iter().map(|edit| {
                let from = from_value(edit["from"].clone()).unwrap();
                let to = from_value(edit["to"].clone()).unwrap();
                Change::new(from..to, text(&edit["insert"]))
            });
            let changes = ChangeSet::of(before.len(), edits).unwrap();
            docs[i] = changes.apply(&before).unwrap();
            let next = Utf16Chunk::update(
                &chunks,
                &docs[0],
                &docs[1],
                [Side::A, Side::B][i],
                &before,
                &changes,
                config,
            )
            .unwrap();
            if let Some(fallback) = update.get("fallback") {
                // The pin groups each window against full logical lines, even
                // if its chunk ranges overlap. Reject that splice and rebuild.
                assert_ne!(&update["warm"], fallback, "{name}");
                assert_eq!(&snapshot(&next), fallback, "{name}: fallback step {step}");
                chunks = next;
                continue;
            }
            assert_eq!(snapshot(&next), update["warm"], "{name}: warm step {step}");
            let reused = next
                .iter()
                .map(|next| {
                    chunks
                        .iter()
                        .position(|old| std::ptr::eq(old.changes(), next.changes()))
                        .map_or(-1, |i| i as isize)
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(reused), update["reused"], "{name}: reuse step {step}");
            let fresh = Utf16Chunk::build_with_config(&docs[0], &docs[1], config);
            assert_eq!(
                next != fresh,
                update["differsFromFresh"].as_bool().unwrap(),
                "{name}: fresh step {step}"
            );
            chunks = next;
        }
    }
}

#[test]
fn update_rejects_malformed_inputs_including_empty_edits() {
    let a = Text::from_lines(&[&[0xd800], &[], &[1, 2]]).unwrap();
    let b = Text::from_lines(&[&[0xd800], &[], &[1, 3]]).unwrap();
    let chunks = Utf16Chunk::build(&a, &b);
    let insert = Text::from_lines(&[&[0xdc00]]).unwrap();
    let edit = ChangeSet::of(a.len(), [Change::new(0..1, insert)]).unwrap();
    let a_new = edit.apply(&a).unwrap();
    // Same flattened units as the real result, but two breaks are content LF.
    let wrong_lines = Text::from_lines(&[&a_new.to_units()]).unwrap();
    let empty = ChangeSet::of(a.len(), []).unwrap();
    let wrong_len = ChangeSet::of(a.len() - 1, []).unwrap();
    let config = DiffConfig::default();
    let update = |chunks: &[Utf16Chunk], before: &Text, after: &Text, edit: &ChangeSet| {
        Utf16Chunk::update(chunks, after, &b, Side::A, before, edit, config)
    };
    assert_eq!(
        update(&chunks, &a, &a_new, &wrong_len),
        Err(EditError::MismatchedLength)
    );
    assert_eq!(
        update(&chunks, &a, &Text::default(), &edit),
        Err(EditError::MismatchedLength)
    );
    assert_eq!(
        update(&chunks, &a, &a, &edit),
        Err(EditError::MismatchedSnapshot)
    );
    assert_eq!(
        update(&chunks, &a, &wrong_lines, &edit),
        Err(EditError::MismatchedSnapshot)
    );
    assert_eq!(
        update(&chunks, &a, &wrong_lines, &empty),
        Err(EditError::MismatchedSnapshot)
    );
    assert_eq!(update(&[], &a, &a, &empty), Err(EditError::InvalidRange));
    let duplicate = [chunks[0].clone(), chunks[0].clone()];
    assert_eq!(
        update(&duplicate, &a, &a_new, &edit),
        Err(EditError::InvalidRange)
    );
}
