use codemirror_rs::{
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, StateConfig, Text, TextInput,
        search::{SEARCH_REVEAL, goto_line},
    },
    view::ScrollStrategy,
};
use serde_json::Value;

#[test]
fn goto_line_matches_pinned_dialog_destinations_and_centering() {
    for line in include_str!("fixtures/search_utf16_goto_line.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let doc: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let text = Text::from_lines(&doc.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let start = row["start"].as_u64().unwrap() as usize;
        let name = row["name"].as_str().unwrap();
        let opening = EditorState::new_with_config(
            TextInput::Text(&text),
            EditorSelection::single(start, start),
            StateConfig::new(&[b':' as u16; 2], false),
        )
        .unwrap();
        let position = opening.text().line_at(start).unwrap().number;
        assert_eq!(
            position.to_string(),
            row["initial"].as_str().unwrap(),
            "{name}"
        );
        let current = row["move"].as_u64().map_or_else(
            || opening.clone(),
            |at| {
                let at = at as usize;
                opening
                    .update(
                        &ChangeSet::of(text.len(), []).unwrap(),
                        Some(EditorSelection::single(at, at)),
                    )
                    .unwrap()
                    .state
            },
        );
        let result = goto_line(&opening, row["input"].as_str().unwrap()).unwrap();
        if let Some(plan) = result {
            assert!(plan.changes.is_empty());
            assert!(!plan.scroll_into_view);
            let tx = plan.apply(&current).unwrap();
            let scroll = tx
                .effects
                .iter()
                .find_map(|effect| effect.get(&SEARCH_REVEAL))
                .unwrap();
            assert_eq!(scroll.y, ScrollStrategy::Center, "{name}");
            assert!(scroll.range.is_empty());
            assert_eq!("center", row["scroll"].as_str().unwrap(), "{name}");
            assert_eq!(
                scroll.range.head(),
                row["destination"].as_u64().unwrap() as usize,
                "{name}"
            );
            assert_eq!(
                tx.state.selection().main().head(),
                row["head"].as_u64().unwrap() as usize,
                "{name}"
            );
        } else {
            assert!(row["scroll"].is_null(), "{name}");
            assert_eq!(
                current.selection().main().head(),
                row["head"].as_u64().unwrap() as usize,
                "{name}"
            );
        }
        assert_eq!(row["closed"], true, "{name}");
    }
}

#[test]
fn planned_center_reveal_maps_without_rounding_units() {
    let text = Text::from_lines(&[&[0xd83d, 0xde00, 0xd800]]).unwrap();
    let opening = EditorState::new(text.clone(), EditorSelection::single(0, 0)).unwrap();
    let plan = goto_line(&opening, "1:1").unwrap().unwrap();
    let offset = plan.effects[0].get(&SEARCH_REVEAL).unwrap();
    assert_eq!(offset.range.head(), 1);
    let insert = Text::from_lines(&[&[0xdfff]]).unwrap();
    let before = ChangeSet::of(text.len(), [Change::new(0..0, insert.clone())]).unwrap();
    let mapped = plan.effects[0].map(before.desc()).unwrap();
    assert_eq!(mapped.get(&SEARCH_REVEAL).unwrap().range.head(), 2);
    let same = ChangeSet::of(text.len(), [Change::new(1..1, insert)]).unwrap();
    let mapped = plan.effects[0].map(same.desc()).unwrap();
    assert_eq!(mapped.get(&SEARCH_REVEAL).unwrap().range.head(), 1);
}
