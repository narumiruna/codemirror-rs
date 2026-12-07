use codemirror_state::utf16::{
    CandidateFilterResult, ChangeSpec, EditorSelection, EditorState, Extension, StateConfig,
    TextInput, TransactionSpec,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_languages::language::lezer::SyntaxTree;

fn signature(tree: &SyntaxTree, coverage: usize) -> Value {
    let mut nodes = vec![tree.root()];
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
    json!([coverage, tree.root().range().end, count, h])
}
macro_rules! replay {
    ($lang:ident, $worker:ident, $syntax:ident, $handle:ident, $fixture:literal, $unit:literal, $tail:literal) => {
        mod $lang {
            use super::*;
            use codemirror_languages::{
                language::$lang::{$syntax, $worker},
                language_data::$handle,
            };
            fn sample(s: &EditorState) -> Value {
                let p = $syntax(s).unwrap().unwrap();
                signature(p.tree(), p.parsed_to())
            }
            #[test]
            fn timed_private_transactions() {
                let mut cases = 0;
                for line in include_str!($fixture).lines() {
                    let row: Value = serde_json::from_str(line).unwrap();
                    if row["lang"] != stringify!($lang) {
                        continue;
                    }
                    cases += 1;
                    let strict = row["strict"].as_bool().unwrap();
                    let mut unit: Vec<_> = $unit.encode_utf16().collect();
                    let pos = unit.iter().position(|u| *u == 63).unwrap();
                    if strict {
                        unit[pos..pos + 3].copy_from_slice(&[97, 98, 99]);
                    } else {
                        unit[pos] = 0xd800;
                    }
                    let mut units = unit.repeat(645);
                    units.extend($tail.encode_utf16());
                    let ms = row["ms"].as_u64().unwrap() as usize;
                    let tick = Arc::new(AtomicUsize::new(ms));
                    let clock = tick.clone();
                    let time = AtomicUsize::new(0);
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
                    let lang = $handle().configure(Some(strict), None);
                    let s = EditorState::new_with_extensions(
                        TextInput::Units(&units),
                        EditorSelection::single(0, 0),
                        Extension::group([
                            lang.timed_viewport_extension_utf16(move || {
                                time.fetch_add(clock.load(Ordering::Relaxed), Ordering::Relaxed)
                                    as u64
                                    + clock.load(Ordering::Relaxed) as u64
                            }),
                            hooks.into(),
                        ]),
                    )
                    .unwrap();
                    tick.store(0, Ordering::Relaxed);
                    let before = $syntax(&s).unwrap().unwrap();
                    assert_eq!(sample(&s), row["initial"], "{row}");
                    let target = if mode == "staged" { 6520 } else { units.len() };
                    let mut worker = $worker::default();
                    if mode == "handoff" {
                        let mut early = $worker::default();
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
                        $worker::default()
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
                        Arc::ptr_eq(&before, &$syntax(&early).unwrap().unwrap()),
                        row["beforeEdit"]["same"]
                    );
                    let edit = row["edit"].as_u64().unwrap() as usize;
                    tick.store(ms, Ordering::Relaxed);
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
                    assert_eq!(sample(&changed), row["changed"], "changed {row}");
                    let selected = s
                        .update_specs(&[], Some(EditorSelection::single(7, 7)))
                        .unwrap()
                        .state;
                    assert_eq!(sample(&selected), row["selected"], "selected {row}");
                    if let Some(ready) = ready {
                        assert!(Arc::ptr_eq(&ready, &$syntax(&selected).unwrap().unwrap()));
                    }
                    {
                        let plan = $worker::default().publication_plan(&s).unwrap().unwrap();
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
                    assert!(Arc::ptr_eq(&before, &$syntax(&s).unwrap().unwrap()));
                }
                assert_eq!(cases, 24);
            }
        }
    };
}
replay!(
    wast,
    WastUnitViewport,
    wast_syntax_utf16,
    wast_language,
    "fixtures/wast_xml_timed_private.jsonl",
    "(func $abc) ;;X?😀\n",
    "(func $Tail)"
);
replay!(
    xml,
    XmlUnitViewport,
    xml_syntax_utf16,
    xml_language,
    "fixtures/wast_xml_timed_private.jsonl",
    "<r a=\"X?😀\">n</r>\n",
    "<Tail/>"
);
replay!(
    rust,
    RustUnitViewport,
    rust_syntax_utf16,
    rust_language,
    "fixtures/rust_timed_private.jsonl",
    "fn f() { /*X?😀*/ }\n",
    "fn Tail() {}"
);
