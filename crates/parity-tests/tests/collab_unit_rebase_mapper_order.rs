use std::sync::{Arc, Mutex};

use codemirror_rs::{
    EditError,
    utf16::{
        Text,
        collab::{
            Authority, AuthorityError, AuthorityUpdate, EffectMapping, SharedEffectType, Update,
            UpdateDescription, rebase_pinned_updates, rebase_updates_mixed,
        },
    },
};
use serde_json::{Value, json};

#[test]
fn pinned_rebase_maps_the_first_update_before_rejecting_the_second() {
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let mark = SharedEffectType::with_mapping({
        let calls = calls.clone();
        move |value: &String, mapping| {
            let desc = mapping.desc();
            let ranges: Vec<_> = desc
                .changed_ranges()
                .map(|(a, b)| [a.start, a.end, b.start, b.end])
                .collect();
            let wire = match mapping {
                EffectMapping::Full(changes) => Some(changes.to_json()),
                EffectMapping::Description(_) => None,
            };
            calls.lock().unwrap().push(json!([
                value,
                desc.length(),
                desc.new_length(),
                ranges,
                wire
            ]));
            Some(value.clone())
        }
    });
    let take_calls = || std::mem::take(&mut *calls.lock().unwrap());
    let decode = |entry: &Value| {
        Update::from_changes_json(entry[0].as_str().unwrap(), entry[1].as_str().unwrap())
            .unwrap()
            .with_effects([mark.of(entry[2].as_str().unwrap().to_owned())])
    };
    let error = AuthorityError::Edit(EditError::MismatchedLength);

    for line in include_str!("fixtures/collab_unit_rebase_mapper_order.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let peer = decode(&row["peer"]);
        let submitted: Vec<_> = row["submitted"]
            .as_array()
            .unwrap()
            .iter()
            .map(decode)
            .collect();

        let mut authority =
            Authority::new(7, Text::from_json(&row["original"].to_string()).unwrap());
        authority
            .accept_updates(7, std::slice::from_ref(&peer))
            .unwrap();
        let before = authority.clone();
        assert_eq!(
            authority.accept_updates(7, &submitted),
            Err(error),
            "{name}"
        );
        assert_eq!(authority.version(), before.version());
        assert_eq!(authority.text(), before.text());
        assert_eq!(authority.updates_since(7), before.updates_since(7));
        assert!(take_calls().is_empty(), "{name}: checked authority");

        for trace in row["traces"].as_array().unwrap() {
            let described = trace["described"].as_bool().unwrap();
            let over = [if described {
                AuthorityUpdate::Description(UpdateDescription {
                    client_id: peer.client_id().unwrap(),
                    changes: peer.changes().desc(),
                })
            } else {
                AuthorityUpdate::Full(&peer)
            }];
            let case = format!("{name}, described={described}");
            assert_eq!(
                rebase_updates_mixed(&submitted, &over),
                Err(error),
                "{case}"
            );
            assert!(take_calls().is_empty(), "{case}: checked rebase");
            assert_eq!(
                rebase_pinned_updates(&submitted, &over),
                Err(error),
                "{case}"
            );
            assert_eq!(json!(take_calls()), trace["calls"], "{case}: pinned rebase");
        }
    }
}
