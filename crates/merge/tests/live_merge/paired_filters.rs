use super::*;
use codemirror_merge::stock as cm;
use codemirror_state::{
    ConfigurationError, EditError,
    utf16::{Extension, StateConfig, TransactionFilterResult},
};
use std::{cell::RefCell, rc::Rc};

#[path = "dispatch_order.rs"]
mod dispatch_order;
#[path = "field_order.rs"]
mod field_order;

thread_local! {
    static PAIR: RefCell<Option<Rc<cm::MergeView>>> = const {RefCell::new(None)};
    static LOG: RefCell<Vec<Value>> = const {RefCell::new(Vec::new())};
}
fn fresh(side: &str, extensions: Extension) -> cm::PaneConfig<'static> {
    cm::PaneConfig {
        doc: TextInput::Units(if side == "a" { &[65] } else { &[66] }),
        selection: EditorSelection::single(0, 0),
        extensions,
    }
}

#[test]
fn filtered_constructor_keeps_siblings_without_installing_the_chunk_field() {
    for skip in ["a", "b"] {
        let pane = |side| {
            let init = std::sync::atomic::AtomicBool::new(true);
            let cfg = StateConfig::default().with_transaction_filter(move |_, mut tr| {
                if side == skip
                    && !tr.effects.is_empty()
                    && init.swap(false, std::sync::atomic::Ordering::SeqCst)
                {
                    tr.effects.clear();
                }
                Ok(TransactionFilterResult::Transaction(tr))
            });
            fresh(side, cfg.into())
        };
        let p = cm::MergeView::from_panes(pane("a"), pane("b"), Default::default()).unwrap();
        let v = if skip == "a" { &p.a } else { &p.b };
        let held = v.state();
        let links = |editor: &cm::Editor| {
            cm::merge_view_siblings(editor).is_some_and(|s| {
                if skip == "a" {
                    s.a.same_view(editor) && s.b.same_view(&p.b)
                } else {
                    s.b.same_view(editor) && s.a.same_view(&p.a)
                }
            })
        };
        let mut row = vec![
            json!(p.chunks().len()),
            json!(cm::get_chunks(&held).unwrap().is_none()),
            json!(links(v)),
            json!(links(&cm::Editor::new(held.clone()))),
        ];
        dispatch(v, 0..1, if skip == "a" { "B" } else { "A" }).unwrap();
        row.extend([
            json!(p.chunks().len()),
            json!(cm::get_chunks(&v.state()).unwrap().is_none()),
            json!(links(v)),
            json!(cm::get_chunks(&held).unwrap().is_none()),
        ]);
        check(&format!("constructor-filter-{skip}"), &row);
    }
}

fn host_frame(
    host: &mut impl FnMut(Value) -> Value,
    pair: &cm::MergeView,
    heights: [u32; 2],
    first: bool,
) {
    let panes = [&pair.a, &pair.b];
    let reply = host(
        json!({"op":"framePanes", "text":panes.map(|v|string(&v.state())), "lineHeights":heights,
        "spacers":panes.map(|v|v.spacers().unwrap().iter().map(|s|s.height).collect::<Vec<_>>())}),
    );
    let axis = |i: usize| [0, 1].map(|p: usize| reply[p][i].as_f64().unwrap());
    frame_copy::measure(pair, axis(0), axis(1), axis(2), first);
}

pub(super) fn constructor_host(host: &mut impl FnMut(Value) -> Value) {
    use codemirror_view::view::utf16::{exception_sink, update_listener};
    use std::sync::Mutex;
    for missing in ["a", "b"] {
        let errors = Arc::new(Mutex::new(vec![]));
        let updates = Arc::new(Mutex::new(vec![]));
        let pane = |side| {
            let init = std::sync::atomic::AtomicBool::new(true);
            let cfg = StateConfig::default().with_transaction_filter(move |_, mut tr| {
                if init.swap(false, std::sync::atomic::Ordering::SeqCst) && side == missing {
                    tr.effects.clear();
                }
                Ok(TransactionFilterResult::Transaction(tr))
            });
            let log = errors.clone();
            let sink = exception_sink(move |e| {
                assert_eq!(e.context, Some("view plugin construction"));
                log.lock()
                    .unwrap()
                    .push(json!([side, e.message.split(':').next().unwrap()]));
            });
            let log = updates.clone();
            let listen = update_listener(move |u| {
                log.lock()
                    .unwrap()
                    .push(json!([side, u.transactions().len()]));
                Ok(())
            });
            fresh(side, Extension::group([cfg.into(), sink, listen]))
        };
        let p = cm::MergeView::from_panes(
            pane("a"),
            pane("b"),
            cm::Reconfigure {
                revert_to: Some(Some(Side::B)),
                ..Default::default()
            },
        )
        .unwrap();
        let at_creation = json!(*errors.lock().unwrap());
        let state = || {
            if missing == "a" {
                p.a.state()
            } else {
                p.b.state()
            }
        };
        let _copy = cm::Editor::new(state());
        let controls = || {
            p.update_revert_controls([0..1, 0..1], |_| Some(0.))
                .unwrap()
        };
        assert!(updates.lock().unwrap().is_empty());
        host_frame(host, &p, [20, 20], true);
        let frames = std::mem::take(&mut *updates.lock().unwrap());
        let control = controls().pop().unwrap();
        let name = format!("constructor-host-{missing}");
        assert_eq!(
            host(json!({"op":"factory","kind":"revert","id":name})),
            name
        );
        assert_eq!(host(json!({"op":"attach","ids":[name]})), name);
        assert_eq!(host(json!({"op":"activate","id":name})), name);
        assert!(p.click_revert_control(&control.id).unwrap());
        assert!(controls().is_empty());
        host(json!({"op":"attach","ids":[]}));
        let expected = fixture(&name);
        assert_eq!(json!(frames).to_string(), expected[0]);
        assert_eq!(
            [
                at_creation.to_string(),
                json!(*errors.lock().unwrap()).to_string(),
                json!(*updates.lock().unwrap()).to_string(),
                string(&p.a.state()),
                string(&p.b.state()),
                p.chunks().len().to_string(),
                cm::get_chunks(&state()).unwrap().is_none().to_string(),
                (!host(json!({"op":"connected","id":name})).as_bool().unwrap()).to_string()
            ],
            expected[1..]
        );
        let side = if missing == "a" { Side::A } else { Side::B };
        let scene = frame_copy::FrameCopy::new(side);
        let heights = if side == Side::A { [20, 20] } else { [40, 20] };
        for first in [true, false, false] {
            host_frame(host, &scene.pair, heights, first);
        }
        let id = scene
            .pair
            .update_revert_controls([0..1, 0..1], |_| Some(0.))
            .unwrap()
            .pop()
            .unwrap()
            .id;
        let name = format!("frame-copy-{missing}");
        host(json!({"op":"factory","kind":"revert","id":name}));
        host(json!({"op":"attach","ids":[name]}));
        assert_eq!(host(json!({"op":"activate","id":name})), name);
        assert_eq!(scene.click(&id), fixture(&name).join("\t"));
    }
}

fn raw(s: &EditorState) -> cm::ChunkArray {
    cm::get_chunks(s).unwrap().unwrap().chunks
}
fn string(s: &EditorState) -> String {
    String::from_utf16(&s.text().to_units()).unwrap()
}
fn values(p: &cm::MergeView) -> Vec<Value> {
    let (a, b) = (p.a.state(), p.b.state());
    vec![
        json!(string(&a)),
        json!(string(&b)),
        json!(p.chunks().len()),
        json!(Arc::ptr_eq(&p.chunks(), &raw(&a))),
        json!(Arc::ptr_eq(&p.chunks(), &raw(&b))),
    ]
}
fn check(name: &str, values: &[Value]) {
    let actual: Vec<_> = values
        .iter()
        .map(|v| v.as_str().map_or_else(|| v.to_string(), String::from))
        .collect();
    assert_eq!(actual, fixture(name), "{name}");
}
fn log(kind: &str, side: &str, data: Value, p: &cm::MergeView) {
    let mut row = vec![json!(kind), json!(side), data];
    row.extend(values(p));
    LOG.with_borrow_mut(|log| log.push(json!(row)));
}
fn pane(doc: &str, side: &'static str, mode: &'static str) -> EditorState {
    let filter = StateConfig::default().with_transaction_filter(move |start, mut tr| {
        if tr.changes.is_empty() && !tr.effects.is_empty() {
            PAIR.with_borrow(|p| -> Result<(), EditError> {
                let Some(p) = p else { return Ok(()) };
                log("filter", side, json!(string(start)), p);
                if side == "a" && mode == "error" {
                    return Err(EditError::InvalidRange);
                }
                if side == "b" && mode == "reenter" {
                    p.a.dispatch(&[TransactionSpec {
                        selection: Some(&EditorSelection::single(1, 1)),
                        ..Default::default()
                    }])?;
                }
                if side == "b" && mode == "recursive-target" {
                    p.b.dispatch(&[TransactionSpec {
                        selection: Some(&EditorSelection::single(1, 1)),
                        ..Default::default()
                    }])?;
                }
                if mode == "ordered" {
                    if side == "a" && LOG.with_borrow(|log| log.iter().any(|r| r[0] == "update")) {
                        tr.changes = edit(start.text(), 0..0, "!");
                    }
                } else if side == if mode == "peer" { "a" } else { "b" } {
                    tr.changes = edit(start.text(), 0..0, "!");
                    if mode == "replace" {
                        tr.effects.clear();
                    }
                }
                Ok(())
            })?;
        }
        Ok(TransactionFilterResult::Transaction(tr))
    });
    let listen = codemirror_view::view::utf16::update_listener(move |u| {
        PAIR.with_borrow(|p| {
            if let Some(p) = p {
                assert!(
                    u.state()
                        .same_snapshot(&(if side == "b" { &p.b } else { &p.a }).state())
                );
                log("update", side, json!(u.transactions().len()), p);
            }
        });
        Ok(())
    });
    EditorState::new_with_extensions(
        TextInput::Text(&text(doc)),
        EditorSelection::single(0, 0),
        Extension::group([filter.into(), listen]),
    )
    .unwrap()
}
fn dispatch(v: &cm::Editor, range: Range<usize>, s: &str) -> Result<(), EditError> {
    let change = edit(v.state().text(), range, s);
    v.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Prepared(&change)),
        ..Default::default()
    }])
}
fn setup(mode: &'static str) -> Rc<cm::MergeView> {
    let p = Rc::new(cm::MergeView::new(pane("A", "a", mode), pane("B", "b", mode), None).unwrap());
    PAIR.set(Some(p.clone()));
    LOG.take();
    p
}
#[test]
fn filtered_fields_callbacks_and_continuation_match_the_pin() {
    for mode in ["append", "replace", "peer", "reenter"] {
        let p = setup(mode);
        let (old_a, old_b) = (p.a.state(), p.b.state());
        dispatch(&p.b, 0..1, "A").unwrap();
        PAIR.set(None);
        let name = format!("pair-{mode}");
        let mut row = values(&p);
        row.extend([
            json!(Arc::ptr_eq(&raw(&old_a), &raw(&old_b))),
            json!(raw(&old_b).len()),
        ]);
        check(&name, &row);
        let actual = LOG.take();
        let pin: Vec<Value> =
            serde_json::from_str(fixture(&format!("{name}-callbacks"))[0]).unwrap();
        assert_eq!(actual, pin);
        assert_eq!(p.presentation().is_ok(), mode != "replace");
        if mode == "reenter" {
            let head = p.a.state().selection().main().head();
            check("pair-nested", &[json!(head), json!(head)]);
        }
        let held = p.b.state();
        dispatch(&p.a, 0..0, "?").unwrap();
        let mut row = values(&p);
        row.push(json!(
            p.chunks()
                .iter()
                .map(|c| [c.from_a, c.to_a, c.from_b, c.to_b])
                .collect::<Vec<_>>()
        ));
        row.push(json!(raw(&held).len()));
        check(&format!("{name}-continue"), &row);
        assert!(p.presentation().is_ok());
        // A new view with a retained pane state owns only its own dispatch.
        let independent = cm::Editor::new(held);
        let before = p.b.state();
        let array = p.chunks();
        dispatch(&independent, 0..0, "+").unwrap();
        assert!(before.same_snapshot(&p.b.state()));
        assert!(Arc::ptr_eq(&array, &p.chunks()));
        let siblings = cm::merge_view_siblings(&independent).unwrap();
        assert!(siblings.a.same_view(&p.a) && siblings.b.same_view(&independent));
    }
}
#[test]
fn failed_publication_is_atomic_even_when_the_peer_filter_read_the_target() {
    for mode in ["error", "recursive-target"] {
        let p = setup(mode);
        let (a, b, raw) = (p.a.state(), p.b.state(), p.chunks());
        let change = edit(b.text(), 0..1, "A");
        assert_eq!(
            p.b.dispatch_atomic(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&change)),
                ..Default::default()
            }]),
            Err(if mode == "error" {
                EditError::InvalidRange
            } else {
                ConfigurationError::DependencyCycle.into()
            })
        );
        PAIR.set(None);
        let log = LOG.take();
        assert!(log.iter().all(|r| r[0] == "filter"));
        if mode == "error" {
            assert_eq!(
                log.last().unwrap(),
                &json!(["filter", "a", "A", "A", "!A", 0, false, true])
            );
        } else {
            assert_eq!(
                fixture("pair-recursive-target"),
                ["RangeError", "B", "1", "0", "true"]
            );
        }
        assert!(a.same_snapshot(&p.a.state()) && b.same_snapshot(&p.b.state()));
        assert!(a.same_snapshot(p.a.view().state()) && b.same_snapshot(p.b.view().state()));
        assert!(Arc::ptr_eq(&raw, &p.chunks()));
        dispatch(&p.a, 0..0, "?").unwrap();
        assert!(p.presentation().is_ok());
    }
}
#[test]
fn peer_filter_observes_the_target_listener() {
    let p = setup("ordered");
    dispatch(&p.b, 0..1, "A").unwrap();
    PAIR.set(None);
    let notified = LOG.take().iter().any(|r| r[0] == "update" && r[1] == "b");
    check(
        "pair-listener-dependent",
        &[
            json!(notified),
            json!(string(&p.a.state())),
            json!(string(&p.b.state())),
            json!(p.chunks().len()),
        ],
    );
}

#[test]
fn recursive_target_filter_keeps_the_nested_update_and_published_array() {
    let p = setup("recursive-target");
    let old = p.chunks();
    assert_eq!(
        dispatch(&p.b, 0..1, "A"),
        Err(EditError::MismatchedSnapshot)
    );
    PAIR.set(None);
    let state = p.b.state();
    assert!(state.same_snapshot(p.b.view().state()));
    check(
        "pair-recursive-target",
        &[
            json!("RangeError"),
            json!(string(&state)),
            json!(state.selection().main().head()),
            json!(p.chunks().len()),
            json!(Arc::ptr_eq(&raw(&state), &old)),
        ],
    );
}

#[test]
fn collapse_click_uses_the_panes_own_mapped_range_and_field() {
    let p = Rc::new(
        cm::MergeView::configured(
            pane("A\nr1\nr2\nr3\nend", "a", "replace"),
            pane("B\nr1\nr2\nr3\nend", "b", "replace"),
            cm::Reconfigure {
                collapse: Some(Some(CollapseConfig {
                    min_size: 1,
                    margin: 1,
                })),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    PAIR.set(Some(p.clone()));
    dispatch(&p.b, 0..1, "A").unwrap();
    PAIR.set(None);
    LOG.take();
    let starts = || {
        [Side::A, Side::B].map(|side| {
            p.collapsed_ranges(side)
                .unwrap()
                .iter()
                .map(|r| r.start)
                .collect::<Vec<_>>()
        })
    };
    let before = starts();
    assert!(p.presentation().is_err());
    assert!(p.expand(Side::B, before[1][0]).unwrap());
    check(
        "pair-split-collapse",
        &[
            json!(before),
            json!(starts()),
            json!(Arc::ptr_eq(&raw(&p.b.state()), &p.chunks())),
        ],
    );
}

#[test]
fn measurement_callback_cannot_reinstall_a_reset_control() {
    let scenario = paired_control::FilteredPair::new();
    let p = &scenario.pair;
    let old = scenario.control().unwrap();
    assert!(
        p.update_revert_controls([0..1, 0..1], |_| {
            let s = p.presentation().unwrap();
            assert_eq!(s.chunks().len(), 1);
            p.reconfigure(cm::Reconfigure {
                new_renderer: true,
                ..Default::default()
            })
            .unwrap();
            Some(1.)
        })
        .is_none()
    );
    assert!(!p.click_revert_control(&old).unwrap());
    assert!(scenario.control().is_some());
}

fn bounds(raw: &cm::ChunkArray) -> Value {
    json!(
        raw.iter()
            .map(|c| [c.from_a, c.to_a, c.from_b, c.to_b])
            .collect::<Vec<_>>()
    )
}
#[test]
fn incremental_windows_keep_outside_records_until_their_own_window_changes() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let doc = |c| text(&format!("{c}\n{}{c}", "x\n".repeat(1200)));
    let armed = Arc::new(AtomicBool::new(false));
    let enabled = armed.clone();
    let filter = StateConfig::default().with_transaction_filter(move |start, mut tr| {
        if enabled.load(Ordering::SeqCst) && tr.changes.is_empty() && !tr.effects.is_empty() {
            let end = start.text().len();
            tr.changes = edit(start.text(), end - 3..end, "");
        }
        Ok(TransactionFilterResult::Transaction(tr))
    });
    let b = EditorState::new_with_extensions(
        TextInput::Text(&doc('B')),
        EditorSelection::single(0, 0),
        filter.into(),
    )
    .unwrap();
    let p = cm::MergeView::new(state(doc('A')), b, None).unwrap();
    let old = p.chunks().last().unwrap().clone();
    armed.store(true, Ordering::SeqCst);
    dispatch(&p.b, 0..1, "A").unwrap();
    armed.store(false, Ordering::SeqCst);
    let held = p.b.state();
    let far = p.chunks().last().unwrap().clone();
    dispatch(&p.a, 0..1, "?").unwrap();
    check(
        "pair-retained-window",
        &[
            json!(Arc::ptr_eq(&far, &old)),
            json!(Arc::ptr_eq(&far, p.chunks().last().unwrap())),
            json!(far.from_b),
            json!(p.b.state().text().len()),
            json!(p.chunks().len()),
            json!(raw(&held).len()),
        ],
    );
    assert!(matches!(
        p.presentation(),
        Err(ConfigurationError::InvalidFieldData)
    ));
    let end = held.text().len();
    dispatch(&p.b, end..end, "\nx\nA").unwrap();
    check(
        "pair-rebuilt-window",
        &[
            json!(Arc::ptr_eq(&far, p.chunks().last().unwrap())),
            bounds(&p.chunks()),
        ],
    );
    assert!(p.presentation().is_ok());
}
#[test]
fn a_stale_prepared_batch_is_checked_after_stock_array_publication() {
    use codemirror_view::view::utf16::TransactionStep;
    for order in ["first", "last"] {
        let p = cm::MergeView::new(state(text("A")), state(text("B")), None).unwrap();
        let old = p.chunks();
        let steps = || {
            let b = p.b.state();
            let change = edit(b.text(), 0..1, "A");
            let edit = TransactionStep::apply(
                b.prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&change)),
                    ..Default::default()
                }])
                .unwrap(),
            )
            .unwrap();
            let foreign = TransactionStep::apply(
                state(text("QQ"))
                    .prepare_transaction(&[TransactionSpec {
                        selection: Some(&EditorSelection::single(1, 1)),
                        ..Default::default()
                    }])
                    .unwrap(),
            )
            .unwrap();
            if order == "first" {
                vec![foreign, edit]
            } else {
                vec![edit, foreign]
            }
        };
        assert_eq!(
            p.b.update_atomic(steps()),
            Err(EditError::MismatchedSnapshot)
        );
        assert!(Arc::ptr_eq(&old, &p.chunks()));
        assert_eq!(p.b.update(steps()), Err(EditError::MismatchedSnapshot));
        check(
            &format!("foreign-batch-{order}"),
            &[
                json!("RangeError"),
                json!(Arc::ptr_eq(&old, &p.chunks())),
                bounds(&p.chunks()),
                json!(string(&p.b.state())),
                json!(Arc::ptr_eq(&old, &raw(&p.b.state()))),
            ],
        );
    }
}

#[test]
fn raw_constructor_does_not_require_checked_relative_changes() {
    let policy = Utf16DiffPolicy {
        diff_override: Some(Utf16DiffOverride::new(|_, _| {
            vec![Utf16DiffChange {
                a: Range { start: 2, end: 1 },
                b: 0..1,
            }]
        })),
        ..Default::default()
    };
    let p = cm::MergeView::new(state(text("#!?")), state(text("?!#")), Some(policy)).unwrap();
    let c = p.chunks()[0].changes[0];
    check(
        "pair-raw-initial",
        &[
            bounds(&p.chunks()),
            json!([[c.from_a, c.to_a, c.from_b, c.to_b]]),
            json!(Arc::ptr_eq(&raw(&p.a.state()), &p.chunks())),
        ],
    );
    assert!(matches!(
        p.presentation(),
        Err(ConfigurationError::InvalidFieldData)
    ));
    p.reconfigure_diff(Default::default());
    dispatch(&p.b, 0..3, "#!?").unwrap();
    assert!(p.presentation().unwrap().chunks().is_empty());
}

#[test]
fn raw_records_outlive_their_geometry_but_not_control_authority() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for destination in [Side::B, Side::A] {
        let armed = Arc::new(AtomicBool::new(false));
        let on = armed.clone();
        let filter = StateConfig::default().with_transaction_filter(move |s, mut tr| {
            if on.swap(false, Ordering::SeqCst) && tr.changes.is_empty() && !tr.effects.is_empty() {
                tr.changes = edit(s.text(), 0..s.text().len(), "");
            }
            Ok(TransactionFilterResult::Transaction(tr))
        });
        let b = EditorState::new_with_extensions(
            TextInput::Text(&text("keep\nNEW")),
            EditorSelection::single(0, 0),
            filter.into(),
        )
        .unwrap();
        let p = cm::MergeView::configured(
            state(text("keep\nOLD")),
            b,
            cm::Reconfigure {
                revert_to: Some(Some(destination)),
                ..Default::default()
            },
        )
        .unwrap();
        let start = p.b.state();
        let id = p
            .update_revert_controls([0..8, 0..8], |_| Some(0.))
            .unwrap()
            .pop()
            .unwrap()
            .id;
        let changes = edit(start.text(), 5..8, "LONG");
        let step = codemirror_view::view::utf16::TransactionStep::apply(
            start
                .prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    ..Default::default()
                }])
                .unwrap(),
        )
        .unwrap();
        armed.store(true, Ordering::SeqCst);
        p.b.update(vec![step]).unwrap();
        let (a, b, records) = (p.a.state(), p.b.state(), p.chunks());
        let c = &records[0];
        check(
            "pair-outside",
            &[
                json!(b.text().len()),
                json!([[c.from_a, c.to_a, c.from_b, c.to_b]]),
                json!(Arc::ptr_eq(&records, &raw(&b))),
            ],
        );
        assert!(matches!(
            p.presentation(),
            Err(ConfigurationError::InvalidFieldData)
        ));
        if destination == Side::A {
            assert!(p.click_revert_control(&id).unwrap());
            assert_eq!(string(&p.a.state()), "keep\n");
        } else {
            assert_eq!(p.click_revert_control(&id), Err(EditError::InvalidRange));
            assert!(a.same_snapshot(&p.a.state()) && b.same_snapshot(&p.b.state()));
            assert!(
                p.update_revert_controls([0..8, 0..0], |_| panic!("out of bounds"))
                    .unwrap()
                    .is_empty()
            );
            assert!(!p.click_revert_control(&id).unwrap());
            dispatch(&p.b, 0..0, "keep\nOLD").unwrap();
            check(
                "pair-outside-recovered",
                &[
                    json!(p.a.state().text() == p.b.state().text()),
                    json!(p.chunks().len()),
                ],
            );
            assert!(p.presentation().is_ok());
            assert_eq!(raw(&b)[0].from_b, 5);
        }
    }
}
