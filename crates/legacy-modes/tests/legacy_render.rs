//! Exact highlight side of a byte editor state. Check the unit endpoints
//! independently of byte projection, including edits before a stored CRLF.

use codemirror_language::StreamSettings;
use codemirror_legacy_modes::legacy_modes::{LegacyExport, LegacyMode};
use codemirror_state::{Change, ChangeSet, EditorState, Transaction};
use serde_json::{Value, json};

fn check(state: &EditorState, mode: LegacyMode, expected: &Value) {
    let settings = StreamSettings {
        tab_size: 8.try_into().unwrap(),
        indent_unit: 3,
    };
    let text = state.text();
    let spans = mode.render(text, settings).unwrap();
    let mut boundaries = vec![Some(0)];
    let mut chars = text.as_str().char_indices().peekable();
    while let Some((from, ch)) = chars.next() {
        if ch == '\r' && chars.next_if(|(_, ch)| *ch == '\n').is_some() {
            boundaries.push(Some(from + 2));
        } else {
            if ch.len_utf16() == 2 {
                boundaries.push(None);
            }
            boundaries.push(Some(from + ch.len_utf8()));
        }
    }
    let actual = spans
        .into_iter()
        .map(|s| {
            let range = boundaries[s.units.start]
                .zip(boundaries[s.units.end])
                .map(|(a, b)| a..b);
            assert_eq!(s.bytes, range, "{mode:?} {:?}", s.units);
            let tags = s
                .tags
                .iter()
                .map(|tag| {
                    let mut name = tag.name().to_owned();
                    for m in tag.modifiers() {
                        name.push('.');
                        name.push_str(&format!("{m:?}").to_ascii_lowercase());
                    }
                    name
                })
                .collect::<Vec<_>>();
            json!([s.units.start, s.units.end, tags])
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(actual), *expected, "{mode:?}");
}

#[test]
fn render_stock_exports_from_the_accepted_scalar_snapshot() {
    let mut checked = 0;
    for row in include_str!("fixtures/legacy_edit_matrix.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let (module, name) = if let Some(id) = row["renderMode"].as_array() {
            (&id[0], &id[1])
        } else if row["module"].is_string() {
            (&row["module"], &row["name"])
        } else {
            continue;
        };
        let Some(LegacyExport::Mode(mode)) = LegacyExport::from_export(
            &format!("@codemirror/legacy-modes/mode/{}", module.as_str().unwrap()),
            name.as_str().unwrap(),
        ) else {
            panic!("{name}")
        };
        let source = row["source"].as_str().unwrap().replace('\n', "\r\n");
        let remove = row["remove"].as_str().unwrap();
        let insert = row["insert"].as_str().unwrap();
        let at = source.find(remove).unwrap();
        let mut state = EditorState::new(source.clone());
        check(&state, mode, &row["before"]["spans"]);
        for (stage, old, new) in [("after", remove, insert), ("before", insert, remove)] {
            state
                .update(Transaction::new(
                    ChangeSet::single(Change::new(at..at + old.len(), new)).unwrap(),
                ))
                .unwrap();
            check(&state, mode, &row[stage]["spans"]);
            assert_eq!(
                state.text().as_str(),
                if stage == "before" {
                    source.clone()
                } else {
                    source.replacen(remove, insert, 1)
                }
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 144 + 1);
}
