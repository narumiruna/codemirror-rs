//! Replay zero-width change protection from @codemirror/state 6.7.6.

use codemirror_state::{
    Assoc, ChangePermission, EditError, EditorSelection, EditorState, Extension, MapMode, Text,
    Transaction, change_filter,
};
use serde_json::{Value, json};

#[test]
fn protection_points_preserve_replacement_mapping_boundaries() {
    for line in include_str!("fixtures/change_filter_point_protection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let id = row["id"].as_str().unwrap();
        let source = Text::new(row["source"].as_str().unwrap());
        let lists: Vec<Vec<(usize, usize)>> = serde_json::from_value(row["lists"].clone()).unwrap();
        let extensions = Extension::group(lists.into_iter().map(|ranges| {
            let permission =
                ChangePermission::Protect(ranges.into_iter().map(|(from, to)| from..to).collect());
            change_filter(move |_, _| permission.clone())
        }));
        let cursor: usize = serde_json::from_value(row["cursor"].clone()).unwrap();
        let mut state = EditorState::create_from_text(
            source.clone(),
            Some(EditorSelection::single(cursor, cursor)),
            extensions,
        )
        .unwrap();
        let (from, to, insert): (usize, usize, String) =
            serde_json::from_value(row["edit"].clone()).unwrap();
        let mut tr = Transaction::new(state.changes([(from..to, insert)]).unwrap());
        if row["filter"] == false {
            tr = tr.without_filtering();
        }
        let applied = state.apply(tr).unwrap().unwrap();
        assert_eq!(json!(state.text().as_str()), row["result"], "{id}");
        assert_eq!(json!(state.selection().main().head()), row["head"], "{id}");
        let accepted: Vec<_> = applied
            .forward
            .changes()
            .map(|(range, insert)| (range.start, range.end, insert))
            .collect();
        assert_eq!(json!(accepted), row["accepted"], "{id}");
        let desc = applied.forward.desc(source.len()).unwrap();
        let probes: Vec<usize> = serde_json::from_value(row["probes"].clone()).unwrap();
        let mapped: Vec<_> = probes
            .into_iter()
            .map(|pos| {
                [MapMode::Simple, MapMode::TrackDel]
                    .into_iter()
                    .flat_map(|mode| {
                        [Assoc::Before, Assoc::After].map(|assoc| desc.map_pos(pos, assoc, mode))
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(json!(mapped), row["mapped"], "{id}");
        let mut reverted = state.text().clone();
        applied.inverse.apply_to(&mut reverted).unwrap();
        assert_eq!(reverted, source, "{id}");
    }
}

#[test]
fn invalid_protection_points_leave_text_and_selection_unchanged() {
    let source = Text::new("a💡bc\r\nz");
    let selection = EditorSelection::single(5, 5);
    for at in [2, source.len() + 1] {
        let mut state = EditorState::create_from_text(
            source.clone(),
            Some(selection.clone()),
            change_filter(move |_, _| ChangePermission::Protect(std::iter::once(at..at).collect())),
        )
        .unwrap();
        let tr = Transaction::new(state.changes([(1..7, "Ω🦊")]).unwrap());
        assert_eq!(state.update(tr), Err(EditError::InvalidRange));
        assert_eq!(state.text(), &source);
        assert_eq!(state.selection(), &selection);
    }
}
