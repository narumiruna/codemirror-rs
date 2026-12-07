use std::sync::Arc;

use codemirror_languages::{
    language::go::{GoUnitViewport, go_syntax_utf16},
    language_data::go_language,
};
use codemirror_state::utf16::{
    CandidateFilterResult, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig,
    TextInput, TransactionSpec,
};
use serde_json::{Value, json};

fn sample(s: &EditorState) -> Value {
    let tree = go_syntax_utf16(s).unwrap().unwrap();
    let mut nodes = vec![tree.tree().root()];
    let (mut count, mut h) = (0, 2166136261u32);
    while let Some(node) = nodes.pop() {
        count += 1;
        for w in [
            u32::from(node.term()),
            node.range().start as u32,
            node.range().end as u32,
        ] {
            h = (h ^ w).wrapping_mul(16777619);
        }
        nodes.extend(node.children().rev());
    }
    json!([tree.parsed_to(), tree.tree().root().range().end, count, h])
}

#[test]
fn independent_callers_share_private_go_work_until_a_state_adopts_it() {
    let source = "package main\n".to_string()
        + &"func f() { println(\"😀\") }\n".repeat(385)
        + "var Tail = 0\n";
    let units: Vec<_> = source.encode_utf16().collect();
    let stripped = StateConfig::default().with_candidate_filter(|candidate| {
        if candidate.plan().effects.is_empty() {
            return Ok(CandidateFilterResult::Keep);
        }
        let mut plan = candidate.plan().clone();
        plan.effects.clear();
        Ok(CandidateFilterResult::Replace(plan))
    });
    for row in include_str!("fixtures/go_private_publication.jsonl").lines() {
        let r: Value = serde_json::from_str(row).unwrap();
        let mode = r["mode"].as_str().unwrap();
        let lang = go_language().configure(Some(r["strict"].as_bool().unwrap()), None);
        let s = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            Extension::group([
                lang.timed_viewport_extension_utf16(|| 0),
                stripped.clone().into(),
            ]),
        )
        .unwrap();
        let before = go_syntax_utf16(&s).unwrap().unwrap();
        assert_eq!(sample(&s), r["initial"]);
        let target = if mode == "staged" { 6520 } else { units.len() };
        let first = r["first"].as_u64().unwrap() as usize;
        if first > 0 {
            assert!(
                GoUnitViewport::default()
                    .ensure(&s, target, first)
                    .unwrap()
                    .1
                    .is_none()
            );
        }
        let mut reader = GoUnitViewport::default();
        let budget = if matches!(mode, "pending" | "handoff") {
            r["rounds"].as_u64().unwrap() as usize
        } else {
            usize::MAX
        };
        let (_, ready) = reader.ensure(&s, target, budget).unwrap();
        assert_eq!(
            json!(
                GoUnitViewport::default()
                    .available(
                        &s,
                        if mode == "complete" {
                            units.len()
                        } else {
                            6520
                        }
                    )
                    .unwrap()
            ),
            r["available"]
        );
        let select = |at| {
            s.update_specs(&[], Some(EditorSelection::single(at, at)))
                .unwrap()
                .state
        };
        assert_eq!(sample(&select(3)), r["beforeEdit"]["tree"], "early {mode}");
        let at = r["edit"].as_u64().unwrap() as usize;
        let changed = s
            .update_specs(
                &[ChangeSpec {
                    range: at..at + 4,
                    insert: TextInput::Units(&[69, 110, 100]),
                }],
                None,
            )
            .unwrap()
            .state;
        assert_eq!(sample(&changed), r["changed"], "changed {mode}");
        let selected = select(7);
        assert_eq!(sample(&selected), r["selected"], "selected {mode}");
        if let Some(ready) = ready {
            assert!(Arc::ptr_eq(
                &ready,
                &go_syntax_utf16(&selected).unwrap().unwrap()
            ));
            let plan = reader.publication_plan(&s).unwrap().unwrap();
            let filtered = s
                .prepare_transaction(&[TransactionSpec {
                    effects: &plan.effects,
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
            assert_eq!(sample(&filtered), r["filtered"]);
        }
        assert!(Arc::ptr_eq(&before, &go_syntax_utf16(&s).unwrap().unwrap()));
    }
}
