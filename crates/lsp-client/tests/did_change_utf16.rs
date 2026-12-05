use codemirror_lsp_client::{LspError, SyncKind, content_changes_utf16};
use codemirror_state::utf16::{Change, ChangeSet, Text};
use serde_json::{Value, json};

fn from_lines(mut lines: Vec<Vec<u16>>, tail: usize) -> Text {
    lines
        .last_mut()
        .unwrap()
        .extend(std::iter::repeat_n(120, tail));
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

#[test]
fn wire_change_content_matches_the_pinned_unit_ranges() {
    for line in include_str!("fixtures/did_change_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let before = from_lines(
            serde_json::from_value(row["lines"].clone()).unwrap(),
            row["tail"].as_u64().unwrap() as usize,
        );
        let specs: Vec<(usize, usize, Vec<Vec<u16>>)> =
            serde_json::from_value(row["edits"].clone()).unwrap();
        let changes = ChangeSet::of(
            before.len(),
            specs
                .into_iter()
                .map(|(from, to, insert)| Change::new(from..to, from_lines(insert, 0))),
        )
        .unwrap();
        assert_eq!(
            changes.new_length(),
            row["length"].as_u64().unwrap() as usize
        );
        let mode = match row["mode"].as_str().unwrap() {
            "none" => SyncKind::None,
            "full" => SyncKind::Full,
            "incremental" => SyncKind::Incremental,
            _ => unreachable!(),
        };
        let events = content_changes_utf16(&before, &changes, mode)
            .unwrap()
            .into_iter()
            .map(|event| {
                let position = |pos: codemirror_lsp_client::Position| {
                    json!({"line": pos.line, "character": pos.character})
                };
                let range = event.range.map(|range| {
                    json!({"start": position(range.start), "end": position(range.end)})
                });
                json!({"range": range, "text": event.text})
            })
            .collect::<Vec<_>>();
        assert_eq!(json!(events), row["events"], "{}", row["name"]);
    }
}

#[test]
fn invalid_length_does_not_produce_content_events() {
    let doc = from_lines(vec![vec![0xd800, 13, 10]], 0);
    let changes = ChangeSet::of(4, [Change::new(0..4, Text::default())]).unwrap();
    assert_eq!(
        content_changes_utf16(&doc, &changes, SyncKind::Incremental),
        Err(LspError::InvalidChangeSet)
    );
}
