use codemirror_languages::language::{
    json::{
        JsonUnitClockScheduler, JsonUnitIdleClock, JsonUnitViewport, json_extension_utf16,
        json_lint_publication_utf16, json_parse_linter_utf16, json_syntax_utf16,
    },
    utf16::foldable,
};
use codemirror_languages::language_data::json_language;
use codemirror_lint::lint::{
    Severity,
    utf16::batch::{Diagnostic, diagnostic_count, for_each_diagnostic, set_diagnostics},
};
use codemirror_state::utf16::{
    Compartment, EditorSelection, EditorState, Extension, TextInput, TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};
use std::sync::Arc;

fn state(ext: Extension) -> EditorState {
    let text: Vec<_> = ("[\n".to_owned() + &" 0,\n".repeat(820) + "[\n\"")
        .encode_utf16()
        .chain([0xd800, 0xd83d, 0xde00])
        .chain("\"\n],\n?]".encode_utf16())
        .collect();
    EditorState::new_with_extensions(TextInput::Units(&text), EditorSelection::single(0, 0), ext)
        .unwrap()
}

#[test]
fn stock_factory_publishes_staged_services_on_an_independent_lint_transaction() {
    let row = include_str!("fixtures/json_timed_private.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|r| r["mode"] == "services")
        .unwrap();
    let slot = Compartment::new();
    let s = state(slot.of(json_extension_utf16()));
    let old = json_syntax_utf16(&s).unwrap().unwrap();
    assert!(!old.complete());
    assert!(json_lint_publication_utf16(&s).unwrap().is_none());
    // A fresh factory call has the same stock parser and clock identity.
    let s = s
        .prepare_transaction(&[TransactionSpec {
            effects: &[slot.reconfigure(json_extension_utf16())],
            ..Default::default()
        }])
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(&old, &json_syntax_utf16(&s).unwrap().unwrap()));
    let line = s.text().line(822).unwrap().range;
    let fold = |s| json!(foldable(s, line.clone()).map(|r| json!({"from":r.start,"to":r.end})));
    assert_eq!(fold(&s), row["before"]);
    let (_, ready) = JsonUnitViewport::default()
        .ensure(&s, s.text().len(), usize::MAX)
        .unwrap();
    assert_eq!(fold(&s), row["before"]);
    let raw = json_parse_linter_utf16(s.text()).unwrap().unwrap();
    assert!(raw.message.contains(&0xd800));
    let point = Arc::new(Diagnostic::point(
        raw.position,
        Severity::Error,
        raw.message,
    ));
    let next = set_diagnostics(&s, vec![point.clone()])
        .unwrap()
        .apply(&s)
        .unwrap()
        .state;
    assert!(Arc::ptr_eq(
        &ready.unwrap(),
        &json_syntax_utf16(&next).unwrap().unwrap()
    ));
    assert!(Arc::ptr_eq(&old, &json_syntax_utf16(&s).unwrap().unwrap()));
    assert_eq!(diagnostic_count(&s).unwrap(), 0);
    assert_eq!(fold(&next), row["after"]);
    let mut points = Vec::new();
    for_each_diagnostic(&next, |r, d| {
        assert!(Arc::ptr_eq(&d, &point));
        points.push(json!({"from":r.start,"to":r.end,"message":d.message}));
    })
    .unwrap();
    assert_eq!(json!(points), row["points"]);
}

#[test]
fn installed_worker_uses_current_context_on_delivery_and_only_queues_needed_work() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/json_timed_browser.jsonl")).unwrap();
    let slot = Compartment::new();
    use codemirror_languages::language::json::json_parse_lint_source_utf16;
    use codemirror_lint::lint::utf16::batch::providers::{LintConfig, force_linting, linter};
    use std::{
        task::{Context, Poll, Waker},
        time::Instant,
    };
    let mut view = EditorView::new(state(Extension::group([
        slot.of(json_extension_utf16()),
        linter(Some(json_parse_lint_source_utf16()), LintConfig::default()),
    ])));
    view.set_viewport(Viewport::new(view.state().text(), 0..64, []).unwrap())
        .unwrap();
    let host = JsonUnitClockScheduler::view_worker();
    let first = view.state().clone();
    let old = json_syntax_utf16(&first).unwrap().unwrap();
    assert_eq!(host.pending(&view).unwrap().is_some(), row["queued"]);
    let replace = |view: &mut EditorView, ext| {
        view.dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(ext)],
            ..Default::default()
        }])
        .unwrap();
    };
    replace(
        &mut view,
        json_language()
            .configure(None, Some("replacement"))
            .timed_viewport_extension_utf16(|| 0),
    );
    let replacement = view.state().clone();
    let prefix = json_syntax_utf16(&replacement).unwrap().unwrap();
    assert_eq!(!Arc::ptr_eq(&old, &prefix), row["separate"]);
    let ticket = host.pending(&view).unwrap().unwrap();
    let clock = JsonUnitIdleClock {
        now_ms: &mut || 100,
        input_pending: None,
        time_remaining_ms: None,
    };
    let step = host
        .run(&mut view, &ticket, usize::MAX, clock)
        .unwrap()
        .unwrap();
    assert_eq!(step.published, row["published"]);
    let full = json_syntax_utf16(view.state()).unwrap().unwrap();
    assert!(full.complete());
    assert_eq!(full.language().name(), "replacement");
    let r = foldable(view.state(), view.state().text().line(822).unwrap().range).unwrap();
    assert_eq!(json!({"from":r.start,"to":r.end}), row["fold"]);
    let (mut batch, mut jobs) = force_linting(&mut view).unwrap().unwrap();
    let Poll::Ready(result) = jobs[0]
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("JSON lint source must be ready")
    };
    let ds = batch
        .complete_for(view.state(), 0, result, Instant::now())
        .unwrap()
        .unwrap();
    view.dispatch(&[ds.as_spec()]).unwrap();
    let mut points = Vec::new();
    for_each_diagnostic(view.state(), |r, d| {
        points.push(json!([
            r.start,
            r.end,
            d.message.windows(3).any(|u| u == [0xd800, 0xd83d, 0xde00])
        ]))
    })
    .unwrap();
    assert_eq!(json!(points), row["diagnostics"]);
    assert!(host.pending(&view).unwrap().is_none());
    replace(&mut view, json_extension_utf16());
    let syntax = json_syntax_utf16(view.state()).unwrap().unwrap();
    assert_eq!(
        host.pending(&view).unwrap().is_some() == (syntax.parsed_to() < 64),
        row["wakeMatchesViewport"]
    );
    view.dispatch(&[TransactionSpec {
        selection: Some(&EditorSelection::single(3, 3)),
        ..Default::default()
    }])
    .unwrap();
    assert_eq!(
        host.pending(&view).unwrap().is_some(),
        row["selectionQueued"]
    );
    replace(&mut view, Extension::default());
    assert_eq!(
        host.pending(&view).unwrap().is_none()
            && json_syntax_utf16(view.state()).unwrap().is_none(),
        row["detached"]
    );
    assert_eq!(
        Arc::ptr_eq(&old, &json_syntax_utf16(&first).unwrap().unwrap())
            && Arc::ptr_eq(&prefix, &json_syntax_utf16(&replacement).unwrap().unwrap())
            && !prefix.complete()
            && !old.complete(),
        row["retained"]
    );
}

#[test]
fn a_detached_worker_cannot_wake_or_publish_into_a_new_stock_context() {
    let slot = Compartment::new();
    let mut view = EditorView::new(state(slot.of(json_extension_utf16())));
    let host = JsonUnitClockScheduler::view_worker();
    let ticket = host.pending(&view).unwrap().unwrap();
    let mut caller = JsonUnitViewport::default();
    caller
        .ensure(view.state(), view.state().text().len(), usize::MAX)
        .unwrap();
    let stale = caller.publication_plan(view.state()).unwrap().unwrap();
    for ext in [Extension::default(), json_extension_utf16()] {
        view.dispatch(&[TransactionSpec {
            effects: &[slot.reconfigure(ext)],
            ..Default::default()
        }])
        .unwrap();
        let clock = JsonUnitIdleClock {
            now_ms: &mut || panic!("stale wake read the clock"),
            input_pending: None,
            time_remaining_ms: None,
        };
        assert!(host.run(&mut view, &ticket, 1, clock).unwrap().is_none());
    }
    let old = json_syntax_utf16(view.state()).unwrap().unwrap();
    assert!(!old.complete());
    view.dispatch(&[stale.as_spec()]).unwrap();
    assert!(Arc::ptr_eq(
        &old,
        &json_syntax_utf16(view.state()).unwrap().unwrap()
    ));
    assert!(host.pending(&view).unwrap().is_some());
}
