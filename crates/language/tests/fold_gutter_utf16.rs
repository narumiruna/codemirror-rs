use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_language::utf16::{
    FOLD_GUTTER_CLASS, FoldGutterConfig, FoldGutterMarker, FoldGutterProjection, FoldGutterState,
    FoldSyntax, fold_effect, fold_gutter, fold_gutter_projection,
    fold_gutter_projection_for_blocks, fold_service, fold_state, fold_syntax_provider,
    folded_ranges, plan_fold_gutter_click, unfold_effect,
};
use codemirror_state::{
    EditError,
    utf16::{
        ChangeSet, EditorSelection, EditorState, Extension, PhraseMap, READ_ONLY, StateConfig,
        Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn units(value: &Value) -> Vec<u16> {
    serde_json::from_value(value.clone()).unwrap()
}

fn range(value: &Value) -> Range<usize> {
    let [from, to]: [usize; 2] = serde_json::from_value(value.clone()).unwrap();
    from..to
}

fn kind(marker: &FoldGutterMarker) -> &'static str {
    match marker.state {
        FoldGutterState::Open => "open",
        FoldGutterState::Closed => "closed",
    }
}

fn rows(projection: &FoldGutterProjection) -> Value {
    let rows: Vec<_> = projection
        .rows
        .iter()
        .map(|row| {
            json!([
                row.line.start,
                kind(&row.marker),
                row.marker.text,
                row.marker.title
            ])
        })
        .collect();
    json!(rows)
}

#[test]
fn pinned_projection_and_targeted_clicks() {
    for line in include_str!("fixtures/fold_gutter_utf16.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let name = case["name"].as_str().unwrap();
        let doc: Vec<Vec<u16>> = serde_json::from_value(case["doc"].clone()).unwrap();
        let lines: Vec<_> = doc.iter().map(Vec::as_slice).collect();
        let doc = Text::from_lines(&lines).unwrap();
        let phrases: PhraseMap = case["phrases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| {
                (
                    pair[0].as_str().unwrap().encode_utf16().collect(),
                    units(&pair[1]),
                )
            })
            .collect();
        let mut config = FoldGutterConfig::default();
        if !case["text"].is_null() {
            config.open_text = units(&case["text"][0]);
            config.closed_text = units(&case["text"][1]);
        }
        if name == "formatter" {
            config.format_marker = Some(Arc::new(|_, kind| match kind {
                FoldGutterState::Open => vec![b'o' as u16, b'n' as u16, 0xd800],
                FoldGutterState::Closed => "off😀".encode_utf16().collect(),
            }));
        }
        let rules: Vec<_> = case["rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| (range(&rule[0]), range(&rule[1])))
            .collect();
        let queries = Arc::new(AtomicUsize::new(0));
        let selection: usize = serde_json::from_value(case["selection"].clone()).unwrap();
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(selection, selection),
            Extension::group([
                fold_gutter(config),
                READ_ONLY.of(true),
                StateConfig::default()
                    .with_phrases(Arc::new(phrases))
                    .into(),
                fold_service({
                    let queries = queries.clone();
                    move |_, line| {
                        queries.fetch_add(1, Ordering::Relaxed);
                        rules
                            .iter()
                            .find(|(input, _)| input == &line)
                            .map(|(_, output)| output.clone())
                    }
                }),
            ]),
        )
        .unwrap();
        assert!(state.context().field(fold_state()).unwrap().is_some());
        assert_eq!(FOLD_GUTTER_CLASS, case["class"]);
        let logical = |state: &EditorState| {
            fold_gutter_projection(state, 1..=doc.line_count())
                .unwrap()
                .unwrap()
        };
        let layout: Vec<_> = case["layout"]
            .as_array()
            .unwrap()
            .iter()
            .map(range)
            .collect();
        let before = logical(&state);
        assert_eq!(rows(&before), case["initial"]["logical"], "{name}");
        assert_eq!(
            json!([
                kind(&before.spacer),
                before.spacer.text,
                before.spacer.title
            ]),
            case["spacer"],
            "{name}"
        );
        let supplied = |state: &EditorState| {
            fold_gutter_projection_for_blocks(state, &layout)
                .unwrap()
                .unwrap()
        };
        let blocks = supplied(&state);
        assert_eq!(rows(&blocks), case["initial"]["layout"], "{name}");
        assert_eq!(blocks.spacer, before.spacer);

        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let seed = step["seed"].as_array().unwrap();
            if !seed.is_empty() {
                let mut plan = TransactionPlan::new(ChangeSet::of(doc.len(), []).unwrap());
                plan.effects = seed
                    .iter()
                    .map(|value| fold_effect().of(range(value)))
                    .collect();
                state = plan.apply(&state).unwrap().state;
            }
            queries.store(0, Ordering::Relaxed);
            let plan = plan_fold_gutter_click(&state, range(&step["target"])).unwrap();
            assert_eq!(json!(plan.is_some()), step["handled"], "{name} step {i}");
            assert_eq!(
                json!(queries.load(Ordering::Relaxed)),
                step["clickQueries"],
                "{name} step {i}"
            );
            let mut effects = Vec::new();
            if let Some(plan) = plan {
                assert!(!plan.doc_changed() && plan.selection.is_none() && !plan.scroll_into_view);
                assert!(plan.annotations.is_empty());
                for effect in &plan.effects {
                    if let Some(range) = effect.get(fold_effect()) {
                        effects.push(json!(["fold", range.start, range.end]));
                    } else if let Some(range) = effect.get(unfold_effect()) {
                        effects.push(json!(["unfold", range.start, range.end]));
                    } else {
                        panic!("Unexpected effect: {effect:?}");
                    }
                }
                state = plan.apply(&state).unwrap().state;
            }
            assert_eq!(json!(effects), step["effects"], "{name} step {i}");
            let mut folds: Vec<_> = folded_ranges(&state)
                .iter(0)
                .map(|fold| [fold.from, fold.to])
                .collect();
            folds.sort_unstable();
            assert_eq!(json!(folds), step["folds"], "{name} step {i}");
            assert_eq!(rows(&logical(&state)), step["logical"], "{name} step {i}");
            assert_eq!(rows(&supplied(&state)), step["layout"], "{name} step {i}");
            assert_eq!(state.text(), &doc);
            assert_eq!(state.selection().main().head(), selection);
        }
    }
}

#[test]
fn disabled_and_bad_requests_do_not_call_sources() {
    let forbid = fold_service(|_, _| panic!("unexpected fold query"));
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        forbid.clone(),
    )
    .unwrap();
    assert!(fold_gutter_projection(&state, 1..=1).unwrap().is_none());
    assert!(
        fold_gutter_projection_for_blocks(&state, &[0..1, 2..2])
            .unwrap()
            .is_none()
    );
    assert!(plan_fold_gutter_click(&state, 0..1).unwrap().is_none());

    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd800]),
        EditorSelection::single(0, 0),
        Extension::group([forbid, fold_gutter(FoldGutterConfig::default())]),
    )
    .unwrap();
    assert_eq!(
        fold_gutter_projection(&state, 0..=1),
        Err(EditError::InvalidRange)
    );
    assert_eq!(
        fold_gutter_projection(&state, 1..=2),
        Err(EditError::InvalidRange)
    );
    assert_eq!(
        fold_gutter_projection_for_blocks(&state, &[0..1, 2..2]),
        Err(EditError::InvalidRange)
    );
    assert!(matches!(
        plan_fold_gutter_click(&state, 1..2),
        Err(EditError::InvalidRange)
    ));
    let empty = 2;
    let logical = fold_gutter_projection(&state, empty..=1).unwrap().unwrap();
    let layout = fold_gutter_projection_for_blocks(&state, &[])
        .unwrap()
        .unwrap();
    assert_eq!(logical, layout);
    assert!(logical.rows.is_empty());
    assert_eq!(
        logical.spacer.title,
        Some("Unfold line".encode_utf16().collect())
    );
}

#[test]
fn syntax_fallback_is_used_when_services_defer() {
    struct Syntax;
    impl FoldSyntax for Syntax {
        fn foldable(&self, _: &EditorState, line: Range<usize>) -> Option<Range<usize>> {
            (line == (0..2)).then_some(1..2)
        }
    }
    let state = EditorState::new_with_extensions(
        TextInput::Units(&[0xd83d, 0xde00]),
        EditorSelection::single(0, 0),
        Extension::group([
            fold_gutter(FoldGutterConfig::default()),
            fold_service(|_, _| None),
            fold_syntax_provider(|_| Some(Arc::new(Syntax))),
        ]),
    )
    .unwrap();
    let projection = fold_gutter_projection(&state, 1..=1).unwrap().unwrap();
    assert_eq!(projection.rows[0].line, 0..2);
    assert_eq!(projection.rows[0].marker.state, FoldGutterState::Open);
    let plan = plan_fold_gutter_click(&state, 0..2).unwrap().unwrap();
    assert_eq!(plan.effects[0].get(fold_effect()), Some(&(1..2)));
}
