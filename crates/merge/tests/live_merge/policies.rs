use super::*;
use std::{sync::Mutex, time::Duration};

fn replace(
    pair: &mut Utf16MergeSession,
    side: Side,
    range: Range<usize>,
    insert: Text,
) -> Result<(), codemirror_state::EditError> {
    let ch = ChangeSet::of(pair.state(side).text().len(), [Change::new(range, insert)])?;
    pair.dispatch(
        side,
        &[TransactionSpec {
            changes: Some(TransactionChanges::Prepared(&ch)),
            ..Default::default()
        }],
    )?;
    Ok(())
}
fn policy(
    f: impl Fn(&[u16], &[u16]) -> Vec<Utf16DiffChange> + Send + Sync + 'static,
) -> Utf16DiffPolicy {
    Utf16DiffPolicy {
        search: DiffConfig { scan_limit: 0 },
        timeout: Duration::from_nanos(1),
        diff_override: Some(Utf16DiffOverride::new(f)),
    }
}
#[test]
fn replacement_policy_applies_only_to_future_document_windows() {
    let doc = |unit: u16, last| {
        let mut v = vec![0xd800, unit, 10];
        v.extend("0123456789\n".repeat(250).encode_utf16());
        v.push(last);
        state(Text::from_units(&v).unwrap())
    };
    let mut d = Utf16MergeSession::new(doc(88, 76), doc(89, 82), Default::default());
    let old = d.chunks().to_vec();
    let observed = Arc::new(Mutex::new(vec![]));
    let calls = observed.clone();
    d.reconfigure_diff(policy(move |a, b| {
        calls
            .lock()
            .unwrap()
            .push([a.len(), b.len(), a[0] as usize, b[0] as usize]);
        vec![Utf16DiffChange {
            a: 0..a.len(),
            b: 0..b.len(),
        }]
    }));
    let selection = EditorSelection::single(1, 1);
    d.dispatch(
        Side::B,
        &[TransactionSpec {
            selection: Some(&selection),
            ..Default::default()
        }],
    )
    .unwrap();
    assert_eq!(
        [
            observed.lock().unwrap().len().to_string(),
            d.chunks()
                .iter()
                .zip(&old)
                .all(|(a, b)| a.shares_changes_with(b))
                .to_string()
        ],
        fixture("diff-lazy").as_slice()
    );
    let peer = d.state(Side::A).clone();
    let low = Text::from_units(&[0xdc00]).unwrap();
    replace(&mut d, Side::B, 1..2, low.clone()).unwrap();
    // The pin publishes setChunks to the other pane. The session publishes
    // to its shared list, not to fields on the retained peer editor state.
    assert!(peer.same_snapshot(d.state(Side::A)));
    assert_eq!(
        [
            json!(*observed.lock().unwrap()).to_string(),
            d.chunks()[0].changes()[0].b.end.to_string(),
            d.chunks()
                .last()
                .unwrap()
                .shares_changes_with(&old[1])
                .to_string()
        ],
        fixture("diff-window").as_slice()
    );
    let snapshot = d.state(Side::B).clone();
    let before = d.chunks().to_vec();
    d.reconfigure_diff(policy(|a, _| {
        vec![Utf16DiffChange {
            a: 0..a.len() + 1,
            b: 0..0,
        }]
    }));
    assert!(replace(&mut d, Side::B, 0..1, text("x")).is_err());
    assert!(snapshot.same_snapshot(d.state(Side::B)));
    assert!(
        before
            .iter()
            .zip(d.chunks())
            .all(|(a, b)| a.shares_changes_with(b))
    );
    d.reconfigure_diff(Utf16DiffPolicy::default());
    replace(&mut d, Side::A, 1..2, low).unwrap();
    assert_eq!(
        [
            observed.lock().unwrap().len().to_string(),
            d.chunks().len().to_string(),
            d.chunks()[0].shares_changes_with(&old[1]).to_string()
        ],
        fixture("diff-reset").as_slice()
    );
}

#[test]
fn standalone_and_implicit_editor_limits_are_distinct() {
    let units = |c: &str| text(&(c.repeat(300) + "------" + &c.repeat(300))).to_units();
    let (a, b) = (units("a"), units("b"));
    assert_eq!(
        [diff_utf16(&a, &b), presentable_diff_utf16(&a, &b)].map(|d| d.changes.len().to_string()),
        fixture("standalone-limit").as_slice()
    );
    let editor = DiffConfig::default();
    assert_eq!(
        [
            editor.diff_utf16(&a, &b),
            editor.presentable_diff_utf16(&a, &b)
        ]
        .map(|d| d.changes.len().to_string()),
        fixture("editor-limit").as_slice()
    );
}

#[test]
fn public_search_has_no_extra_work_cutoff() {
    let doc = |c: char| {
        text(&format!(
            "{}-----{}",
            c.to_string().repeat(1400),
            c.to_string().repeat(1400)
        ))
    };
    let (a, b) = (doc('a'), doc('b'));
    let options = stock::DiffOptions::default();
    let changes = stock::diff(&a.to_units(), &b.to_units(), &options);
    let raw: Vec<_> = changes
        .iter()
        .map(|c| [c.from_a, c.to_a, c.from_b, c.to_b])
        .collect();
    let standalone = stock::Chunk::build(&a, &b, &options).unwrap();
    let pair = stock::MergeView::new(
        state(a.clone()),
        state(b.clone()),
        Some(Utf16DiffPolicy::default()),
    )
    .unwrap();
    let unified = EditorState::new_with_extensions(
        TextInput::Text(&b),
        EditorSelection::single(0, 0),
        stock::unified_merge_view_with_policy(a, Default::default(), Utf16DiffPolicy::default()),
    )
    .unwrap();
    for chunks in [
        standalone,
        pair.chunks(),
        stock::get_chunks(&unified).unwrap().unwrap().chunks,
    ] {
        assert_eq!(
            [
                json!(raw).to_string(),
                chunks[0].precise.to_string(),
                chunks[0].changes.len().to_string()
            ],
            fixture("standalone-long").as_slice()
        );
    }
}

#[test]
fn replace_and_clear_session_deadline() {
    let word = |c: &str| text(&(c.repeat(100) + "-----" + &c.repeat(100)));
    let mut d = Utf16MergeSession::new(state(word("a")), state(text("same")), Default::default());
    let mut second = Utf16MergeSession::with_diff_policy(
        state(text("A")),
        state(text("B")),
        policy(|a, b| {
            vec![Utf16DiffChange {
                a: 0..a.len(),
                b: 0..b.len(),
            }]
        }),
    )
    .unwrap();
    for (name, timeout, c) in [
        ("timeout-expired", Duration::from_nanos(1), "b"),
        ("timeout-removed", Duration::ZERO, "c"),
    ] {
        d.reconfigure_diff(Utf16DiffPolicy {
            timeout,
            ..Default::default()
        });
        let end = d.state(Side::B).text().len();
        replace(&mut d, Side::B, 0..end, word(c)).unwrap();
        let ch = &d.chunks()[0];
        assert_eq!(
            [ch.precise().to_string(), ch.changes().len().to_string()],
            fixture(name).as_slice()
        );
        let saved = ch.clone();
        replace(&mut second, Side::B, 1..1, text("!")).unwrap();
        let order = if name == "timeout-expired" {
            "order-expired"
        } else {
            "order-removed"
        };
        assert_eq!(
            [
                second.chunks()[0].precise().to_string(),
                d.chunks()[0].shares_changes_with(&saved).to_string()
            ],
            fixture(order).as_slice()
        );
        if name == "timeout-expired" {
            let doc = d.state(Side::A).text();
            let ch = Utf16Chunk::build_with_policy(
                doc,
                doc,
                &policy(|_, _| vec![Utf16DiffChange { a: 0..1, b: 0..1 }]),
            )
            .unwrap();
            assert_eq!(
                [ch[0].precise().to_string()],
                fixture("override-after-timeout").as_slice()
            );
        }
    }
}

#[test]
fn unreported_gaps_survive_updates_without_an_extra_full_diff() {
    let calls = Arc::new(Mutex::new(vec![]));
    let log = calls.clone();
    let mut pair = Utf16MergeSession::with_diff_policy(
        state(text("ax\nfar")),
        state(text("by\nfar")),
        policy(move |a, b| {
            log.lock().unwrap().push([a.len(), b.len()]);
            vec![]
        }),
    )
    .unwrap();
    replace(&mut pair, Side::B, 1..1, text("!")).unwrap();
    let hidden = pair.chunks().len();
    pair.reconfigure_diff(policy(|_, _| vec![Utf16DiffChange { a: 0..1, b: 0..1 }]));
    replace(&mut pair, Side::A, 0..1, text("z")).unwrap();
    let ch = &pair.chunks()[0];
    assert_eq!(
        [
            json!(*calls.lock().unwrap()).to_string(),
            hidden.to_string(),
            ch.range(Side::A).start.to_string(),
            ch.range(Side::A).end.to_string(),
            ch.range(Side::B).start.to_string(),
            ch.range(Side::B).end.to_string(),
            ch.changes()[0].a.end.to_string(),
            ch.changes()[0].b.end.to_string()
        ],
        fixture("partial-override").as_slice()
    );
    assert!(
        policy(|_, _| vec![Utf16DiffChange { a: 1..2, b: 0..1 }])
            .presentable_diff(&[97, 98, 99], &[88])
            .is_err()
    );
}

#[test]
fn override_sees_clipped_input_but_cannot_emit_outside_the_document() {
    let log = Arc::new(Mutex::new(vec![]));
    let calls = log.clone();
    let mut pair = Utf16MergeSession::with_diff_policy(
        state(text("A")),
        state(text(&"B".repeat(3000))),
        policy(move |a, b| {
            calls.lock().unwrap().push([a.len(), b.len()]);
            vec![]
        }),
    )
    .unwrap();
    replace(&mut pair, Side::B, 1500..1500, text("!")).unwrap();
    assert_eq!(
        [
            json!(*log.lock().unwrap()).to_string(),
            pair.chunks().len().to_string()
        ],
        fixture("clipped-override").as_slice()
    );
    pair.reconfigure_diff(policy(|_, _| vec![Utf16DiffChange { a: 0..0, b: 0..1 }]));
    let old = pair.state(Side::B).clone();
    assert!(replace(&mut pair, Side::B, 1500..1500, text("x")).is_err());
    assert!(old.same_snapshot(pair.state(Side::B)));
}

#[test]
fn unified_policy_observes_both_sides_and_equal_input() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let calls = log.clone();
    let p = policy(move |a, b| {
        calls.lock().unwrap().push((a.to_vec(), b.to_vec()));
        if a == b {
            vec![]
        } else {
            vec![Utf16DiffChange {
                a: 0..a.len(),
                b: 0..b.len(),
            }]
        }
    });
    let orig = Text::from_units(&[0xd800]).unwrap();
    let ext = unified_merge_with_diff_policy_utf16(orig.clone(), Default::default(), p);
    let state = EditorState::new_with_extensions(
        TextInput::Text(&orig),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap();
    let state = update_original(&state, 1..1, "!");
    let plan = reject_chunk_utf16(&state, None).unwrap().unwrap();
    let end = state
        .prepare_transaction(&[plan.as_spec()])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(
        unified_merge_state_utf16(&end)
            .unwrap()
            .unwrap()
            .chunks()
            .is_empty()
    );
    let a = vec![0xd800];
    let b = vec![0xd800, 33];
    assert_eq!(
        *log.lock().unwrap(),
        [(a.clone(), a.clone()), (b.clone(), a), (b.clone(), b)]
    );
}

#[test]
fn direct_original_and_pane_effects_have_shared_typed_identity() {
    let doc = text("same");
    let s = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        configured_unified_merge_utf16(doc.clone(), Default::default()),
    )
    .unwrap();
    let planned = original_doc_change_effect_utf16(&s, edit(&doc, 0..1, "S")).unwrap();
    assert_eq!(
        planned.get(update_original_doc_utf16()).unwrap().doc(),
        &text("Same")
    );
    let apply = |s: &EditorState, e| {
        s.prepare_transaction(&[TransactionSpec {
            effects: &[e],
            ..Default::default()
        }])?
        .apply()
        .map(|tr| tr.state)
    };
    let raw = update_original_doc_utf16().of(Utf16OriginalDocUpdate::new(
        text("different"),
        edit(&doc, 0..0, ""),
    ));
    let s = apply(&s, raw).unwrap();
    let m = unified_merge_state_utf16(&s).unwrap().unwrap();
    assert_eq!(
        [
            String::from_utf16(&m.original().to_units()).unwrap(),
            m.chunks().len().to_string()
        ],
        fixture("raw-effect").as_slice()
    );
    let wrong = update_original_doc_utf16().of(Utf16OriginalDocUpdate::new(
        text("Different"),
        edit(m.original(), 0..1, "Q"),
    ));
    let next = apply(&s, wrong).unwrap();
    let m = unified_merge_state_utf16(&next).unwrap().unwrap();
    assert_eq!(
        [
            String::from_utf16(&m.original().to_units()).unwrap(),
            m.chunks().len().to_string()
        ],
        fixture("inconsistent-effect").as_slice()
    );
    let bad = update_original_doc_utf16().of(Utf16OriginalDocUpdate::new(
        text(""),
        edit(m.original(), 0..1, "x"),
    ));
    assert!(apply(&next, bad).is_err());
    let mut pair = Utf16MergeSession::new_with_collapse(
        state(doc.clone()),
        state(doc),
        Default::default(),
        CollapseConfig {
            margin: 1,
            min_size: 1,
        },
    );
    let start = pair.collapsed_ranges(Side::B).next().unwrap().start;
    let effect = Utf16UnifiedMerge::expand_effect(start);
    assert_eq!(effect.get(uncollapse_unchanged_utf16()), Some(&start));
    pair.dispatch(
        Side::B,
        &[TransactionSpec {
            effects: &[effect],
            ..Default::default()
        }],
    )
    .unwrap();
    assert_eq!(
        [Side::A, Side::B].map(|side| pair.collapsed_ranges(side).next().is_some().to_string()),
        fixture("single-pane-effect").as_slice()
    );
}

#[test]
fn export_inventory_and_negative_public_calls() {
    assert_eq!(
        fixture("exports"),
        [
            "Change,Chunk,MergeView,acceptChunk,diff,getChunks,getOriginalDoc,goToNextChunk,goToPreviousChunk,mergeViewSiblings,originalDocChangeEffect,presentableDiff,rejectChunk,uncollapseUnchanged,unifiedMergeView,updateOriginalDoc"
        ]
    );
    let one = unified("old", "draft", Default::default());
    assert_eq!(
        [
            go_to_next_chunk_utf16(&one).unwrap().is_some().to_string(),
            go_to_previous_chunk_utf16(&one)
                .unwrap()
                .is_some()
                .to_string()
        ],
        fixture("one-navigation").as_slice()
    );
    assert!(
        policy(|_, _| vec![])
            .diff(&[65], &[66])
            .unwrap()
            .changes
            .is_empty()
    );
}
