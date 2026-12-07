use super::*;
use codemirror_merge::stock as cm;
use codemirror_state::{ConfigurationError, EditError};

fn boolean(r: Result<bool, EditError>) -> String {
    match r {
        Ok(v) => v.to_string(),
        Err(EditError::Configuration(ConfigurationError::MissingField)) => "RangeError".into(),
        Err(e) => panic!("{e:?}"),
    }
}
#[test]
fn public_views_return_live_siblings_and_snapshot_fields() {
    let plain = cm::Editor::new(state(text("")));
    assert_eq!(
        [
            cm::get_chunks(&plain.state()).unwrap().is_none(),
            cm::merge_view_siblings(&plain).is_none()
        ]
        .map(|v| v.to_string()),
        fixture("plain").as_slice()
    );
    assert_eq!(
        [
            boolean(
                cm::get_original_doc(&plain.state())
                    .map(|_| true)
                    .map_err(Into::into)
            ),
            boolean(cm::accept_chunk(&plain, None)),
            boolean(cm::reject_chunk(&plain, None)),
            boolean(cm::go_to_next_chunk(&plain)),
            boolean(cm::go_to_previous_chunk(&plain))
        ],
        fixture("plain-commands").as_slice()
    );
    let pair = cm::MergeView::new(state(text("a\nkeep")), state(text("b\nkeep")), None).unwrap();
    let before = pair.a.state();
    let old = cm::get_chunks(&before).unwrap().unwrap();
    let field = |v: &cm::Editor| cm::get_chunks(&v.state()).unwrap().unwrap();
    let sibs = [&pair.a, &pair.b].map(|v| {
        let cm::Siblings { a, b } = cm::merge_view_siblings(v).unwrap();
        a.same_view(&pair.a) && b.same_view(&pair.b)
    });
    let name = |s| if s == Side::A { "a" } else { "b" };
    assert_eq!(
        [
            name(old.side),
            name(field(&pair.b).side),
            &sibs[0].to_string(),
            &sibs[1].to_string()
        ],
        fixture("pair").as_slice()
    );
    assert_eq!(
        [
            boolean(cm::accept_chunk(&pair.a, Some(0))),
            boolean(cm::accept_chunk(&pair.a, Some(5))),
            boolean(cm::reject_chunk(&pair.a, Some(0))),
            boolean(cm::reject_chunk(&pair.a, Some(5)))
        ],
        fixture("paired-actions").as_slice()
    );
    pair.b
        .dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(1, 1)),
            ..Default::default()
        }])
        .unwrap();
    assert!(before.same_snapshot(&pair.a.state()));
    assert!(Arc::ptr_eq(&old.chunks, &field(&pair.b).chunks));
    let changes = edit(pair.b.state().text(), 0..1, "a");
    pair.b
        .dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&changes)),
            ..Default::default()
        }])
        .unwrap();
    let changed = field(&pair.b);
    assert!(changed.chunks.is_empty());
    assert!(!old.chunks.is_empty());
    assert_eq!(
        [
            pair.a.state().same_snapshot(&before),
            Arc::ptr_eq(
                &old.chunks,
                &cm::get_chunks(&before).unwrap().unwrap().chunks
            ),
            Arc::ptr_eq(&field(&pair.a).chunks, &changed.chunks)
        ]
        .map(|v| v.to_string()),
        fixture("peer-publication").as_slice()
    );
}
#[test]
fn commands_report_dispatch_not_document_change() {
    use codemirror_state::utf16::{
        Extension, StateConfig, TransactionFilterResult, TransactionPlan,
    };
    let filter = StateConfig::default().with_transaction_filter(|start, plan| {
        Ok(TransactionFilterResult::Transaction(
            if plan.is_user_event("revert") {
                TransactionPlan::new(ChangeSet::of(start.text().len(), [])?)
            } else {
                plan
            },
        ))
    });
    let s = EditorState::new_with_extensions(
        TextInput::Text(&text("B")),
        EditorSelection::single(0, 0),
        Extension::group([
            filter.into(),
            cm::unified_merge_view(text("A"), Default::default()),
        ]),
    )
    .unwrap();
    let v = cm::Editor::new(s);
    assert_eq!(
        [
            boolean(cm::reject_chunk(&v, None)),
            String::from_utf16(&v.state().text().to_units()).unwrap(),
            cm::get_chunks(&v.state())
                .unwrap()
                .unwrap()
                .chunks
                .len()
                .to_string()
        ],
        fixture("filtered-command").as_slice()
    );
    let doc = |suffix| format!("head-{suffix}\n{}tail-{suffix}", "keep\n".repeat(410));
    let nav = cm::Editor::new(unified(&doc('A'), &doc('B'), Default::default()));
    assert_eq!(
        [
            boolean(cm::go_to_next_chunk(&nav)),
            nav.state().selection().main().head().to_string(),
            boolean(cm::go_to_previous_chunk(&nav)),
            nav.state().selection().main().head().to_string()
        ],
        fixture("stock-navigation").as_slice()
    );
}

#[test]
fn original_doc_identity_is_not_a_gui_session_capability() {
    let doc = Arc::new(text("A"));
    let ext = cm::unified_merge_view(doc.clone(), Default::default());
    let build = || {
        EditorState::new_with_extensions(
            TextInput::Text(&text("B")),
            EditorSelection::single(0, 0),
            ext.clone(),
        )
        .unwrap()
    };
    let (a, b) = (build(), build());
    let e = cm::original_doc_change_effect(&a, edit(&doc, 0..0, "")).unwrap();
    assert_eq!(
        [
            Arc::ptr_eq(&doc, &cm::get_original_doc(&a).unwrap()),
            Arc::ptr_eq(&doc, &cm::get_original_doc(&b).unwrap()),
            std::ptr::eq(
                e.get(cm::update_original_doc()).unwrap().doc(),
                doc.as_ref()
            )
        ]
        .map(|v| v.to_string()),
        fixture("original-identity").as_slice()
    );
    let foreign = original_doc_change_effect_utf16(&a, edit(&doc, 0..1, "C")).unwrap();
    assert!(
        cm::Editor::new(b)
            .dispatch(&[TransactionSpec {
                effects: &[foreign],
                ..Default::default()
            }])
            .is_err()
    );
}

#[test]
fn saved_public_effect_uses_its_supplied_document_but_storage_stays_checked() {
    let v = cm::Editor::new(unified("A", "B", Default::default()));
    let start = v.state();
    let effect = |c| cm::original_doc_change_effect(&start, edit(&text("A"), 0..1, c)).unwrap();
    for e in [effect("C"), effect("D")] {
        assert!(e.get(cm::update_original_doc()).is_some());
        v.dispatch(&[TransactionSpec {
            effects: &[e],
            ..Default::default()
        }])
        .unwrap();
    }
    assert_eq!(
        [String::from_utf16(&cm::get_original_doc(&v.state()).unwrap().to_units()).unwrap()],
        fixture("saved-original-effect").as_slice()
    );
    // The separate checked extension still rejects inconsistent direct geometry.
    let v = cm::Editor::new(
        EditorState::new_with_extensions(
            TextInput::Text(&text("B")),
            EditorSelection::single(0, 0),
            configured_unified_merge_utf16(text("LONG"), Default::default()),
        )
        .unwrap(),
    );
    let start = v.state();
    let e = cm::update_original_doc().of(Utf16OriginalDocUpdate::new(
        text(""),
        edit(&text("LONG"), 0..0, ""),
    ));
    assert_eq!(
        v.dispatch(&[TransactionSpec {
            effects: &[e],
            ..Default::default()
        }]),
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    );
    assert!(start.same_snapshot(&v.state()));
    assert_eq!(
        cm::get_chunks(&start).unwrap().unwrap().chunks[0]
            .end_a()
            .to_string(),
        fixture("outside-original-state")[1]
    );
}

#[test]
fn unified_commands_dispatch_and_return_handled() {
    for accept in [true, false] {
        let v = cm::Editor::new(unified("old", "draft", Default::default()));
        let old = v.state();
        assert!(cm::merge_view_siblings(&v).is_none());
        assert_eq!(cm::get_chunks(&old).unwrap().unwrap().side, Side::B);
        assert_eq!(
            [
                boolean(cm::go_to_next_chunk(&v)),
                boolean(cm::go_to_previous_chunk(&v))
            ],
            fixture("one-navigation").as_slice()
        );
        let cmd = if accept {
            cm::accept_chunk
        } else {
            cm::reject_chunk
        };
        assert!(cmd(&v, None).unwrap());
        assert!(!cmd(&v, None).unwrap());
        let doc = cm::get_original_doc(&v.state()).unwrap();
        assert_eq!(v.state().text(), doc.as_ref());
        assert_eq!(doc.as_ref(), &text(if accept { "draft" } else { "old" }));
        assert_eq!(cm::get_original_doc(&old).unwrap().as_ref(), &text("old"));
    }
}
#[test]
fn pair_publishes_ordered_view_updates_and_retains_chunk_objects() {
    use std::sync::Mutex;
    thread_local! {static VIEWS:std::cell::RefCell<Option<cm::Siblings>>=const{std::cell::RefCell::new(None)};}
    let reads = Arc::new(Mutex::new(Vec::new()));
    let journal = Arc::new(Mutex::new(Vec::new()));
    let pane = |suffix, side: &'static str| {
        let doc = text(&format!(
            "head-{suffix}\n{}tail-{suffix}",
            "keep\n".repeat(410)
        ));
        let log = journal.clone();
        let peers = reads.clone();
        EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            codemirror_view::view::utf16::update_listener(move |u| {
                let mut row = vec![json!(side), json!(u.transactions().len())];
                for t in u.transactions() {
                    row.push(json!(Arc::ptr_eq(
                        &cm::get_chunks(t.start()).unwrap().unwrap().chunks,
                        &cm::get_chunks(&t.transaction().state)
                            .unwrap()
                            .unwrap()
                            .chunks
                    )));
                }
                log.lock().unwrap().push(row);
                VIEWS.with_borrow(|v| {
                    let v = v.as_ref().unwrap();
                    let (a, b) = (v.a.state(), v.b.state());
                    peers.lock().unwrap().push([
                        (if side == "a" { &a } else { &b }).same_snapshot(u.state()),
                        Arc::ptr_eq(
                            &cm::get_chunks(&a).unwrap().unwrap().chunks,
                            &cm::get_chunks(&b).unwrap().unwrap().chunks,
                        ),
                    ]);
                });
                Ok(())
            }),
        )
        .unwrap()
    };
    let pair = cm::MergeView::new(pane('A', "a"), pane('B', "b"), None).unwrap();
    VIEWS.set(cm::merge_view_siblings(&pair.a));
    let old = pair.chunks();
    let another = cm::Editor::new(pair.b.state());
    let cm::Siblings { a, b } = cm::merge_view_siblings(&another).unwrap();
    assert!(a.same_view(&pair.a));
    assert!(b.same_view(&another));
    assert!(!b.same_view(&pair.b));
    let apply = |v: &cm::Editor, range, insert| {
        let ch = edit(v.state().text(), range, insert);
        v.dispatch(&[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&ch)),
            ..Default::default()
        }])
        .unwrap();
        ch
    };
    let c = apply(&pair.b, 0..1, "D");
    let steady = pair.chunks();
    let raw = cm::Chunk::update(
        &old,
        [pair.a.state().text(), pair.b.state().text()],
        Side::B,
        c.desc(),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(raw, steady);
    assert!(Arc::ptr_eq(raw.last().unwrap(), old.last().unwrap()));
    let c = apply(&pair.a, 0..0, "!");
    let moved = pair.chunks();
    let aa = pair.a.state();
    let bb = pair.b.state();
    let docs = [aa.text(), bb.text()];
    let raw = cm::Chunk::update(&raw, docs, Side::A, c.desc(), &Default::default()).unwrap();
    assert_eq!(raw, moved);
    assert_eq!(
        [
            json!(*journal.lock().unwrap()).to_string(),
            Arc::ptr_eq(&cm::get_chunks(&aa).unwrap().unwrap().chunks, &moved).to_string(),
            Arc::ptr_eq(&cm::get_chunks(&bb).unwrap().unwrap().chunks, &moved).to_string()
        ],
        fixture("stock-publication").as_slice()
    );
    assert_eq!(
        [json!(*reads.lock().unwrap()).to_string()],
        fixture("live-peer-during-update").as_slice()
    );
    VIEWS.set(None);
    let (s, m) = (steady.last().unwrap(), moved.last().unwrap());
    assert_eq!(
        [
            Arc::ptr_eq(s, old.last().unwrap()).to_string(),
            Arc::ptr_eq(s, m).to_string(),
            Arc::ptr_eq(&s.changes, &m.changes).to_string(),
            (m.from_a - s.from_a).to_string()
        ],
        fixture("retained-object").as_slice()
    );
    let empty = edit(docs[0], 0..0, "");
    assert_eq!(
        [Arc::ptr_eq(
            &moved,
            &cm::Chunk::update(&moved, docs, Side::A, empty.desc(), &Default::default()).unwrap()
        )
        .to_string()],
        fixture("empty-update").as_slice()
    );
}

#[test]
fn unchecked_public_numbers_do_not_become_editor_positions() {
    let opts = cm::DiffOptions {
        diff_override: Some(&|_, _| vec![cm::Change::new(1, 2, 0, 1)]),
        ..Default::default()
    };
    let [a, b] = [text("abc"), text("X")];
    let c = cm::presentable_diff(&a.to_units(), &b.to_units(), &opts)[0];
    assert_eq!(
        [c.from_b, c.to_b].map(|n| n.to_string()),
        fixture("outside-display").as_slice()
    );
    assert_eq!(
        cm::Chunk::build(&a, &b, &opts),
        Err(EditError::InvalidRange)
    );
    let invalid = cm::Change::new(7, 2, -1, 99);
    let list = Arc::from([invalid]);
    let chunk = Arc::new(cm::Chunk::new(list, 9, 2, 1, 0));
    assert!(Arc::ptr_eq(&chunk, &chunk.offset(0, 0)));
    let empty = cm::DiffOptions {
        diff_override: Some(&|_, _| vec![]),
        ..Default::default()
    };
    assert_eq!(
        [
            chunk.from_a,
            chunk.to_a,
            chunk.end_a(),
            cm::diff(&[65], &[66], &empty).len() as i64
        ]
        .map(|n| n.to_string()),
        fixture("unchecked").as_slice()
    );
    assert_eq!(chunk.changes[0], invalid);
    assert_eq!(chunk.end_b(), 1);
    assert!(Arc::ptr_eq(&chunk.changes, &chunk.offset(-11, 7).changes));
    let a = [0xdc00, 97, 0xdc00];
    let b = [97, 0xdc00, 0xd800, 0xdc00];
    let opts = cm::DiffOptions::default();
    let bounds = |v: Vec<cm::Change>| {
        json!(
            v.iter()
                .map(|c| [c.from_a, c.to_a, c.from_b, c.to_b])
                .collect::<Vec<_>>()
        )
        .to_string()
    };
    assert_eq!(
        [
            bounds(cm::diff(&a, &b, &opts)),
            bounds(cm::presentable_diff(&a, &b, &opts))
        ],
        fixture("signed-tail").as_slice()
    );
}
