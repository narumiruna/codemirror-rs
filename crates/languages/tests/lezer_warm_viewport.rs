use std::{num::NonZeroUsize, ops::Range, sync::Arc};

use codemirror_languages::{
    language::lezer_grammar::{
        LezerUnitClockScheduler, LezerUnitIdleClock, LezerUnitSyntax, lezer_syntax_utf16,
    },
    language::{lezer::ParseError, lezer_grammar::LezerUnitViewport},
    language_data::{LezerLanguage, lezer_language},
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn summary(syntax: &LezerUnitSyntax) -> Value {
    let mut count = 0usize;
    let mut hash = 2166136261u32;
    let mut nodes = vec![(0, syntax.tree().root())];
    while let Some((depth, node)) = nodes.pop() {
        count += 1;
        let r = node.range();
        for n in [depth, usize::from(node.term()), r.start, r.end] {
            hash = (hash ^ n as u32).wrapping_mul(16777619);
        }
        nodes.extend(node.children().rev().map(|n| (depth + 1, n)));
    }
    json!([
        syntax.parsed_to(),
        syntax.tree().root().range().end,
        count,
        hash
    ])
}

fn syntax(view: &EditorView) -> Arc<LezerUnitSyntax> {
    lezer_syntax_utf16(view.state()).unwrap().unwrap()
}

fn replace(
    view: &mut EditorView,
    range: Range<usize>,
    text: &str,
) -> Result<(), codemirror_state::EditError> {
    let insert: Vec<_> = text.encode_utf16().collect();
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range,
            insert: TextInput::Units(&insert),
        }])),
        ..Default::default()
    }])?;
    Ok(())
}

fn edit(state: &EditorState, from: usize) -> EditorView {
    let mut branch = EditorView::new(state.clone());
    replace(&mut branch, from..from + 4, "LastRule").unwrap();
    branch
}

fn fixture() -> (Value, Vec<u16>) {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/lezer_warm_viewport.json")).unwrap();
    let doc = format!(
        "@top Main {{ Item }}\nOne {{ {}Item }}\n{}Tail {{ \"🦀\" }}",
        row["part"]
            .as_str()
            .unwrap()
            .repeat(row["repeats"].as_u64().unwrap() as usize),
        row["comment"].as_str().unwrap().repeat(44)
    );
    (row, doc.encode_utf16().collect())
}

fn editor(lang: &LezerLanguage, source: &[u16], quota: usize) -> EditorView {
    EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(source),
            EditorSelection::single(0, 0),
            lang.stock_viewport_extension_utf16(NonZeroUsize::new(quota).unwrap()),
        )
        .unwrap(),
    )
}

#[test]
fn visible_then_eof_handoff_and_edits_from_retained_publications() {
    let (row, source) = fixture();
    let lang = lezer_language();
    let quota = 128;
    let mut view = editor(lang, &source, quota);
    let worker = LezerUnitClockScheduler::view_worker();
    let initial = syntax(&view);
    assert_eq!(summary(&initial), row["initial"]);
    // This quota cannot reach even the viewport with a fresh job.
    assert!(
        lang.parse_job_utf16(source)
            .advance(3400, quota)
            .unwrap()
            .output
            .is_none()
    );
    let at = row["editAt"].as_u64().unwrap() as usize;
    assert_eq!(
        summary(&syntax(&edit(view.state(), at))),
        row["initialEdit"]
    );
    // The changed comment invalidates the saved frontier. Earlier physical
    // fragments are still available to a fresh parse.
    let in_comment = initial.parsed_to() + 1;
    assert!(in_comment < initial.tree().root().range().end);
    assert_eq!(
        summary(&syntax(&edit(view.state(), in_comment))),
        row["commentEdit"]
    );
    view.set_viewport(Viewport::new(view.state().text(), 0..3400, []).unwrap())
        .unwrap();
    for key in ["visible", "full"] {
        let ticket = worker.pending(&view).unwrap().unwrap();
        let step = worker
            .run(
                &mut view,
                &ticket,
                quota,
                LezerUnitIdleClock {
                    now_ms: &mut || 1000,
                    time_remaining_ms: None,
                    input_pending: None,
                },
            )
            .unwrap()
            .unwrap();
        assert!(step.published, "{key}: {step:?}");
        assert_eq!(summary(&syntax(&view)), row[key]);
        if key == "visible" {
            assert_eq!(
                summary(&syntax(&edit(view.state(), at))),
                row["visibleEdit"]
            );
        }
    }
    assert!(worker.pending(&view).unwrap().is_none());
    let full = view.state().clone();
    let before = syntax(&view);
    for from in [at, 5] {
        let branch = edit(&full, from);
        let edited = syntax(&branch);
        if from == at {
            assert!(edited.complete());
            assert_eq!(summary(&edited), row["edited"]);
            let body = |tree: &codemirror_syntax::SyntaxTree| {
                tree.wast_objects()
                    .position(|o| o.term() == Some(19) && o.range().len() > 2000)
                    .unwrap()
            };
            let before_objects: Vec<_> = before.tree().raw().wast_objects().collect();
            let after_objects: Vec<_> = edited.tree().raw().wast_objects().collect();
            let shared = before_objects[body(before.tree().raw())]
                .same_object(&after_objects[body(edited.tree().raw())]);
            assert_eq!(json!(shared), row["sharedBody"]);
            assert!(worker.pending(&branch).unwrap().is_none());
        } else {
            assert!(!edited.complete());
            assert!(edited.parsed_to() < initial.parsed_to());
            let complete = LezerUnitViewport::default()
                .force(branch.state(), branch.state().text().len(), 4096)
                .unwrap()
                .unwrap()
                .state;
            assert_eq!(
                summary(&lezer_syntax_utf16(&complete).unwrap().unwrap()),
                row["headEdit"]
            );
            assert!(worker.pending(&branch).unwrap().is_some());
        }
        assert_eq!(summary(&before), row["full"]);
    }
    assert_eq!(summary(&initial), row["initial"]);
}

#[test]
fn partial_edits_map_the_target_and_complete_strict_edits_reject_at_the_live_error() {
    let (row, source) = fixture();
    let mut shifted = editor(lezer_language(), &source, 4096);
    replace(&mut shifted, 0..0, row["shift"].as_str().unwrap()).unwrap();
    assert_eq!(summary(&syntax(&shifted)), row["shifted"]);

    let mut scrolled = editor(lezer_language(), &source, 128);
    let target = row["scrollEdit"][0].as_u64().unwrap() as usize;
    scrolled
        .set_viewport(Viewport::new(scrolled.state().text(), 0..target, []).unwrap())
        .unwrap();
    let tail = row["editAt"].as_u64().unwrap() as usize;
    replace(&mut scrolled, tail..tail + 4, "LastRule").unwrap();
    // The edit observes the reported geometry before the first worker wake.
    assert_eq!(summary(&syntax(&scrolled)), row["scrollEdit"]);

    let strict = lezer_language().configure(Some(true), None);
    let state = editor(&strict, &source, 128);
    let full = LezerUnitViewport::default()
        .force(state.state(), source.len(), 128)
        .unwrap()
        .unwrap()
        .state;
    let mut view = EditorView::new(full);
    let retained = syntax(&view);
    assert!(retained.complete());
    let at = row["strictError"].as_u64().unwrap() as usize;
    assert!(
        matches!(replace(&mut view, at..at, "!"), Err(codemirror_state::EditError::Configuration(
        codemirror_state::ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset, .. })
    )) if offset == at)
    );
    assert!(Arc::ptr_eq(&retained, &syntax(&view)));
}
