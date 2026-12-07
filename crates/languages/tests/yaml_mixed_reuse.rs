use codemirror_languages::{
    language::{
        lezer::SyntaxTree,
        yaml::{
            YamlUnitClockScheduler, YamlUnitIdleClock,
            frontmatter_language::utf16::{
                FrontmatterWorkerLanguage, YamlUnitFrontmatter, YamlUnitFrontmatterLanguage,
                yaml_frontmatter_syntax_utf16,
            },
        },
    },
    language_data::yaml_language,
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::sync::Arc;

fn sharing(new: &SyntaxTree, old: &SyntaxTree) -> Value {
    let donors = old.raw().wast_objects().collect::<Vec<_>>();
    let objects = new
        .raw()
        .wast_objects()
        .filter(|n| n.term().is_some())
        .collect::<Vec<_>>();
    json!([
        std::ptr::eq(new, old),
        objects
            .iter()
            .filter(|x| donors.iter().any(|y| x.same_object(y)))
            .count(),
        objects.len()
    ])
}

fn snapshots(timed: bool, at: usize) -> (Arc<YamlUnitFrontmatter>, Arc<YamlUnitFrontmatter>) {
    let doc = "---\nname: stock\n---\n".to_string() + &vec!["--- [value, value]"; 800].join("\n");
    let ext = if timed {
        FrontmatterWorkerLanguage::with_yaml(yaml_language().clone()).timed_extension(|| 0)
    } else {
        YamlUnitFrontmatterLanguage::with_yaml(yaml_language().clone()).extension()
    };
    let source = doc.encode_utf16().collect::<Vec<_>>();
    let initial = EditorState::new_with_extensions(
        TextInput::Units(&source),
        EditorSelection::single(0, 0),
        ext,
    )
    .unwrap();
    let mut view = EditorView::new(initial);
    let worker = YamlUnitClockScheduler::view_worker();
    let finish = |view: &mut EditorView| {
        if timed && let Some(w) = worker.pending(view).unwrap() {
            worker
                .run(
                    view,
                    &w,
                    usize::MAX,
                    YamlUnitIdleClock {
                        now_ms: &mut || 0,
                        time_remaining_ms: None,
                        input_pending: None,
                    },
                )
                .unwrap();
        }
        yaml_frontmatter_syntax_utf16(view.state())
            .unwrap()
            .unwrap()
    };
    let old = finish(&mut view);
    view.dispatch(&[TransactionSpec {
        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
            range: at..at + 1,
            insert: TextInput::Units(&[88]),
        }])),
        ..Default::default()
    }])
    .unwrap();
    (old, finish(&mut view))
}

fn cases() -> impl Iterator<Item = (usize, Value)> {
    include_str!("fixtures/yaml_mixed_reuse.jsonl")
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            (row["at"].as_u64().unwrap() as usize, row["sharing"].clone())
        })
}

#[test]
fn mapped_body_trees_retain_the_pinned_donor_objects() {
    for (at, expected) in cases() {
        for timed in [false, true] {
            let (old, new) = snapshots(timed, at);
            assert_eq!(
                sharing(
                    &new.body.as_ref().unwrap().tree,
                    &old.body.as_ref().unwrap().tree
                ),
                expected[2],
                "timed={timed}, edit={at}"
            );
            if !timed {
                assert_eq!(
                    Arc::ptr_eq(
                        &new.header.as_ref().unwrap().tree,
                        &old.header.as_ref().unwrap().tree
                    ),
                    expected[1][0]
                );
            }
        }
    }
}

// The pin splits outer TreeBuffers to put mounted trees on individual holders.
// The current lossless wrapper stores mounts separately. Keep the graduation
// check reproducible without declaring the measured differences equivalent.
#[test]
#[ignore = "outer TreeBuffer split and retained mixed header custody are not yet equivalent"]
fn mixed_outer_and_header_keep_the_pinned_physical_layout() {
    for (at, expected) in cases() {
        let (old, new) = snapshots(true, at);
        assert_eq!(
            sharing(&new.wrapper, &old.wrapper),
            expected[0],
            "outer edit={at}"
        );
        assert_eq!(
            sharing(
                &new.header.as_ref().unwrap().tree,
                &old.header.as_ref().unwrap().tree
            ),
            expected[1],
            "header edit={at}"
        );
    }
}
