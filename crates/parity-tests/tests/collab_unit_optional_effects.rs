use codemirror_rs::{
    Assoc, MapMode,
    utf16::{
        StateEffectType,
        collab::{AuthorityUpdate, Update, UpdateDescription, rebase_pinned_updates_borrowed},
    },
};
use serde_json::{Value, json};

#[test]
fn pinned_rebase_preserves_optional_effects() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/collab_unit_optional_effects.jsonl")).unwrap();
    let mark = StateEffectType::with_mapping(|value: &Value, changes| {
        let pos = usize::try_from(value.as_u64()?).ok()?;
        changes
            .map_pos(pos, Assoc::Before, MapMode::Simple)
            .map(|pos| json!(pos))
    });
    let decode = |entry: &Value| {
        let update = Update::from_changes_json(
            entry["clientID"].as_str().unwrap(),
            &entry["changes"].to_string(),
        )
        .unwrap();
        if let Some(effects) = entry["effects"].as_array() {
            update.with_effects(effects.iter().cloned().map(|value| mark.of(value)))
        } else {
            update
        }
    };
    let show = |updates: &[Update]| -> Vec<Value> {
        updates
            .iter()
            .map(|update| {
                let effects = update.effects_payload().map(|effects| {
                    effects
                        .iter()
                        .map(|effect| effect.get(&mark).unwrap())
                        .collect::<Vec<_>>()
                });
                let changes: Value = serde_json::from_str(&update.changes().to_json()).unwrap();
                json!({"clientID": update.client_id(), "changes": changes, "effects": effects})
            })
            .collect()
    };
    let submitted: Vec<_> = fixture["submitted"]
        .as_array()
        .unwrap()
        .iter()
        .map(decode)
        .collect();
    assert_eq!(json!(show(&submitted)), fixture["submitted"]);
    let peer = decode(&fixture["peer"]);
    for (history, expected) in [
        (Some(AuthorityUpdate::Full(&peer)), "full"),
        (
            Some(AuthorityUpdate::Description(UpdateDescription {
                client_id: peer.client_id().unwrap(),
                changes: peer.changes().desc(),
            })),
            "described",
        ),
        (None, "submitted"),
    ] {
        let rebased = rebase_pinned_updates_borrowed(&submitted, history.as_slice()).unwrap();
        assert_eq!(json!(show(&rebased)), fixture[expected], "{expected}");
    }
    let empty = [];
    let unchanged = rebase_pinned_updates_borrowed(&submitted, &[]).unwrap();
    let unchanged_empty =
        rebase_pinned_updates_borrowed(&empty, &[AuthorityUpdate::Full(&peer)]).unwrap();
    let suffix =
        rebase_pinned_updates_borrowed(&submitted, &[AuthorityUpdate::Full(&submitted[0])])
            .unwrap();
    assert_eq!(json!(show(&suffix)), fixture["suffix"]);
    assert_eq!(
        json!([
            std::ptr::eq(&unchanged[..], &submitted[..]),
            std::ptr::eq(&unchanged_empty[..], &empty[..]),
            std::ptr::eq(&suffix[0], &submitted[1]),
        ]),
        fixture["identity"]
    );
}
