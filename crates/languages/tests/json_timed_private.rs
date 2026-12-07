use codemirror_languages::{
    language::json::{JsonUnitSyntax, JsonUnitViewport, JsonUnitViewportError, json_syntax_utf16},
    language_data::json_language,
};
use codemirror_state::{
    ConfigurationError, EditError, SyntaxError,
    utf16::{
        CandidateFilterResult, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig,
        TextInput, TransactionSpec,
    },
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
};

fn rows() -> impl Iterator<Item = Value> {
    include_str!("fixtures/json_timed_private.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}
fn document() -> Vec<u16> {
    let unit: Vec<_> = "{\"x\":\""
        .encode_utf16()
        .chain([0xd800, 0xd83d, 0xde00])
        .chain("\"},\n".encode_utf16())
        .collect();
    [vec![91], unit.repeat(350), "null]".encode_utf16().collect()].concat()
}
fn create(units: &[u16], ext: Extension) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(TextInput::Units(units), EditorSelection::single(0, 0), ext)
}
fn syntax(state: &EditorState) -> Arc<JsonUnitSyntax> {
    json_syntax_utf16(state).unwrap().unwrap()
}
fn sample(s: &JsonUnitSyntax) -> Value {
    let mut count = 0;
    let mut hash = 2166136261_u32;
    let mut nodes = vec![s.tree().root()];
    while let Some(n) = nodes.pop() {
        count += 1;
        for v in [usize::from(n.term()), n.range().start, n.range().end] {
            hash = (hash ^ v as u32).wrapping_mul(16777619);
        }
        nodes.extend(n.children().rev());
    }
    json!([s.parsed_to(), s.tree().root().range().end, count, hash])
}
fn timed(ms: u64, strict: bool) -> (Extension, Arc<AtomicU64>) {
    let tick = Arc::new(AtomicU64::new(ms));
    let step = tick.clone();
    let time = AtomicU64::new(0);
    let ext = json_language()
        .configure(Some(strict), None)
        .timed_viewport_extension_utf16(move || {
            let n = step.load(Relaxed);
            time.fetch_add(n, Relaxed) + n
        });
    (ext, tick)
}

#[test]
fn distinct_callers_and_transactions_share_only_the_private_context() {
    let units = document();
    for row in
        rows().filter(|r| matches!(r["mode"].as_str(), Some("pending" | "staged" | "complete")))
    {
        let ms = row["ms"].as_u64().unwrap();
        let (ext, tick) = timed(ms, false);
        let stripped = Arc::new(AtomicUsize::new(0));
        let calls = stripped.clone();
        let hook = StateConfig::default().with_candidate_filter(move |tr| {
            if tr.plan().effects.is_empty() {
                return Ok(CandidateFilterResult::Keep);
            }
            calls.fetch_add(1, Relaxed);
            let mut plan = tr.plan().clone();
            plan.effects.clear();
            Ok(CandidateFilterResult::Replace(plan))
        });
        let s = create(&units, Extension::group([ext, hook.into()])).unwrap();
        let old = syntax(&s);
        assert_eq!(sample(&old), row["initial"], "{row}");
        tick.store(0, Relaxed);
        let target = if row["mode"] == "staged" {
            3801
        } else {
            units.len()
        };
        let first = row["first"].as_u64().unwrap() as usize;
        assert!(
            JsonUnitViewport::default()
                .ensure(&s, target, first)
                .unwrap()
                .1
                .is_none()
        );
        let second = row["second"].as_u64().unwrap() as usize;
        let (used, ready) = JsonUnitViewport::default()
            .ensure(&s, target, second)
            .unwrap();
        assert_eq!(used, second, "{row}");
        assert_eq!(
            json!(ready.as_ref().map(|s| sample(s))),
            row["ready"],
            "{row}"
        );
        assert_eq!(
            JsonUnitViewport::default().available(&s, target).unwrap(),
            ready.is_some()
        );
        let select = |n| {
            s.update_specs(&[], Some(EditorSelection::single(n, n)))
                .unwrap()
                .state
        };
        let before = syntax(&select(2));
        assert_eq!(sample(&before), row["before"]);
        assert_eq!(Arc::ptr_eq(&old, &before), row["beforeSame"]);
        tick.store(ms, Relaxed);
        let changed = s
            .update_specs(
                &[ChangeSpec {
                    range: units.len() - 5..units.len() - 1,
                    insert: TextInput::Units(&[51, 51]),
                }],
                None,
            )
            .unwrap()
            .state;
        assert_eq!(sample(&syntax(&changed)), row["changed"], "{row}");
        let selected = syntax(&select(3));
        assert_eq!(sample(&selected), row["selected"]);
        if let Some(ready) = ready {
            assert!(Arc::ptr_eq(&ready, &selected));
        }
        let plan = JsonUnitViewport::default()
            .publication_plan(&s)
            .unwrap()
            .unwrap();
        let filtered = s
            .prepare_transaction(&[TransactionSpec {
                effects: &plan.effects,
                ..Default::default()
            }])
            .unwrap()
            .apply()
            .unwrap()
            .state;
        assert_eq!(stripped.load(Relaxed), 1);
        assert_eq!(sample(&syntax(&filtered)), row["filtered"]);
        assert!(Arc::ptr_eq(&old, &syntax(&s)));
    }
}

#[test]
fn explicit_budget_end_flushes_the_shared_job_at_the_pinned_frontier() {
    use codemirror_languages::language::json::JsonUnitScheduler;
    use codemirror_view::view::utf16::EditorView;
    let row: Value = serde_json::from_str(
        include_str!("fixtures/json_idle_clock.jsonl")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(row["name"], "initial-exhaustion");
    let doc = "[0,1,2,3,4,5,6,7,8,9]".encode_utf16().collect::<Vec<_>>();
    let mut view = EditorView::new(create(&doc, timed(21, false).0).unwrap());
    let before = view.state().clone();
    let old = syntax(&before);
    assert!(
        JsonUnitViewport::default()
            .ensure(&before, doc.len(), 1)
            .unwrap()
            .1
            .is_none()
    );
    let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
    let ticket = scheduler.idle_work().unwrap();
    let step = scheduler
        .run_idle_to_budget_end(
            &mut view,
            &ticket,
            row["rounds"].as_u64().unwrap() as usize - 1,
        )
        .unwrap()
        .unwrap();
    assert!(step.published);
    let after = syntax(view.state());
    assert_eq!(after.parsed_to(), row["coverage"]);
    assert_eq!(after.tree().root().range().end, row["treeEnd"]);
    assert!(Arc::ptr_eq(&old, &syntax(&before)));
}

#[test]
fn completed_worker_schedules_after_replacement_only_for_an_uncovered_viewport() {
    use codemirror_languages::language::json::{JsonUnitClockScheduler, JsonUnitIdleClock};
    use codemirror_state::utf16::Compartment;
    use codemirror_view::view::utf16::{EditorView, Viewport};
    for row in rows().filter(|r| r["mode"] == "replace") {
        let slot = Compartment::new();
        let mut view = EditorView::new(create(&document(), slot.of(timed(0, false).0)).unwrap());
        let end = row["end"].as_u64().unwrap() as usize;
        view.set_viewport(Viewport::new(view.state().text(), 0..end, []).unwrap())
            .unwrap();
        let host = JsonUnitClockScheduler::view_worker();
        for _ in 0..3 {
            let Some(ticket) = host.pending(&view).unwrap() else {
                break;
            };
            host.run(
                &mut view,
                &ticket,
                usize::MAX,
                JsonUnitIdleClock {
                    now_ms: &mut || 0,
                    time_remaining_ms: None,
                    input_pending: None,
                },
            )
            .unwrap();
        }
        assert!(syntax(view.state()).complete());
        assert!(host.pending(&view).unwrap().is_none());
        view.dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(timed(0, false).0)],
            ..Default::default()
        }])
        .unwrap();
        assert_eq!(syntax(view.state()).parsed_to(), row["coverage"]);
        assert_eq!(host.pending(&view).unwrap().is_some(), row["queued"]);
        view.dispatch(&[TransactionSpec {
            selection: Some(&EditorSelection::single(3, 3)),
            ..Default::default()
        }])
        .unwrap();
        assert_eq!(
            host.pending(&view).unwrap().is_some(),
            row["selectionQueued"]
        );
    }
}

#[test]
fn raising_the_target_cannot_raise_a_live_stop_at() {
    let row = rows().find(|r| r["mode"] == "raise").unwrap();
    let (ext, _) = timed(21, false);
    let doc = document();
    let s = create(&doc, ext).unwrap();
    assert!(
        JsonUnitViewport::default()
            .ensure(&s, 60, 1)
            .unwrap()
            .1
            .is_none()
    );
    let (_, ready) = JsonUnitViewport::default()
        .ensure(&s, 120, usize::MAX)
        .unwrap();
    assert_eq!(sample(&ready.unwrap()), row["ready"]);
    assert_eq!(
        JsonUnitViewport::default()
            .available(&s, doc.len())
            .unwrap(),
        row["eof"]
    );
}

#[test]
fn strict_failure_in_take_tree_rejects_the_edit_and_retains_the_fault() {
    let row = rows().find(|r| r["mode"] == "strict-flush").unwrap();
    let (ext, _) = timed(21, true);
    let doc = "[\"abc\",!]".encode_utf16().collect::<Vec<_>>();
    let s = create(&doc, ext).unwrap();
    let old = syntax(&s);
    assert!(
        JsonUnitViewport::default()
            .ensure(&s, doc.len(), row["first"].as_u64().unwrap() as usize)
            .unwrap()
            .1
            .is_none()
    );
    let repair = || {
        strict_result(
            s.update_specs(
                &[ChangeSpec {
                    range: 7..8,
                    insert: TextInput::Units(&[48]),
                }],
                None,
            )
            .map(|tr| tr.state),
        )
    };
    assert_eq!(repair(), row["flush"]);
    let retry = JsonUnitViewport::default().ensure(&s, doc.len(), usize::MAX);
    assert!(
        matches!(retry, Err(JsonUnitViewportError::Parse(SyntaxError::UnexpectedToken {offset, ..})) if json!({"error":offset}) == row["retry"])
    );
    assert_eq!(repair(), row["again"]);
    assert!(Arc::ptr_eq(&old, &syntax(&s)));
}

fn strict_result(state: Result<EditorState, EditError>) -> Value {
    match state {
        Ok(s) => json!({"ok": sample(&syntax(&s))}),
        Err(EditError::Configuration(ConfigurationError::StrictSyntax(
            SyntaxError::UnexpectedToken { offset, .. },
        ))) => json!({"error": offset}),
        Err(e) => panic!("{e:?}"),
    }
}

#[test]
fn strict_deadline_restart_and_failed_edit_keep_the_published_state() {
    for row in rows().filter(|r| r["mode"] == "strict") {
        let (ext, _) = timed(row["ms"].as_u64().unwrap(), true);
        let make = |doc: &str| create(&doc.encode_utf16().collect::<Vec<_>>(), ext.clone());
        for (key, doc) in [
            ("closed", "[0,1,2]".to_string()),
            ("crossed", format!("\"{}\"", "x".repeat(3500))),
            ("invalid", "[\"😀\",!]".to_string()),
        ] {
            assert_eq!(strict_result(make(&doc)), row[key], "{key}: {row}");
        }
        let doc = format!("0{}", " ".repeat(3400));
        let s = make(&doc).unwrap();
        let old = syntax(&s);
        let edit = s.update_specs(
            &[ChangeSpec {
                range: 1..1,
                insert: TextInput::Units(&[33]),
            }],
            None,
        );
        assert_eq!(strict_result(edit.map(|tr| tr.state)), row["edit"]);
        assert!(Arc::ptr_eq(&old, &syntax(&s)));
        assert_eq!(sample(&old), row["retained"]);
        let bad = make(&(doc + "!")).unwrap();
        let before = syntax(&bad);
        for key in ["restart", "retry"] {
            let result = JsonUnitViewport::default().ensure(&bad, bad.text().len(), usize::MAX);
            assert!(
                matches!(result, Err(JsonUnitViewportError::Parse(SyntaxError::UnexpectedToken {offset, ..})) if json!({"error":offset}) == row[key])
            );
        }
        let len = bad.text().len();
        let repair = bad.update_specs(
            &[ChangeSpec {
                range: len - 1..len,
                insert: TextInput::Units(&[]),
            }],
            None,
        );
        assert_eq!(strict_result(repair.map(|tr| tr.state)), row["repair"]);
        assert!(Arc::ptr_eq(&before, &syntax(&bad)));
    }
}
