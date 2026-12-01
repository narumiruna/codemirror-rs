use std::sync::{Arc, Mutex};

use codemirror_collab::{Collab, CollabError, Update};
use codemirror_state::{
    Change, ChangeSet, EditError, EditorSelection, EditorState, Extension, StateEffectType, Text,
    Transaction, TransactionExtension, transaction_extender, transaction_filter,
};

#[test]
fn standalone_receipt_filter_replacements_are_prepared_before_later_hooks() {
    let source = "é🦊x";
    let mut actual = Vec::new();
    for name in ["empty", "echo"] {
        let mark = StateEffectType::new();
        let hooks = Arc::new(Mutex::new(Vec::new()));
        let observe = |hook: &'static str| {
            let hooks = hooks.clone();
            move |state: &EditorState, tr: &Transaction| {
                let value = label(tr, state.text());
                hooks.lock().unwrap().push(format!("{hook}:{value}"));
                value
            }
        };
        let replace = Arc::new(Mutex::new(false));
        let peer = Arc::new(Mutex::new(None));
        let mut state = EditorState::with_extensions(
            source,
            Extension::group([
                transaction_filter({
                    let observe = observe("filter");
                    move |state, tr| {
                        if tr.is_user_event("replacement") {
                            observe(state, &tr);
                        }
                        Ok(tr)
                    }
                }),
                transaction_filter({
                    let replace = replace.clone();
                    let observe = observe("receipt");
                    move |state, tr| {
                        if !*replace.lock().unwrap() {
                            return Ok(tr);
                        }
                        observe(state, &tr);
                        let replacement = if name == "empty" {
                            Transaction::new(ChangeSet::single(Change::new(0..2, "é"))?)
                        } else {
                            Transaction::default().with_time(0)
                        };
                        Ok(replacement
                            .with_user_event("replacement")
                            .without_filtering())
                    }
                }),
                transaction_extender({
                    let observe = observe("extend");
                    let mark = mark.clone();
                    let peer = peer.clone();
                    move |state, tr| {
                        if tr.is_remote() {
                            *peer.lock().unwrap() = Some(format!(
                                "{}:{}:{}",
                                label(tr, state.text()),
                                tr.add_to_history(),
                                tr.changes().to_utf16_json(state.text()).unwrap(),
                            ));
                        }
                        TransactionExtension {
                            effects: tr
                                .is_user_event("replacement")
                                .then(|| mark.of(observe(state, tr)))
                                .into_iter()
                                .collect(),
                            ..Default::default()
                        }
                    }
                }),
            ]),
        )
        .unwrap();
        let mut collab = Collab::new("a", 7, &state).with_shared_effects({
            let mark = mark.clone();
            move |tr| {
                tr.effects()
                    .iter()
                    .filter(|effect| effect.get(&mark).is_some())
                    .cloned()
                    .collect()
            }
        });
        let insert = |at, text| ChangeSet::single(Change::new(at..at, text)).unwrap();
        let end = source.len();
        collab
            .apply_local(
                &mut state,
                Transaction::new(insert(end, "!"))
                    .with_selection(EditorSelection::single(end + 1, end + 1))
                    .with_time(11),
            )
            .unwrap();
        let prefix = collab.sendable_updates()[0].clone();
        *replace.lock().unwrap() = true;
        if name == "echo" {
            let bad = Update::new("a", insert(end, "?"), end).unwrap();
            assert_eq!(
                collab.receive_updates(&mut state, 7, &[bad]),
                Err(CollabError::MismatchedAcknowledgement)
            );
            assert!(hooks.lock().unwrap().is_empty());
            assert_eq!(collab.synced_version(), 7);
            assert_eq!(collab.synced_text().as_str(), source);
            assert_eq!(collab.sendable_updates(), std::slice::from_ref(&prefix));
            assert_eq!(state.text().as_str(), "é🦊x!");
        }
        let batch = if name == "echo" {
            std::slice::from_ref(&prefix)
        } else {
            &[]
        };
        collab.receive_updates(&mut state, 7, batch).unwrap();
        *replace.lock().unwrap() = false;
        let [original, replacement] = collab.sendable_updates() else {
            panic!("{name}: expected the original update and one replacement");
        };
        assert_eq!(*original, prefix);
        assert!(std::ptr::eq(
            original.origin().unwrap(),
            prefix.origin().unwrap()
        ));
        assert_eq!(state.text().as_str(), "é🦊x!");
        let replacement = replacement.clone();
        let version = collab.synced_version();
        let origin = replacement.origin_context().unwrap();
        let origin_start = origin.start_collab_state().unwrap();
        let origin_result = origin.collab_state().unwrap();
        let wire = replacement
            .changes()
            .to_utf16_json(origin.start_text())
            .unwrap();
        let [effect] = replacement.effects() else {
            panic!("{name}: expected one shared effect from the extender");
        };

        collab
            .receive_updates(&mut state, 7, std::slice::from_ref(&prefix))
            .unwrap();
        assert_eq!(collab.synced_version(), 8);
        let incoming = Update::new("b", insert("é🦊".len(), "界"), state.text().len()).unwrap();
        collab.receive_updates(&mut state, 8, &[incoming]).unwrap();
        let [rebased] = collab.sendable_updates() else {
            panic!("{name}: expected one rebased update");
        };
        assert!(std::ptr::eq(rebased.origin_context().unwrap(), origin));
        let rebased = rebased.clone();
        let rebased_wire = rebased
            .changes()
            .to_utf16_json(collab.synced_text())
            .unwrap();
        collab.receive_updates(&mut state, 9, &[rebased]).unwrap();
        assert_eq!(origin.start_text().as_str(), "é🦊x!");
        assert_eq!(origin_start.synced_version().unwrap(), 7);
        assert_eq!(origin_result.synced_version().unwrap(), 7);
        assert_eq!(
            origin_start.sendable_updates().unwrap(),
            std::slice::from_ref(&prefix),
        );
        assert_eq!(
            origin_result.sendable_updates().unwrap(),
            [prefix, replacement.clone()]
        );
        assert_eq!(collab.synced_text(), state.text());
        actual.push(format!(
            "{name}\t{}\t{}\t{}\t{wire}\t{version}\t{}\t{rebased_wire}\t{}\t{}\t{}\t{}",
            hooks.lock().unwrap().join(","),
            effect.get(&mark).unwrap(),
            label(origin.transaction(), origin.start_text()),
            peer.lock().unwrap().as_ref().unwrap(),
            state.text().as_str(),
            state.selection().main().head(),
            collab.synced_version(),
            collab.sendable_updates().len(),
        ));
    }
    assert_eq!(
        actual.join("\n"),
        include_str!("fixtures/collab_receipt_replacement_hooks.tsv").trim_end(),
    );
}

fn label(tr: &Transaction, source: &Text) -> String {
    let mut wrong = Text::new(format!("{}!", source.as_str()));
    let scope = match tr.changes().apply_to(&mut wrong) {
        Err(EditError::MismatchedLength) => "bound",
        Ok(()) => "unbound",
        Err(error) => panic!("unexpected error: {error:?}"),
    };
    let time = match tr.time() {
        Some(0) => "zero",
        Some(1_000_000_000_000..) => "epoch",
        None => "missing",
        Some(time) => panic!("unexpected timestamp: {time}"),
    };
    format!("{scope}:{time}")
}
