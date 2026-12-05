use std::sync::{Arc, Mutex};

use codemirror_rs::utf16::{
    ChangeSet, EffectMap, StateEffect, StateEffectType, Text,
    collab::{
        AuthorityUpdate, EffectMapping, Replica, SharedEffectType, Update, UpdateDescription,
        rebase_pinned_updates,
    },
};
use serde_json::{Value, json};

#[test]
fn mapped_effects_keep_or_replace_their_values_as_in_the_pin() {
    let kinds = ["keep", "replace", "drop"];
    for row in include_str!("fixtures/collab_unit_effect_identity.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let map = |kind| {
            let calls = calls.clone();
            move |value: &u32, full| {
                calls.lock().unwrap().push(json!([kind, value, full]));
                match kind {
                    "keep" => EffectMap::Keep,
                    "replace" => EffectMap::Replace(value + 1),
                    _ => EffectMap::Drop,
                }
            }
        };
        let ordinary = kinds.map(|kind| {
            let map = map(kind);
            StateEffectType::with_mapping_result(move |value, _| map(value, false))
        });
        let shared = kinds.map(|kind| {
            let map = map(kind);
            SharedEffectType::with_mapping_result(move |value, changes| {
                map(value, matches!(changes, EffectMapping::Full(_)))
            })
        });
        let effects: Vec<StateEffect> = (0..3)
            .map(|i| {
                let value = 42 + i as u32;
                if mode == "direct" {
                    ordinary[i].of(value)
                } else {
                    shared[i].of(value)
                }
            })
            .collect();
        let changes = ChangeSet::from_json(r#"[1,[0,"P"],1]"#).unwrap();
        let peer = Update::new("b", changes);
        let mut replica = Replica::new("a", 0, Text::from_json(r#"["ab"]"#).unwrap());
        replica
            .apply_local_with_effects(ChangeSet::of(2, []).unwrap(), effects.clone())
            .unwrap();
        let mapped = match mode {
            "direct" => StateEffect::map_all(&effects, peer.changes().desc()),
            "receive" => {
                replica.receive_pinned_updates(0, &[peer]).unwrap();
                replica.sendable_updates()[0].effects().to_vec()
            }
            _ => {
                let over = if mode == "rebaseFull" {
                    AuthorityUpdate::Full(&peer)
                } else {
                    AuthorityUpdate::Description(UpdateDescription {
                        client_id: "b",
                        changes: peer.changes().desc(),
                    })
                };
                let rebased = rebase_pinned_updates(replica.sendable_updates(), &[over]).unwrap();
                rebased[0].effects().to_vec()
            }
        };
        assert_eq!(json!(*calls.lock().unwrap()), row["calls"], "{mode}");
        let result: Vec<_> = mapped
            .iter()
            .map(|effect| {
                let (i, value) = (0..3)
                    .find_map(|i| {
                        effect
                            .get(&ordinary[i])
                            .or_else(|| shared[i].get(effect))
                            .map(|value| (i, value))
                    })
                    .unwrap();
                json!([kinds[i], value, effect.same_value(&effects[i])])
            })
            .collect();
        assert_eq!(json!(result), row["result"], "{mode}");
    }
}
