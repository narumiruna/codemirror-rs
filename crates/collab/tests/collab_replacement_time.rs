use codemirror_collab::{
    Collab, CollabConfig, SharedEffectsContext, collab, get_synced_version, receive_updates,
    sendable_updates,
};
use codemirror_state::{
    Change, ChangeSet, EditorState, Extension, StateEffectType, StateField, Text, Transaction,
    transaction_filter,
};

const SOURCE: &str = "é🦊x";

#[test]
fn standalone_publication_shares_the_replacement_time_seen_by_state_fields() {
    replay(false);
}

#[test]
fn installed_publication_shares_the_replacement_time_seen_by_state_fields() {
    replay(true);
}

fn replay(installed: bool) {
    let mut actual = Vec::new();
    for name in [
        "text replacement",
        "effect-only replacement",
        "explicit zero",
        "unchanged draft",
    ] {
        let observed = StateField::new(
            |_| Ok(None),
            |old, update| {
                let tr = update.transaction();
                Ok(if tr.is_user_event("publish") {
                    tr.time()
                } else {
                    *old
                })
            },
        );
        let mark = StateEffectType::new();
        let share = {
            let observed = observed.clone();
            let mark = mark.clone();
            move |context: &SharedEffectsContext<'_>| {
                vec![mark.of(*context.state().field(&observed).unwrap().unwrap())]
            }
        };
        let extension = if installed {
            collab(CollabConfig::new("a", 7).with_shared_effects_state(share.clone()))
        } else {
            Extension::default()
        };
        let mut state = EditorState::with_extensions(
            SOURCE,
            Extension::group([
                observed.extension(),
                extension,
                transaction_filter(move |_, tr| {
                    if !tr.is_user_event("draft") {
                        return Ok(tr);
                    }
                    let changes = if name == "effect-only replacement" {
                        ChangeSet::default()
                    } else {
                        ChangeSet::single(Change::new(0..2, "λ"))?
                    };
                    let replacement = Transaction::new(changes).with_user_event("publish");
                    Ok(if name == "explicit zero" {
                        replacement.with_time(0)
                    } else {
                        replacement
                    })
                }),
            ]),
        )
        .unwrap();
        let mut session =
            (!installed).then(|| Collab::new("a", 7, &state).with_shared_effects_state(share));
        let draft = Transaction::new(ChangeSet::single(Change::new(6..7, "!")).unwrap())
            .with_time(19)
            .with_user_event(if name == "unchanged draft" {
                "publish"
            } else {
                "draft"
            });
        let queue = if let Some(session) = &mut session {
            session.apply_local(&mut state, draft).unwrap();
            session.sendable_updates().to_vec()
        } else {
            state.update(draft).unwrap();
            sendable_updates(&state).unwrap()
        };
        let [update] = queue.as_slice() else {
            panic!("{name}: {queue:?}");
        };
        let time = update.origin().unwrap().time();
        let field = *state.context().field(&observed).unwrap().unwrap();
        let effect = *update.effects()[0].get(&mark).unwrap();
        let wire = update.changes().to_utf16_json(&Text::new(SOURCE)).unwrap();
        let (version, remaining) = if let Some(session) = &mut session {
            session.receive_updates(&mut state, 7, &queue).unwrap();
            (session.synced_version(), session.sendable_updates().len())
        } else {
            state
                .update(receive_updates(&state, 7, &queue).unwrap())
                .unwrap();
            (
                get_synced_version(&state).unwrap(),
                sendable_updates(&state).unwrap().len(),
            )
        };
        actual.push(format!(
            "{name}\t{}\t{wire}\t{}\t{}\t{}\t{}\t{version}\t{remaining}",
            state.text().as_str(),
            label(time),
            label(field),
            label(effect),
            time == field && field == effect
        ));
    }
    assert_eq!(
        actual.join("\n"),
        include_str!("fixtures/collab_replacement_time.tsv").trim_end()
    );
}

fn label(time: Option<u64>) -> &'static str {
    match time {
        None => "missing",
        Some(0) => "0",
        Some(19) => "19",
        Some(1_000_000_000_000..) => "epoch",
        Some(time) => panic!("unexpected timestamp: {time}"),
    }
}
