use super::*;
use codemirror_view::view::utf16::{ViewException, exception_sink, update_listener};
use std::cell::Cell;

thread_local! {static NOTIFIED: Cell<bool> = const { Cell::new(false) };}

fn snapshot(p: &cm::MergeView) -> Value {
    json!([&p.a, &p.b].map(|v| {
        let s = v.state();
        json!([
            string(&s),
            s.selection().main().head(),
            Arc::ptr_eq(&raw(&s), &p.chunks())
        ])
    }))
}

fn pane(side: &'static str, target: &'static str, action: &'static str) -> cm::PaneConfig<'static> {
    let filter = StateConfig::default().with_transaction_filter(move |s, mut tr| {
        if tr.changes.is_empty() && !tr.effects.is_empty() {
            PAIR.with_borrow(|pair| -> Result<(), EditError> {
                let Some(p) = pair else { return Ok(()) };
                LOG.with_borrow_mut(|log| {
                    log.push(json!([
                        "filter",
                        side,
                        string(s),
                        snapshot(p),
                        p.chunks().len()
                    ]))
                });
                if action
                    == if side == target {
                        "fail-target"
                    } else {
                        "fail-peer"
                    }
                {
                    return Err(EditError::InvalidRange);
                }
                if action == "ordered" && side != target && NOTIFIED.get() {
                    tr.changes = edit(s.text(), 0..0, "!");
                }
                Ok(())
            })?;
        }
        Ok(TransactionFilterResult::Transaction(tr))
    });
    let listener = update_listener(move |u| {
        PAIR.with_borrow(|pair| {
            let Some(p) = pair else { return Ok(()) };
            LOG.with_borrow_mut(|log| {
                log.push(json!([
                    "update",
                    side,
                    u.transactions().len(),
                    snapshot(p),
                    p.chunks().len()
                ]))
            });
            if side != target || NOTIFIED.replace(true) {
                return Ok(());
            }
            let (edited, peer) = if target == "a" {
                (&p.a, &p.b)
            } else {
                (&p.b, &p.a)
            };
            match action {
                "select-self" => edited
                    .dispatch(&[TransactionSpec {
                        selection: Some(&EditorSelection::single(1, 1)),
                        ..Default::default()
                    }])
                    .unwrap(),
                "edit-peer" => dispatch(peer, 0..0, "?").unwrap(),
                "listener-error" => return Err(ViewException::new("listener failure")),
                _ => (),
            }
            Ok(())
        })
    });
    let sink = exception_sink(move |_| LOG.with_borrow_mut(|l| l.push(json!(["caught", side]))));
    fresh(side, Extension::group([filter.into(), listener, sink]))
}

#[test]
fn stock_dispatch_runs_filters_and_listeners_on_live_views_in_both_directions() {
    for target in ["a", "b"] {
        for action in [
            "ordered",
            "fail-target",
            "fail-peer",
            "select-self",
            "edit-peer",
            "listener-error",
        ] {
            let p = Rc::new(
                cm::MergeView::from_panes(
                    pane("a", target, action),
                    pane("b", target, action),
                    Default::default(),
                )
                .unwrap(),
            );
            PAIR.set(Some(p.clone()));
            LOG.take();
            NOTIFIED.set(false);
            let result = if target == "a" {
                dispatch(&p.a, 0..1, "B")
            } else {
                dispatch(&p.b, 0..1, "A")
            };
            PAIR.set(None);
            let result = match result {
                Ok(()) => "true",
                Err(EditError::InvalidRange) => "RangeError",
                other => panic!("{other:?}"),
            };
            check(
                &format!("dispatch-{target}-{action}"),
                &[
                    json!(result),
                    json!(LOG.take()),
                    snapshot(&p),
                    json!(p.chunks().len()),
                ],
            );
            for v in [&p.a, &p.b] {
                assert!(v.state().same_snapshot(v.view().state()));
            }
            // A partial publication is not a poisoned pair. A subsequent edit
            // uses the live documents and reestablishes a common chunk field.
            dispatch(&p.a, 0..0, "x").unwrap();
            assert!(p.presentation().is_ok());
        }
    }
}
