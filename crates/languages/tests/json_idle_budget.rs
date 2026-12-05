use codemirror_languages::{
    language::json::{JsonUnitScheduler, JsonUnitViewport, json_syntax_utf16},
    language_data::json_language,
};
use codemirror_state::utf16::{EditorSelection, EditorState, TextInput};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn editor() -> EditorView {
    let units = "[0,1,2]".encode_utf16().collect::<Vec<_>>();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&units),
        EditorSelection::single(0, 0),
        json_language().viewport_extension_utf16(),
    )
    .unwrap();
    // Seed the same prefix as the interrupted stock initial parse without
    // interpreting the stock clock as a native round quota.
    let state = JsonUnitViewport::default()
        .force(&state, 1, 2)
        .unwrap()
        .unwrap()
        .state;
    let mut view = EditorView::new(state);
    let end = view.state().text().len();
    view.set_viewport(Viewport::new(view.state().text(), 0..end, []).unwrap())
        .unwrap();
    view
}

#[test]
fn pinned_idle_exhaustion_publishes_but_slice_or_input_yield_does_not() {
    let mut trace = include_str!("fixtures/json_idle_budget.jsonl").lines();
    for name in ["slice", "input", "chunk"] {
        let row: Value = serde_json::from_str(trace.next().unwrap()).unwrap();
        assert_eq!(row["name"], name);
        let exhausted = name == "chunk";
        // The two stop reasons that leave shared budget use the same native
        // path. Choose the quota to reach this witness's frontier, not to
        // model the stock duration or signal-check frequency.
        assert_eq!(row["frontier"], json!([3, null]));
        let mut view = editor();
        let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
        let wake = scheduler.idle_work().unwrap();
        let step = if exhausted {
            scheduler.run_idle_to_budget_end(&mut view, &wake, 3)
        } else {
            scheduler.run_idle(&mut view, &wake, 3)
        }
        .unwrap()
        .unwrap();
        let syntax = json_syntax_utf16(view.state()).unwrap().unwrap();
        assert_eq!(json!(step.target), row["target"]);
        assert_eq!(step.rounds, 3);
        assert_eq!(json!(usize::from(step.published)), row["publications"]);
        assert_eq!(json!(syntax.parsed_to()), row["after"][0]);
        assert_eq!(json!(syntax.tree().root().range().end), row["stateTree"]);
        assert!(!syntax.complete());
        assert_eq!(json!(scheduler.idle_work().is_some()), row["pending"]);

        // The host can deliver later work. Publication does not consume
        // the next ticket or let an earlier ticket run again.
        assert_eq!(scheduler.run_idle(&mut view, &wake, 16).unwrap(), None);
        let next = scheduler.idle_work().unwrap();
        let done = scheduler.run_idle(&mut view, &next, 16).unwrap().unwrap();
        assert!(done.published);
        assert!(json_syntax_utf16(view.state()).unwrap().unwrap().complete());
        assert!(scheduler.idle_work().is_none());
    }
}

#[test]
fn budget_end_does_not_stage_without_progress_beyond_published_coverage() {
    let mut view = editor();
    let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
    for rounds in [0, 1] {
        let wake = scheduler.idle_work().unwrap();
        let step = scheduler
            .run_idle_to_budget_end(&mut view, &wake, rounds)
            .unwrap()
            .unwrap();
        assert_eq!(step.rounds, rounds);
        assert!(!step.published);
        assert_eq!(
            json_syntax_utf16(view.state())
                .unwrap()
                .unwrap()
                .parsed_to(),
            1
        );
    }
    let wake = scheduler.idle_work().unwrap();
    let step = scheduler
        .run_idle_to_budget_end(&mut view, &wake, 2)
        .unwrap()
        .unwrap();
    assert_eq!(step.rounds, 2);
    assert!(step.published);
    assert_eq!(
        json_syntax_utf16(view.state())
            .unwrap()
            .unwrap()
            .parsed_to(),
        3
    );
}
