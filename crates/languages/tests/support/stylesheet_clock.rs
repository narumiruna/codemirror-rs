// Replay the same package clock used by delay(130) in the pinned generators.
macro_rules! replay_style_clock {
    ($language:expr, $doc:expr, $split:expr, $tail:expr, $insert:expr, $support:expr,
     $scheduler:ty, $clock:ident, $check:expr) => {{
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let doc = $doc;
        let count = Arc::new(AtomicUsize::new(0));
        let ticks = count.clone();
        let ext = Extension::group([
            $language.timed_viewport_extension_utf16(move || {
                if ticks.fetch_add(1, SeqCst) >= 130 {
                    21
                } else {
                    0
                }
            }),
            $support,
        ]);
        let check = $check;
        let timed = state(&doc, $split, ext.clone());
        check("timeout", &timed);
        // A deadline depends on elapsed time and not the absolute clock value.
        let initial = state(&doc, $split, ext.clone());
        check("initial", &initial);
        let set = |start: &EditorState, from: usize, to: usize, insert: &str| {
            let text = start
                .to_text(&insert.encode_utf16().collect::<Vec<_>>())
                .unwrap();
            TransactionPlan::new(
                ChangeSet::of(start.text().len(), [Change::new(from..to, text)]).unwrap(),
            )
        };
        let head = set(&initial, $split, $split + 1, "x");
        let unexpired = head.clone().apply(&initial).unwrap().state;
        check("unexpired edit", &unexpired);
        let mut view = EditorView::new(initial);
        view.set_viewport(Viewport::new(&doc, 0..4200, std::iter::once(0..4200)).unwrap())
            .unwrap();
        // Transaction.time consumes the first pinned Date.now sample before
        // the language state field runs. The native field clock starts there.
        count.store(1, SeqCst);
        view.dispatch(&[head.as_spec()]).unwrap();
        check("edited", view.state());
        let worker = <$scheduler>::view_worker();
        for name in ["idle viewport", "idle EOF"] {
            let ticket = worker.pending(&view).unwrap().unwrap();
            let step = worker
                .run(
                    &mut view,
                    &ticket,
                    usize::MAX,
                    $clock {
                        now_ms: &mut || 4_000_000,
                        time_remaining_ms: Some(&mut || 100),
                        input_pending: None,
                    },
                )
                .unwrap()
                .unwrap();
            assert!(step.published, "{name}");
            check(name, view.state());
        }
        let full = syntax(view.state());
        let cold = state(view.state().text(), $split, ext);
        let mut cold_view = EditorView::new(cold);
        cold_view
            .set_viewport(Viewport::new(&doc, 0..doc.len(), std::iter::once(0..doc.len())).unwrap())
            .unwrap();
        for (name, v) in [("cold", &mut cold_view), ("warm", &mut view)] {
            let tail = set(v.state(), $tail, $tail + 4, $insert);
            count.store(1, SeqCst);
            v.dispatch(&[tail.as_spec()]).unwrap();
            check(name, v.state());
            if name == "warm" {
                assert!(
                    syntax(v.state())
                        .tree()
                        .raw()
                        .wast_objects()
                        .any(|n| n.term().is_none()
                            && full.tree().raw().wast_objects().any(|o| n.same_object(&o))),
                    "warm publication must retain a buffer"
                );
            }
        }
    }};
}
