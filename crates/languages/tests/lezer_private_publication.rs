use codemirror_languages::{
    language::lezer_grammar::{LezerUnitViewport, lezer_syntax_utf16},
    language_data::lezer_language,
};
use codemirror_state::utf16::{
    CandidateFilterResult, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig,
    TextInput, TransactionSpec,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn sample(s: &EditorState) -> Value {
    let p = lezer_syntax_utf16(s).unwrap().unwrap();
    let mut nodes = vec![p.tree().root()];
    let mut h = 2166136261u32;
    let mut count = 0;
    while let Some(n) = nodes.pop() {
        count += 1;
        for x in [
            u32::from(n.term()),
            n.range().start as u32,
            n.range().end as u32,
        ] {
            h = (h ^ x).wrapping_mul(16777619);
        }
        nodes.extend(n.children().rev());
    }
    json!([p.parsed_to(), p.tree().root().range().end, count, h])
}
#[test]
fn selection_filter_and_edit_use_private_work_but_never_replace_the_old_states_tree() {
    let source =
        "@top Main { Rule }\n".to_string() + &"Rule { @digit+ }\n".repeat(645) + "Tail { \"x\" }";
    let units: Vec<_> = source.encode_utf16().collect();
    for line in include_str!("fixtures/lezer_private_publication.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let strict = row["strict"].as_bool().unwrap();
        let mode = row["mode"].as_str().unwrap();
        let stripped = Arc::new(AtomicUsize::new(0));
        let hooks = StateConfig::default().with_candidate_filter({
            let calls = stripped.clone();
            move |tr| {
                if tr.plan().effects.is_empty() {
                    return Ok(CandidateFilterResult::Keep);
                }
                calls.fetch_add(1, Ordering::Relaxed);
                let mut plan = tr.plan().clone();
                plan.effects.clear();
                Ok(CandidateFilterResult::Replace(plan))
            }
        });
        let lang = lezer_language().configure(Some(strict), None);
        let s = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            Extension::group([lang.timed_viewport_extension_utf16(|| 0), hooks.into()]),
        )
        .unwrap();
        let before = lezer_syntax_utf16(&s).unwrap().unwrap();
        assert_eq!(sample(&s), row["initial"]);
        let target = if mode == "staged" { 6520 } else { units.len() };
        let mut worker = LezerUnitViewport::default();
        if mode == "handoff" {
            let mut early = LezerUnitViewport::default();
            let (_, stage) = early
                .ensure(&s, target, row["first"].as_u64().unwrap() as usize)
                .unwrap();
            assert!(stage.is_none());
        }
        let budget = if matches!(mode, "pending" | "handoff") {
            row["rounds"].as_u64().unwrap() as usize
        } else {
            usize::MAX
        };
        let (_, ready) = worker.ensure(&s, target, budget).unwrap();
        assert_eq!(
            LezerUnitViewport::default()
                .available(
                    &s,
                    if mode == "complete" {
                        units.len()
                    } else {
                        6520
                    }
                )
                .unwrap(),
            row["available"]
        );
        let early = s
            .update_specs(&[], Some(EditorSelection::single(3, 3)))
            .unwrap()
            .state;
        assert_eq!(
            sample(&early),
            row["beforeEdit"]["tree"],
            "selection before edit: {mode}"
        );
        assert_eq!(
            Arc::ptr_eq(&before, &lezer_syntax_utf16(&early).unwrap().unwrap()),
            row["beforeEdit"]["same"]
        );
        let edit = row["edit"].as_u64().unwrap() as usize;
        let changed = s
            .update_specs(
                &[ChangeSpec {
                    range: edit..edit + 4,
                    insert: TextInput::Units(&[69, 110, 100]),
                }],
                None,
            )
            .unwrap()
            .state;
        assert_eq!(sample(&changed), row["changed"], "changed {mode}");
        let selected = s
            .update_specs(&[], Some(EditorSelection::single(7, 7)))
            .unwrap()
            .state;
        assert_eq!(sample(&selected), row["selected"], "selected {mode}");
        if let Some(ready) = ready {
            assert!(Arc::ptr_eq(
                &ready,
                &lezer_syntax_utf16(&selected).unwrap().unwrap()
            ));
            let plan = worker.publication_plan(&s).unwrap().unwrap();
            let filtered = s
                .prepare_transaction(&[TransactionSpec {
                    effects: &plan.effects,
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
            assert_eq!(stripped.load(Ordering::Relaxed), 1);
            assert_eq!(sample(&filtered), row["filtered"]);
        }
        assert!(Arc::ptr_eq(
            &before,
            &lezer_syntax_utf16(&s).unwrap().unwrap()
        ));
    }
}
