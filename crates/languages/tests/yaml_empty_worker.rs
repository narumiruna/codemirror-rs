use codemirror_languages::{
    language::yaml::{
        YamlUnitClockScheduler, YamlUnitIdleClock, YamlUnitViewport,
        frontmatter_language::utf16::{FrontmatterWorkerLanguage, yaml_frontmatter_syntax_utf16},
        yaml_syntax_utf16,
    },
    language_data::yaml_language,
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[test]
fn zero_length_private_and_published_coverage_follow_the_pin() {
    for mixed in [false, true] {
        let now = AtomicU64::new(0);
        let clock = move || now.fetch_add(21, Relaxed);
        let ext = if mixed {
            FrontmatterWorkerLanguage::with_yaml(yaml_language().clone()).timed_extension(clock)
        } else {
            yaml_language().timed_viewport_extension_utf16(clock)
        };
        let state = EditorState::new_with_extensions(
            TextInput::Units(&[]),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let worker = YamlUnitClockScheduler::view_worker();
        let mut view = EditorView::new(state);
        view.set_focus(true).unwrap();
        for line in include_str!("fixtures/yaml_empty_worker.jsonl").lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            if row["mixed"] != mixed {
                continue;
            }
            match row["step"].as_str().unwrap() {
                "empty" => (),
                "insert" | "erase" => {
                    let from = view.state().text().len();
                    view.dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: 0..from,
                            insert: TextInput::Units(if from == 0 { &[120] } else { &[] }),
                        }])),
                        ..Default::default()
                    }])
                    .unwrap();
                }
                "wake" => {
                    if let Some(w) = worker.pending(&view).unwrap() {
                        worker
                            .run(
                                &mut view,
                                &w,
                                usize::MAX,
                                YamlUnitIdleClock {
                                    now_ms: &mut || 1000,
                                    time_remaining_ms: None,
                                    input_pending: None,
                                },
                            )
                            .unwrap();
                    }
                }
                _ => unreachable!(),
            }
            let state = view.state();
            let len = state.text().len();
            let (end, through, ready) = if mixed {
                (
                    yaml_frontmatter_syntax_utf16(state)
                        .unwrap()
                        .unwrap()
                        .wrapper
                        .root()
                        .range()
                        .end,
                    FrontmatterWorkerLanguage::ready_to(state).unwrap().unwrap(),
                    FrontmatterWorkerLanguage::available(state, len).unwrap(),
                )
            } else {
                let syntax = yaml_syntax_utf16(state).unwrap().unwrap();
                (
                    syntax.tree().root().range().end,
                    syntax.parsed_to(),
                    YamlUnitViewport::default().available(state, len).unwrap(),
                )
            };
            assert_eq!(
                json!([
                    end,
                    through,
                    ready,
                    worker.pending(&view).unwrap().is_some()
                ]),
                json!([row["end"], row["through"], row["ready"], row["pending"]]),
                "{row}"
            );
        }
    }
}
