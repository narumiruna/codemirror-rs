//! Replay change filtering of separate insertion sections in @codemirror/state 6.7.6.

use codemirror_state::{
    Assoc, Change, ChangePermission, ChangeSet, EditError, EditorSelection, EditorState, MapMode,
    StateEffectType, Transaction, change_filter,
};
use serde_json::{Value, json};

#[test]
fn allow_and_bypass_preserve_insertion_sections() {
    check("allow");
    check("bypass");
}

#[test]
fn empty_protection_joins_insertion_sections() {
    check("empty-protection");
}

#[test]
fn protection_joins_insertions_at_endpoints_but_rejects_interior_insertions() {
    check("protected-endpoints");
    check("protected-interior");
}

fn check(id: &str) {
    let row = include_str!("fixtures/change_filter_insertion_sections.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["id"] == id)
        .unwrap();
    let permission = if row["protect"] == true {
        ChangePermission::Allow
    } else {
        let endpoints: Vec<(usize, usize)> =
            serde_json::from_value(row["protect"].clone()).unwrap();
        ChangePermission::Protect(endpoints.into_iter().map(|(from, to)| from..to).collect())
    };
    let protected = matches!(permission, ChangePermission::Protect(_)) && row["filter"] == true;
    let source = row["source"].as_str().unwrap();
    let state = EditorState::with_extensions(source, change_filter(move |_, _| permission.clone()))
        .unwrap();
    let wire = ChangeSet::from_utf16_json(&row["input"], state.text()).unwrap();
    let native = ChangeSet::new(
        wire.changes()
            .map(|(range, text)| Change::new(range.clone(), text))
            .collect(),
    )
    .unwrap();
    let markers: Vec<usize> = serde_json::from_value(row["inputEffects"].clone()).unwrap();
    let marker = StateEffectType::with_mapping(|&pos, desc| {
        desc.map_pos(pos, Assoc::Before, MapMode::TrackDel)
    });
    let head = *markers.last().unwrap();
    for (bound, changes) in [(true, wire), (false, native)] {
        let mut state = state.clone();
        let mut tr = Transaction::new(changes)
            .with_selection(EditorSelection::single(head, head))
            .with_effects(markers.iter().map(|&pos| marker.of(pos)));
        if row["filter"] == false {
            tr = tr.without_filtering();
        }
        let resolved = state.filter_transaction(tr).unwrap();
        let accepted = resolved.changes();
        assert_eq!(
            accepted.desc(source.len() + 1).err(),
            (bound || protected).then_some(EditError::MismatchedLength),
            "{id}: accepted change-set length"
        );
        let inverse = accepted.desc(source.len()).unwrap().inverted();
        let effects: Vec<_> = resolved
            .effects()
            .iter()
            .map(|effect| *effect.get(&marker).unwrap())
            .collect();
        let mapped: Vec<_> = effects
            .iter()
            .map(|&pos| inverse.map_pos(pos, Assoc::Before, MapMode::TrackDel))
            .collect();
        let wire = accepted.to_utf16_json(state.text()).unwrap();
        state.apply_resolved(resolved).unwrap();
        assert_eq!(
            json!([
                state.text().as_str(),
                state.selection().main().head(),
                wire,
                effects,
                mapped
            ]),
            json!([
                row["result"],
                row["head"],
                row["wire"],
                row["effects"],
                row["invertTrackDel"]
            ]),
            "{id} (bound: {bound})"
        );
    }
}
