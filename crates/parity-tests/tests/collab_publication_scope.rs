use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Change, ChangeSet, EditError, EditorState, Extension, StateEffectType, Text, Transaction,
    collab::{
        CollabConfig, SharedEffectsContext, collab, get_synced_version, receive_updates,
        sendable_updates,
    },
    transaction_filter,
};
use serde_json::{Value, json};

#[test]
fn installed_collab_scopes_raw_edits_before_sharing() {
    replay(|name| name == "raw insertion");
}

#[test]
fn installed_collab_scopes_identity_before_sharing() {
    replay(|name| name == "raw effect only");
}

#[test]
fn installed_collab_scopes_the_accepted_edit_without_joining_wire_sections() {
    replay(|name| matches!(name, "raw filter replacement" | "split wire deletion"));
}

fn replay(keep: impl Fn(&str) -> bool) {
    for line in include_str!("fixtures/collab_publication_scope.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let name = expected["name"].as_str().unwrap();
        if !keep(name) {
            continue;
        }
        let source = Text::new(expected["source"].as_str().unwrap());
        let mark = StateEffectType::new();
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let share = {
            let (mark, hooks) = (mark.clone(), hooks.clone());
            move |ctx: &SharedEffectsContext<'_>| {
                let observed = scope(ctx.transaction().changes(), ctx.start().text());
                let effects = if observed["bound"].as_bool().unwrap() {
                    vec![mark.of("scoped")]
                } else {
                    Vec::new()
                };
                hooks.lock().unwrap().push(observed);
                effects
            }
        };
        let mut state = EditorState::with_extensions(
            source.as_str(),
            Extension::group([
                collab(CollabConfig::new("a", 7).with_shared_effects_state(share)),
                transaction_filter(|_, tr| {
                    if tr.is_user_event("fixture.draft") {
                        Ok(Transaction::new(ChangeSet::single(Change::new(0..2, "é"))?))
                    } else {
                        Ok(tr)
                    }
                }),
            ]),
        )
        .unwrap();
        let append = |text| {
            Transaction::new(
                ChangeSet::single(Change::new(source.len()..source.len(), text)).unwrap(),
            )
        };
        let local = match name {
            "raw insertion" => append("λ"),
            "raw effect only" => Transaction::default(),
            "raw filter replacement" => append("!").with_user_event("fixture.draft"),
            "split wire deletion" => Transaction::new(
                ChangeSet::from_utf16_json(&json!([[1], [2], 1]), &source).unwrap(),
            ),
            _ => unreachable!(),
        };
        state.update(local).unwrap();
        let updates = sendable_updates(&state).unwrap();
        let pending: Vec<_> = updates.iter().map(|update| {
            json!({"wire": update.changes().to_utf16_json(&source).unwrap(),
                "origin": scope(update.origin().unwrap().changes(), &source),
                "marks": update.effects().iter().filter_map(|effect| effect.get(&mark)).collect::<Vec<_>>()})
        }).collect();
        let mut authority = source.clone();
        for update in &updates {
            update.apply_to(&mut authority).unwrap();
        }
        let receipt = receive_updates(&state, 7, &updates).unwrap();
        state.update(receipt).unwrap();
        assert_eq!(state.text(), &authority);
        assert_eq!(
            json!({"name": name, "source": source.as_str(), "hooks": *hooks.lock().unwrap(),
                "pending": pending, "text": state.text().as_str(), "version": get_synced_version(&state).unwrap(),
                "afterEcho": sendable_updates(&state).unwrap().len()}),
            expected,
            "{name}"
        );
    }
}

fn scope(changes: &ChangeSet, source: &Text) -> Value {
    let mut wrong_base = Text::new(format!("{}x", source.as_str()));
    let bound = changes.apply_to(&mut wrong_base) == Err(EditError::MismatchedLength);
    json!({"wire": changes.to_utf16_json(source).unwrap(), "bound": bound})
}
