use super::*;
use codemirror_merge::stock as cm;
use codemirror_state::{ConfigurationError, EditError};

fn installed(a: &str, b: &str) -> cm::Editor {
    cm::Editor::new(
        EditorState::new_with_extensions(
            TextInput::Text(&text(b)),
            EditorSelection::single(0, 0),
            cm::unified_merge_view(text(a), Default::default()),
        )
        .unwrap(),
    )
}
fn send(view: &cm::Editor, effect: codemirror_state::utf16::StateEffect) {
    view.dispatch(&[TransactionSpec {
        effects: &[effect],
        ..Default::default()
    }])
    .unwrap();
}
fn chunks(s: &EditorState) -> cm::ChunkArray {
    cm::get_chunks(s).unwrap().unwrap().chunks
}
fn clear(view: &cm::Editor) {
    let orig = cm::get_original_doc(&view.state()).unwrap();
    send(
        view,
        cm::update_original_doc().of(Utf16OriginalDocUpdate::new(
            text(""),
            ChangeSet::of(orig.len(), []).unwrap(),
        )),
    );
}
fn units(doc: &Text) -> String {
    String::from_utf16(&doc.to_units()).unwrap()
}

#[test]
fn stock_commands_compare_only_the_fields_they_use() {
    for (label, prefix) in [("bof", ""), ("inner", "keep\n")] {
        for accept in [true, false] {
            let v = installed(&format!("{prefix}LONG"), &format!("{prefix}B"));
            let old = v.state();
            let original = cm::get_original_doc(&old).unwrap();
            let old_array = chunks(&old);
            let surface = cm::DeletionSurface::default();
            let mut host = surface.host(v.clone());
            let (_, node) = host
                .update(0..old.text().len(), |_, _| ())
                .unwrap()
                .pop()
                .unwrap();
            clear(&v);
            let mixed = v.state();
            assert!(matches!(
                unified_merge_state_utf16(&mixed),
                Err(ConfigurationError::InvalidFieldData)
            ));
            assert!(matches!(
                accept_chunk_utf16(&mixed, None),
                Err(EditError::Configuration(
                    ConfigurationError::InvalidFieldData
                ))
            ));
            let f = cm::get_chunks(&mixed).unwrap().unwrap();
            let c = &f.chunks[0];
            let current = cm::get_original_doc(&mixed).unwrap();
            if accept {
                let (body, same) = host
                    .update(0..mixed.text().len(), |_, _| panic!("must reuse body"))
                    .unwrap()
                    .pop()
                    .unwrap();
                let line = &body.widget.lines[0];
                let ok =
                    cm::original_doc_change_effect(&mixed, ChangeSet::of(0, []).unwrap()).unwrap();
                let bad = cm::original_doc_change_effect(
                    &mixed,
                    ChangeSet::of(mixed.text().len(), []).unwrap(),
                );
                assert!(matches!(bad, Err(EditError::MismatchedLength)));
                let name = format!("outside-{label}-queries");
                assert_eq!(
                    [
                        current.len().to_string(),
                        (if f.side == Side::A { "a" } else { "b" }).into(),
                        Arc::ptr_eq(&old_array, &f.chunks).to_string(),
                        c.from_a.to_string(),
                        c.end_a().to_string(),
                        c.from_b.to_string(),
                        c.end_b().to_string(),
                        std::rc::Rc::ptr_eq(&same, &node).to_string(),
                        String::from_utf16(
                            &body
                                .widget
                                .original
                                .slice_units(line.range.clone(), &[10])
                                .unwrap()
                        )
                        .unwrap(),
                        cm::merge_view_siblings(&v).is_none().to_string(),
                        std::ptr::eq(
                            ok.get(cm::update_original_doc()).unwrap().doc(),
                            current.as_ref()
                        )
                        .to_string(),
                        "RangeError".into(),
                        cm::go_to_next_chunk(&v).unwrap().to_string(),
                        v.state().selection().main().head().to_string(),
                        cm::go_to_previous_chunk(&v).unwrap().to_string(),
                        cm::accept_chunk(&v, Some(mixed.text().len() + 1))
                            .unwrap()
                            .to_string(),
                        cm::reject_chunk(&v, Some(mixed.text().len() + 1))
                            .unwrap()
                            .to_string()
                    ],
                    fixture(&name).as_slice()
                );
            }
            let before = v.state();
            let (action, outcome) = if accept {
                ("acceptChunk", cm::accept_chunk(&v, Some(prefix.len())))
            } else {
                ("rejectChunk", cm::reject_chunk(&v, Some(prefix.len())))
            };
            let result = match outcome {
                Ok(v) => v.to_string(),
                Err(EditError::InvalidRange) => {
                    assert!(before.same_snapshot(&v.state()));
                    "RangeError".into()
                }
                other => panic!("{other:?}"),
            };
            let s = v.state();
            assert_eq!(
                [
                    result,
                    json!(units(&cm::get_original_doc(&s).unwrap())).to_string(),
                    json!(units(s.text())).to_string(),
                    chunks(&s).len().to_string(),
                    cm::get_original_doc(&old).unwrap().len().to_string(),
                    cm::get_original_doc(&mixed).unwrap().len().to_string(),
                    Arc::ptr_eq(&chunks(&mixed), &old_array).to_string()
                ],
                fixture(&format!("outside-{label}-{action}")).as_slice()
            );
            assert_eq!(
                unified_merge_state_utf16(&s).is_ok(),
                !(accept && label == "inner")
            );
            assert!(Arc::ptr_eq(&original, &cm::get_original_doc(&old).unwrap()));
        }
    }
}

#[test]
fn clipped_window_does_not_authorize_an_absolute_line_lookup() {
    let prefix = "x\n".repeat(1500);
    let v = installed(&(prefix.clone() + "A"), &(prefix + "B"));
    let old = v.state();
    clear(&v);
    let mixed = v.state();
    let change = edit(mixed.text(), 1500..1500, "!");
    let result = v.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&change)),
        ..Default::default()
    }]);
    assert_eq!(
        result,
        Err(EditError::Configuration(
            ConfigurationError::InvalidFieldData
        ))
    );
    assert!(v.state().same_snapshot(&mixed));
    assert_eq!(
        [
            "RangeError".into(),
            cm::get_original_doc(&mixed).unwrap().len().to_string(),
            mixed.text().len().to_string(),
            Arc::ptr_eq(&chunks(&mixed), &chunks(&old)).to_string()
        ],
        fixture("outside-update-window").as_slice()
    );
}

#[test]
fn paired_filter_publishes_accepted_document_without_a_second_diff() {
    use codemirror_state::utf16::{StateConfig, TransactionFilterResult};
    use std::sync::atomic::{AtomicBool, Ordering};
    let armed = Arc::new(AtomicBool::new(false));
    let enabled = armed.clone();
    let filter = StateConfig::default().with_transaction_filter(move |start, mut plan| {
        if enabled.load(Ordering::SeqCst) && plan.changes.is_empty() && !plan.effects.is_empty() {
            plan.changes = edit(start.text(), 0..0, "!");
        }
        Ok(TransactionFilterResult::Transaction(plan))
    });
    let b = EditorState::new_with_extensions(
        TextInput::Text(&text("B")),
        EditorSelection::single(0, 0),
        filter.into(),
    )
    .unwrap();
    let p = cm::MergeView::new(state(text("A")), b, None).unwrap();
    let old = [p.a.state(), p.b.state()];
    armed.store(true, Ordering::SeqCst);
    let change = edit(old[1].text(), 0..1, "A");
    p.b.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&change)),
        ..Default::default()
    }])
    .unwrap();
    assert_eq!(
        [
            units(p.a.state().text()),
            units(p.b.state().text()),
            p.chunks().len().to_string(),
            Arc::ptr_eq(&p.chunks(), &chunks(&p.b.state())).to_string(),
            chunks(&old[1]).len().to_string()
        ],
        fixture("filtered-publication").as_slice()
    );
    let checked = p.presentation().unwrap();
    assert!(checked.chunks().is_empty());
    assert!(checked.state(Side::B).same_snapshot(&p.b.state()));
    assert!(!old[0].same_snapshot(&p.a.state()));
    assert!(Arc::ptr_eq(&chunks(&old[0]), &chunks(&old[1])));
}

#[test]
fn cold_mount_fails_but_raw_state_and_subsequent_effects_work() {
    let v = installed("LONG", "B");
    let old = v.state();
    let empty = installed("", "").state();
    send(
        &v,
        cm::original_doc_change_effect(&empty, ChangeSet::of(0, []).unwrap()).unwrap(),
    );
    let mixed = v.state();
    assert_eq!(
        [
            Arc::ptr_eq(
                &cm::get_original_doc(&mixed).unwrap(),
                &cm::get_original_doc(&empty).unwrap()
            )
            .to_string(),
            Arc::ptr_eq(&chunks(&old), &chunks(&mixed)).to_string(),
            chunks(&mixed)[0].end_a().to_string()
        ],
        fixture("outside-saved-empty").as_slice()
    );
    let mut cold = cm::DeletionSurface::<()>::default().host(v.clone());
    assert!(
        cold.update(1..1, |_, _| panic!("offscreen"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        [match cold.update(0..1, |_, _| panic!("invalid body")) {
            Err(EditError::Configuration(ConfigurationError::InvalidFieldData)) => "RangeError",
            _ => panic!("expected missing geometry"),
        }],
        fixture("outside-cold-mount").as_slice()
    );
    assert!(mixed.same_snapshot(&v.state()));
    let restored_view = cm::Editor::new(mixed.clone());
    let original = cm::get_original_doc(&old).unwrap();
    send(
        &restored_view,
        cm::update_original_doc().of(Utf16OriginalDocUpdate::from_shared(
            original.clone(),
            ChangeSet::of(0, []).unwrap(),
        )),
    );
    let restored = restored_view.state();
    let geometry = unified_merge_state_utf16(&restored).unwrap().unwrap();
    assert_eq!(geometry.chunks()[0].end(Side::A), geometry.original().len());
    assert!(unified_merge_state_utf16(&mixed).is_err());
    assert_eq!(
        [
            Arc::ptr_eq(&chunks(&restored), &chunks(&mixed)).to_string(),
            Arc::ptr_eq(&original, &cm::get_original_doc(&restored).unwrap()).to_string(),
            cm::get_original_doc(&mixed).unwrap().len().to_string()
        ],
        fixture("outside-restored").as_slice()
    );
    assert_eq!(
        [
            cm::get_original_doc(&mixed).unwrap().len().to_string(),
            chunks(&mixed)[0].end_a().to_string()
        ],
        fixture("outside-original-state").as_slice()
    );
    send(
        &v,
        cm::update_original_doc().of(Utf16OriginalDocUpdate::new(
            text("B-invisible"),
            edit(&text(""), 0..0, "X"),
        )),
    );
    let after = v.state();
    assert_eq!(
        [
            units(&cm::get_original_doc(&after).unwrap()),
            chunks(&after).len().to_string(),
            cm::get_original_doc(&mixed).unwrap().len().to_string(),
            chunks(&mixed)[0].end_a().to_string()
        ],
        fixture("outside-length-mismatch").as_slice()
    );
    assert!(
        unified_merge_state_utf16(&after)
            .unwrap()
            .unwrap()
            .chunks()
            .is_empty()
    );
}
