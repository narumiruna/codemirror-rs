use std::sync::{Arc, Mutex};

use codemirror_collab::{
    CollabConfig, collab, get_synced_version, receive_updates, sendable_updates,
};
use codemirror_state::{
    Change, ChangePermission, ChangeSet, EditError, EditorState, Extension, StateEffectType,
    TRANSACTION_TIMESTAMPS, Text, Transaction, TransactionExtension, change_filter,
    transaction_extender, transaction_filter,
};

#[test]
fn direct_dispatch_binds_collab_drafts_and_filter_replacements_before_hooks() {
    let source = "é🦊x";
    let mut actual = Vec::new();
    for name in [
        "raw edit",
        "raw effect",
        "replace edit",
        "replace effect",
        "unfiltered",
    ] {
        let mark = StateEffectType::new();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observe = |hook: &'static str| {
            let calls = calls.clone();
            move |tr: &Transaction| {
                calls
                    .lock()
                    .unwrap()
                    .push(format!("{hook}:{}", bound(tr, source)));
            }
        };
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                collab(CollabConfig::new("a", 7).with_shared_effects({
                    let observe = observe("share");
                    let mark = mark.clone();
                    move |tr| {
                        observe(tr);
                        tr.effects()
                            .iter()
                            .filter(|e| e.get(&mark).is_some())
                            .cloned()
                            .collect()
                    }
                })),
                change_filter({
                    let observe = observe("change");
                    move |_, tr| {
                        observe(tr);
                        ChangePermission::Allow
                    }
                }),
                transaction_filter({
                    let observe = observe("filter");
                    move |_, tr| {
                        observe(&tr);
                        Ok(tr)
                    }
                }),
                transaction_filter({
                    let observe = observe("replace");
                    let mark = mark.clone();
                    move |_, tr| {
                        if !tr.is_user_event("fixture") || !name.starts_with("replace") {
                            return Ok(tr);
                        }
                        observe(&tr);
                        let changes = if name == "replace edit" {
                            ChangeSet::single(Change::new(0..2, "λ"))?
                        } else {
                            ChangeSet::default()
                        };
                        Ok(Transaction::new(changes).with_effects([mark.of("replacement")]))
                    }
                }),
                transaction_extender({
                    let observe = observe("extend");
                    let mark = mark.clone();
                    move |_, tr| {
                        observe(tr);
                        let effects = (name == "raw effect" && tr.is_user_event("fixture"))
                            .then(|| {
                                mark.of(if bound(tr, source) {
                                    "scoped"
                                } else {
                                    "unscoped"
                                })
                            })
                            .into_iter()
                            .collect();
                        TransactionExtension {
                            effects,
                            ..Default::default()
                        }
                    }
                }),
            ]),
        )
        .unwrap();
        let changes = if name == "raw effect" {
            ChangeSet::default()
        } else {
            ChangeSet::single(Change::new(source.len()..source.len(), "界")).unwrap()
        };
        let mut draft = Transaction::new(changes)
            .with_effects([mark.of("draft")])
            .with_user_event("fixture");
        if name == "unfiltered" {
            draft = draft.without_filtering();
        }
        state.update(draft).unwrap();
        let queue = sendable_updates(&state).unwrap();
        let [update] = queue.as_slice() else {
            panic!("{name}: {queue:?}");
        };
        let hooks = std::mem::take(&mut *calls.lock().unwrap()).join(",");
        let origin_bound = bound(update.origin().unwrap(), source);
        let marks = update
            .effects()
            .iter()
            .filter_map(|effect| effect.get(&mark).copied())
            .collect::<Vec<_>>()
            .join(",");
        state
            .update(receive_updates(&state, 7, &queue).unwrap())
            .unwrap();
        actual.push(format!(
            "{name}\t{hooks}\t{origin_bound}\t{marks}\t{}\t{}\t{}",
            state.text().as_str(),
            get_synced_version(&state).unwrap(),
            sendable_updates(&state).unwrap().len()
        ));
    }
    assert_eq!(
        actual.join("\n"),
        include_str!("fixtures/collab_hook_scope.tsv").trim_end()
    );
}

#[test]
fn ordinary_and_timestamp_only_hooks_keep_raw_changes_unbound() {
    for with_timestamp in [false, true] {
        let mut state = EditorState::with_extensions(
            "abc",
            Extension::group([
                if with_timestamp {
                    TRANSACTION_TIMESTAMPS.of(())
                } else {
                    Extension::default()
                },
                transaction_extender(move |start, tr| {
                    assert!(!bound(tr, start.text().as_str()));
                    assert_eq!(tr.time().is_some(), with_timestamp);
                    TransactionExtension::default()
                }),
            ]),
        )
        .unwrap();
        state.update(Transaction::default()).unwrap();
    }
}

fn bound(tr: &Transaction, source: &str) -> bool {
    let mut wrong = Text::new(format!("{source}!"));
    tr.changes().apply_to(&mut wrong) == Err(EditError::MismatchedLength)
}
