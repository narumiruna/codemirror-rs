use super::*;
use codemirror_state::utf16::{StateField, TransactionPlan};
use codemirror_view::view::utf16::update_listener;

fn pane(side: &'static str, action: &'static str, when: &'static str) -> cm::PaneConfig<'static> {
    let nested = std::sync::atomic::AtomicBool::new(false);
    let field = StateField::new(
        |_| Ok(()),
        move |_, update| {
            PAIR.with_borrow(|pair| {
                let Some(p) = pair else { return Ok(()) };
                let tr = update.transaction();
                let stage = if !tr.changes.is_empty() {
                    "user"
                } else if tr.effects.is_empty() {
                    "selection"
                } else if side == "b" {
                    "target"
                } else {
                    "peer"
                };
                LOG.with_borrow_mut(|log| {
                    log.push(json!([
                        stage,
                        side,
                        p.chunks().len(),
                        string(&p.a.state()),
                        string(&p.b.state())
                    ]))
                });
                if when == stage {
                    if action == "fail" {
                        return Err(ConfigurationError::InvalidFieldData);
                    }
                    let v = if side == "a" { &p.a } else { &p.b };
                    if action == "edit" {
                        if !nested.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            dispatch(v, 0..0, "?").unwrap();
                        }
                    } else {
                        v.dispatch(&[TransactionSpec {
                            selection: Some(&EditorSelection::single(1, 1)),
                            ..Default::default()
                        }])
                        .unwrap();
                    }
                }
                Ok(())
            })
        },
    );
    let listener = update_listener(move |u| {
        PAIR.with_borrow(|p| {
            if p.is_some() {
                LOG.with_borrow_mut(|l| {
                    l.push(json!([
                        "listener",
                        side,
                        u.start_state().selection().main().head(),
                        u.state().selection().main().head(),
                        u.transactions().len()
                    ]))
                });
            }
        });
        Ok(())
    });
    fresh(side, Extension::group([(&field).into(), listener]))
}

#[test]
fn pinned_fields_observe_chunk_publication_and_run_after_view_chain_validation() {
    for mode in [
        "success",
        "fail-user",
        "fail-target",
        "fail-peer",
        "reenter-user",
        "reenter-target",
        "reenter-peer",
        "edit-target",
        "edit-peer",
    ] {
        let (action, when) = mode.split_once('-').unwrap_or(("", ""));
        let p = Rc::new(
            cm::MergeView::from_panes(
                pane("a", action, when),
                pane("b", action, when),
                Default::default(),
            )
            .unwrap(),
        );
        PAIR.set(Some(p.clone()));
        LOG.take();
        let result = match dispatch(&p.b, 0..1, "A") {
            Ok(()) => "true",
            Err(EditError::InvalidRange) if mode == "edit-target" => "RangeError",
            Err(EditError::MismatchedSnapshot) if mode == "reenter-user" => "RangeError",
            Err(EditError::Configuration(ConfigurationError::InvalidFieldData))
                if action == "fail" =>
            {
                "RangeError"
            }
            other => panic!("{mode}: {other:?}"),
        };
        PAIR.set(None);
        let mut row = vec![json!(result), json!(LOG.take()), json!(p.chunks().len())];
        for v in [&p.a, &p.b] {
            let s = v.state();
            assert!(s.same_snapshot(v.view().state()));
            row.extend([
                json!(string(&s)),
                json!(s.selection().main().head()),
                json!(Arc::ptr_eq(&p.chunks(), &raw(&s))),
            ]);
        }
        check(&format!("field-order-{mode}"), &row);
        if action == "edit" {
            let status = || {
                [&p.a, &p.b].map(|v| {
                    let s = v.state();
                    let vp = v.view().viewport().interval().clone();
                    json!([
                        string(&s),
                        Arc::ptr_eq(&raw(&s), &p.chunks()),
                        vp.start,
                        vp.end
                    ])
                })
            };
            let before = status();
            let again = match dispatch(&p.a, 0..0, "x") {
                Ok(()) => "true",
                Err(EditError::InvalidRange) => "RangeError",
                other => panic!("{other:?}"),
            };
            check(
                &format!("field-continue-{mode}"),
                &[
                    json!(before),
                    json!(again),
                    json!(status()),
                    json!(p.chunks().len()),
                ],
            );
        }
    }
}

#[test]
fn filtered_paint_keeps_each_accepted_configuration_and_uses_a_for_defaults() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for skip in ["a", "b"] {
        let armed = Arc::new(AtomicBool::new(false));
        let pane = |side| {
            let enabled = armed.clone();
            let cfg = StateConfig::default().with_transaction_filter(move |s, tr| {
                Ok(TransactionFilterResult::Transaction(
                    if side == skip && enabled.load(Ordering::SeqCst) && !tr.effects.is_empty() {
                        TransactionPlan::new(ChangeSet::of(s.text().len(), [])?)
                    } else {
                        tr
                    },
                ))
            });
            fresh(side, cfg.into())
        };
        let p = cm::MergeView::from_panes(pane("a"), pane("b"), Default::default()).unwrap();
        let paint = || {
            [Side::A, Side::B].map(|side| {
                let plan = p.presentation().unwrap().pane_paint(side, 0..1).unwrap();
                [!plan.text.is_empty(), !plan.gutter.is_empty()]
            })
        };
        armed.store(true, Ordering::SeqCst);
        p.reconfigure(cm::Reconfigure {
            highlight: Some(false),
            gutter: Some(false),
            ..Default::default()
        })
        .unwrap();
        let first = paint();
        armed.store(false, Ordering::SeqCst);
        p.reconfigure(cm::Reconfigure {
            gutter: Some(true),
            ..Default::default()
        })
        .unwrap();
        check(
            &format!("filtered-paint-{skip}"),
            &[json!(first), json!(paint())],
        );
    }
}
