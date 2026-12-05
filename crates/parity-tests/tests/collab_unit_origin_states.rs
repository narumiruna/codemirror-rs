use std::{collections::BTreeMap, num::NonZeroUsize, sync::Arc};

use codemirror_rs::{
    Assoc, MapMode, Transaction as ByteTransaction,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Facet,
        StateConfig, StateContext, StateEffectType, StateField, StateFieldOptions, Text, TextInput,
        TransactionChanges, TransactionSpec,
        collab::{Collab, ReplicaRevision, Update},
    },
};
use serde_json::{Value, json};

#[test]
fn unit_origins_keep_resolved_snapshots_and_historical_queues() {
    let marker = StateEffectType::with_mapping(|point: &usize, changes| {
        changes.map_pos(*point, Assoc::After, MapMode::Simple)
    });
    let collab = Collab::with_shared_effects("unit", 7, {
        let marker = marker.clone();
        move |update| {
            Ok(update
                .transaction()
                .effects
                .iter()
                .filter(|effect| effect.get(&marker).is_some())
                .cloned()
                .collect())
        }
    });
    let count = StateField::define(
        |_| Ok(0usize),
        |n, tr| Ok(n + usize::from(!tr.changes().is_empty())),
        StateFieldOptions::default().compare(PartialEq::eq),
    );
    let summary = Facet::collect();
    let slot = Compartment::new();
    // Declare downstream fields and facets after Collab so their snapshots
    // must be captured after the full resolution pass.
    let root = Extension::group([
        Extension::from(collab.install(StateConfig::default())),
        (&count).into(),
        slot.of(Extension::default()),
        summary.from_field(count.reader(), |count| *count),
        summary.compute(|deps| deps.tab_size(), |s| Ok(s.tab_size()?.get())),
    ]);
    let original = Text::from_json(r#"["x😀\r","\ud800Z"]"#).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&original),
        EditorSelection::single(0, 0),
        root,
    )
    .unwrap();
    let time_type = ByteTransaction::time_annotation();
    let time_of = |update: &Update| *update.origin().unwrap().annotation(time_type).unwrap();
    let queue = |updates: &[Update]| {
        updates.iter().map(|update| {
            let markers = update.effects().iter().map(|effect| effect.get(&marker).unwrap()).collect::<Vec<_>>();
            json!({"id": update.client_id(), "changes": update.changes().to_json(), "time": time_of(update), "markers": markers})
        }).collect::<Vec<_>>()
    };
    let snapshot = |ctx: StateContext<'_>,
                    confirmed: &Text,
                    version,
                    client: &str,
                    updates: &[Update]| {
        json!({"doc": ctx.text().to_json(), "selection": ctx.selection().main().head(),
            "count": ctx.field(&count).unwrap().as_deref(), "facets": *ctx.facet(&summary).unwrap(),
            "version": version, "client": client, "confirmed": confirmed.to_json(), "queue": queue(updates)})
    };
    let rows = include_str!("fixtures/collab_unit_origin_states.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let mut retained = BTreeMap::<u64, Update>::new();
    let mut origins = Vec::new();
    for row in rows {
        let name = row["name"].as_str();
        let Some(action) = row.get("action") else {
            origins.push(row);
            continue;
        };
        let replica = collab.state(&state).unwrap().unwrap();
        let version = replica.synced_version();
        let tx = if let Some(peer) = action["peer"].as_str() {
            let units: Vec<_> = peer.encode_utf16().collect();
            let insert = Text::from_lines(&[&units]).unwrap();
            let changes = ChangeSet::of(
                replica.synced_text().unwrap().len(),
                [Change::new(0..0, insert)],
            )
            .unwrap();
            collab
                .receive_updates(&state, version, &[Update::new("peer", changes)])
                .unwrap()
        } else if let Some(echo) = action["echo"].as_u64() {
            collab
                .receive_updates(
                    &state,
                    version,
                    &replica.sendable_updates()[..echo as usize],
                )
                .unwrap()
        } else {
            let mut effects = Vec::new();
            if let Some(point) = action["point"].as_u64() {
                effects.push(marker.of(point as usize));
            }
            if let Some(tab) = action["tab"].as_u64() {
                effects.push(slot.reconfigure(
                    StateConfig::default().with_tab_size(NonZeroUsize::new(tab as usize).unwrap()),
                ));
            }
            let changes = action.get("edit").map(|edit| {
                let from = edit["from"].as_u64().unwrap() as usize;
                let to = edit["to"].as_u64().map_or(from, |to| to as usize);
                let insert = Text::from_json(edit["insert"].as_str().unwrap()).unwrap();
                ChangeSet::of(state.text().len(), [Change::new(from..to, insert)]).unwrap()
            });
            let selection = action["head"]
                .as_u64()
                .map(|pos| EditorSelection::single(pos as usize, pos as usize));
            state
                .resolve_transaction(&[TransactionSpec {
                    changes: changes.as_ref().map(TransactionChanges::Prepared),
                    selection: selection.as_ref(),
                    effects: &effects,
                    annotations: &[time_type.of(action["time"].as_u64().unwrap())],
                    ..TransactionSpec::default()
                }])
                .unwrap()
        };
        state = tx.apply(&state).unwrap().state;
        let replica = collab.state(&state).unwrap().unwrap();
        for update in replica.sendable_updates() {
            let time = time_of(update);
            if let Some(prior) = retained.insert(time, update.clone()) {
                assert!(std::ptr::eq(
                    prior.origin_context().unwrap(),
                    update.origin_context().unwrap()
                ));
            }
        }
        let live = snapshot(
            state.context(),
            replica.synced_text().unwrap(),
            replica.synced_version(),
            replica.client_id().unwrap(),
            replica.sendable_updates(),
        );
        assert_eq!(live, row["live"], "{name:?}");
    }
    let replica = Arc::downgrade(&collab.state(&state).unwrap().unwrap());
    drop(state);
    assert!(replica.upgrade().is_none());
    let historical = |ctx, revision: &ReplicaRevision| {
        let updates = revision.sendable_updates();
        for update in &updates {
            let prior = &retained[&time_of(update)];
            assert!(std::ptr::eq(
                prior.origin_context().unwrap(),
                update.origin_context().unwrap()
            ));
        }
        snapshot(
            ctx,
            revision.synced_text().unwrap(),
            revision.synced_version(),
            revision.client_id().unwrap(),
            &updates,
        )
    };
    assert_eq!(retained.len(), origins.len());
    for row in origins {
        let time = row["time"].as_u64().unwrap();
        let origin = retained[&time].origin_context().unwrap();
        let result_revision = origin.revision().unwrap();
        let updates = result_revision.sendable_updates();
        assert!(std::ptr::eq(
            updates.last().unwrap().origin_context().unwrap(),
            origin
        ));
        assert_eq!(
            historical(
                origin.start_state().unwrap(),
                origin.start_revision().unwrap()
            ),
            row["start"],
            "start: {time}"
        );
        assert_eq!(
            historical(origin.state().unwrap(), result_revision),
            row["result"],
            "result: {time}"
        );
    }
}

#[test]
fn installing_collaboration_does_not_invent_a_starting_replica() {
    let attachment: Value = include_str!("fixtures/collab_unit_handoff.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["kind"] == "attachment")
        .unwrap();
    let marker = StateEffectType::new();
    let collab = Collab::with_shared_effects("attached", 18, {
        let marker = marker.clone();
        move |update| {
            Ok(update
                .transaction()
                .effects
                .iter()
                .filter(|effect| effect.get(&marker).is_some())
                .cloned()
                .collect())
        }
    });
    let text = Text::from_lines(&[&[0xd800]]).unwrap();
    let start = EditorState::new(text, EditorSelection::single(0, 0)).unwrap();
    let install = collab.install(StateConfig::default()).append();
    let effect_only = start
        .resolve_transaction(&[TransactionSpec {
            effects: &[install.clone(), marker.of(())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    assert!(
        collab
            .state(&effect_only)
            .unwrap()
            .unwrap()
            .sendable_updates()
            .is_empty()
    );

    let changes = ChangeSet::of(
        1,
        [Change::new(1..1, Text::from_lines(&[&[0xdfff]]).unwrap())],
    )
    .unwrap();
    let next = start
        .resolve_transaction(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            effects: &[install, marker.of(())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&start)
        .unwrap()
        .state;
    let replica = collab.state(&next).unwrap().unwrap();
    let [first] = replica.sendable_updates() else {
        panic!("expected the attachment edit to enter the queue");
    };
    assert_eq!(json!(first.client_id()), attachment["owner"]);
    assert_eq!(json!(first.effects().len()), attachment["marks"]);
    assert_eq!(json!(next.text().to_json()), attachment["doc"]);
    let origin = first.origin_context().unwrap();
    assert!(origin.start_revision().is_none());
    assert_eq!(origin.start_state().unwrap().text(), start.text());
    assert_eq!(origin.state().unwrap().text(), next.text());
    assert_eq!(
        json!(origin.revision().unwrap().synced_version()),
        attachment["synced"]
    );
    assert_eq!(origin.revision().unwrap().synced_text(), Some(start.text()));

    // A subsequent edit uses the fixed policy, but the first echo still
    // matches the ID of the pre-installation transaction.
    let later = next
        .resolve_transaction(&[TransactionSpec {
            effects: &[marker.of(())],
            ..TransactionSpec::default()
        }])
        .unwrap()
        .apply(&next)
        .unwrap()
        .state;
    let queued = collab.state(&later).unwrap().unwrap();
    let [echo, tail] = queued.sendable_updates() else {
        panic!("expected a shared effect after the attachment edit");
    };
    assert_eq!(tail.client_id(), replica.client_id());
    assert_eq!(tail.effects().len(), 1);
    let echoed = collab
        .receive_updates(&later, queued.synced_version(), std::slice::from_ref(echo))
        .unwrap()
        .apply(&later)
        .unwrap()
        .state;
    let after = collab.state(&echoed).unwrap().unwrap();
    assert_eq!(after.synced_text(), Some(next.text()));
    assert_eq!(after.sendable_updates(), std::slice::from_ref(tail));
}
