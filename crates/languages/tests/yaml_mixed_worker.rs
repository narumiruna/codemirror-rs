use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::{
    language::{
        BidiIsolateOptions,
        lezer::{SyntaxNode, unit_bidi_isolate_marks},
        utf16::{IndentContext, foldable, get_indentation},
        yaml::{
            YamlUnitClockScheduler, YamlUnitIdleClock,
            frontmatter_language::utf16::{
                FrontmatterWorkerLanguage, YamlUnitFrontmatter, yaml_frontmatter_syntax_utf16,
            },
            yaml_syntax_utf16,
        },
    },
    language_data::yaml_language,
};
use codemirror_state::{
    Assoc,
    utf16::{
        CandidateFilterResult, ChangeSpec, Compartment, EditorSelection, EditorState, Extension,
        StateConfig, TextInput, TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
};

fn signature(node: SyntaxNode<'_>, wrapper: Option<&YamlUnitFrontmatter>) -> Value {
    let mut hash = 2166136261u32;
    let mut count = 0;
    let mut stack = vec![(0, node)];
    while let Some((depth, mut n)) = stack.pop() {
        if let Some(m) = wrapper.and_then(|w| {
            w.direct_mounts()
                .find_map(|(name, m)| (name == n.name() && m.range == n.range()).then_some(m))
        }) {
            n = m.tree.root_at(m.range.start).unwrap();
        }
        for v in [depth, usize::from(n.term()), n.range().start, n.range().end] {
            hash = (hash ^ v as u32).wrapping_mul(16777619);
        }
        count += 1;
        stack.extend(n.children().rev().map(|n| (depth + 1, n)));
    }
    json!([count, hash])
}
#[test]
fn stock_mixed_worker_publishes_both_mounts_together() {
    for header in [false, true] {
        let doc = (if header { "---\nx: [1, 2]\n---\n" } else { "" }).to_string()
            + &vec!["--- [?, value]"; 680].join("\n");
        let source = doc
            .encode_utf16()
            .map(|u| if u == 63 { 0xd801 } else { u })
            .collect::<Vec<_>>();
        let config = FrontmatterWorkerLanguage::with_yaml(yaml_language().clone());
        let slot = Compartment::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let time = Arc::new(AtomicU64::new(0));
        let tick = Arc::new(AtomicU64::new(21));
        let clock = {
            let time = time.clone();
            let tick = tick.clone();
            move || time.fetch_add(tick.load(Relaxed), Relaxed)
        };
        let mixed = config.timed_extension(clock.clone());
        let count = calls.clone();
        let hooks = StateConfig::default().with_candidate_filter(move |c| {
            if !c.plan().effects.is_empty() {
                count.fetch_add(1, Relaxed);
            }
            Ok(CandidateFilterResult::Keep)
        });
        let start = EditorState::new_with_extensions(
            TextInput::Units(&source),
            EditorSelection::single(0, 0),
            Extension::group([slot.of(mixed.clone()), hooks.into()]),
        )
        .unwrap();
        let mut view = EditorView::new(start.clone());
        let report = |v: &mut EditorView| {
            v.set_viewport(Viewport::new(v.state().text(), 0..85, []).unwrap())
                .unwrap();
        };
        report(&mut view);
        view.set_focus(true).unwrap();
        let worker = YamlUnitClockScheduler::view_worker();
        let mut retained = None;
        for line in include_str!("fixtures/yaml_mixed_worker.jsonl").lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            if row["header"] != header {
                continue;
            }
            let step = row["step"].as_str().unwrap();
            match step {
                "mount" => (),
                "private" => {
                    assert!(
                        FrontmatterWorkerLanguage::ensure(view.state(), 3000, usize::MAX)
                            .unwrap()
                            .is_some()
                    );
                }
                "eof" | "repair" | "yield" | "standalone wake" | "wrapper wake" => {
                    let ticket = retained
                        .take()
                        .unwrap_or_else(|| worker.pending(&view).unwrap().unwrap());
                    let mut now = 1000;
                    let result = worker
                        .run(
                            &mut view,
                            &ticket,
                            usize::MAX,
                            YamlUnitIdleClock {
                                now_ms: &mut || {
                                    if step == "yield" {
                                        now += 101;
                                    }
                                    now
                                },
                                input_pending: None,
                                time_remaining_ms: None,
                            },
                        )
                        .unwrap()
                        .unwrap();
                    assert_eq!(result.published, step != "yield");
                }
                "edit" => {
                    view.dispatch(&[TransactionSpec {
                        changes: Some(TransactionChanges::Specs(&[ChangeSpec {
                            range: 0..0,
                            insert: TextInput::Units(
                                &"# added\n".encode_utf16().collect::<Vec<_>>(),
                            ),
                        }])),
                        ..Default::default()
                    }])
                    .unwrap();
                    report(&mut view);
                }
                "standalone" | "reattach" => {
                    retained = worker.pending(&view).unwrap();
                    let ext = if step == "standalone" {
                        yaml_language().timed_viewport_extension_utf16(clock.clone())
                    } else {
                        mixed.clone()
                    };
                    // Reconfiguration is not a parser publication.
                    let before = calls.load(Relaxed);
                    view.dispatch(&[TransactionSpec {
                        effects: &[slot.reconfigure(ext)],
                        ..Default::default()
                    }])
                    .unwrap();
                    calls.store(before, Relaxed);
                }
                _ => unreachable!(),
            }
            let state = view.state();
            let mixed = yaml_frontmatter_syntax_utf16(state).unwrap();
            let standalone = yaml_syntax_utf16(state).unwrap();
            let root = mixed
                .as_ref()
                .map(|m| m.wrapper.root())
                .or_else(|| standalone.as_ref().map(|s| s.tree().root()))
                .unwrap();
            let coverage = FrontmatterWorkerLanguage::ready_to(state)
                .unwrap()
                .or_else(|| standalone.as_ref().map(|s| s.parsed_to()));
            let mounts: Vec<_> = mixed
                .iter()
                .flat_map(|m| m.direct_mounts())
                .map(|(n, m)| json!([n, m.range.start, m.range.end, m.tree.root().range().end]))
                .collect();
            assert_eq!(json!(coverage), row["through"], "{row}");
            assert_eq!(root.range().end, row["end"], "{row}");
            assert_eq!(calls.load(Relaxed), row["calls"], "{row}");
            assert_eq!(json!(mounts), row["mounts"], "{row}");
            assert_eq!(signature(root, mixed.as_deref()), row["tree"], "{row}");
            let marks = unit_bidi_isolate_marks(
                state,
                &[0..60, 2995..3010],
                BidiIsolateOptions {
                    always_isolate: true,
                    ..Default::default()
                },
            )
            .unwrap();
            let actual: Vec<_> = marks
                .iter(0)
                .map(|m| {
                    assert_eq!(m.value.bidi_direction(), None);
                    json!([m.from, m.to, "auto"])
                })
                .collect();
            assert_eq!(json!(actual), row["marks"], "{step}");
            assert_eq!(
                json!(
                    FrontmatterWorkerLanguage::available(state, 3000).unwrap()
                        || standalone.as_ref().is_some_and(|s| s.parsed_to() >= 3000)
                ),
                row["ready"],
                "{step}"
            );
            let cx = IndentContext::new(state, Default::default()).unwrap();
            for p in row["probes"].as_array().unwrap() {
                let at = p[0].as_u64().unwrap() as usize;
                let side = Assoc::Before;
                assert_eq!(
                    json!([
                        at,
                        !state
                            .language_data_at::<CommentTokens>("commentTokens", at, side)
                            .unwrap()
                            .is_empty(),
                        get_indentation(&cx, at).unwrap(),
                        yaml_language().is_active_at_utf16(state, at, side).unwrap()
                    ]),
                    *p,
                    "{step}"
                );
            }
            assert_eq!(
                json!(
                    foldable(state, state.text().line(1).unwrap().range).map(|r| [r.start, r.end])
                ),
                row["fold"]
            );
        }
        assert_eq!(
            FrontmatterWorkerLanguage::published_to(&start).unwrap(),
            Some(0)
        );
    }
}
