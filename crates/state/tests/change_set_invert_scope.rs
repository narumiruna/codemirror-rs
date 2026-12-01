use codemirror_state::{
    Assoc, Change, ChangeSet, EditError, EditorState, MapMode, Text, Transaction,
};
use serde_json::Value;

#[test]
fn concrete_inverse_requires_the_post_edit_byte_length() {
    let mut differences = Vec::new();
    for row in include_str!("fixtures/change_set_invert_scope.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let source = Text::new(row["source"].as_str().unwrap());
        let forward = if let Some(wire) = row.get("wire") {
            ChangeSet::from_utf16_json(wire, &source).unwrap()
        } else {
            let edits = row["edits"].as_array().unwrap().iter().map(|edit| {
                let from = usize::try_from(edit[0].as_u64().unwrap()).unwrap();
                let to = usize::try_from(edit[1].as_u64().unwrap()).unwrap();
                Change::new(from..to, edit[2].as_str().unwrap())
            });
            ChangeSet::new(edits.collect()).unwrap()
        };
        let mut after = source.clone();
        forward.apply_to(&mut after).unwrap();
        assert_eq!(after.as_str(), row["after"].as_str().unwrap(), "{name}");

        let inverse = forward.inverted(&source).unwrap();
        assert_eq!(
            inverse.to_utf16_json(&after).unwrap(),
            row["inverse"],
            "{name}"
        );
        if inverse
            .map_pos_mode(after.len() + 1, Assoc::Before, MapMode::Simple)
            .is_some()
        {
            differences.push(format!(
                "{name}: mapped a position past the edited document"
            ));
        }
        let mut restored = after.clone();
        inverse.apply_to(&mut restored).unwrap();
        assert_eq!(restored, source, "{name}");

        for attempt in row["attempts"].as_array().unwrap() {
            let input = attempt[0].as_str().unwrap();
            let mut peer = Text::new(input);
            let result = inverse.apply_to(&mut peer);
            if let Some(expected) = attempt[1].as_str() {
                assert_eq!(result, Ok(()), "{name}: apply to {input:?}");
                assert_eq!(peer.as_str(), expected, "{name}: apply to {input:?}");
            } else if result != Err(EditError::MismatchedLength) || peer.as_str() != input {
                differences.push(format!(
                    "{name}: apply to {input:?} returned {result:?} and produced {:?}",
                    peer.as_str()
                ));
            }
        }
    }
    assert!(differences.is_empty(), "\n{}", differences.join("\n"));
}

#[test]
fn applied_edit_reports_a_concrete_inverse() {
    let mut state = EditorState::new("abc");
    let changes = ChangeSet::single(Change::new(1..1, "😀")).unwrap();
    let applied = state.apply(Transaction::new(changes)).unwrap().unwrap();
    let mut wrong = Text::new("a😀bcd");
    assert_eq!(
        applied.inverse.apply_to(&mut wrong),
        Err(EditError::MismatchedLength)
    );
    assert_eq!(wrong.as_str(), "a😀bcd");
    let mut edited = state.text().clone();
    applied.inverse.apply_to(&mut edited).unwrap();
    assert_eq!(edited.as_str(), "abc");
}
