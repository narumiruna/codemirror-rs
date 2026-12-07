use codemirror_language::utf16::{IndentContext, IndentOptions, foldable, get_indentation};
use codemirror_languages::{
    language::{
        go::{GoUnitClockScheduler, GoUnitIdleClock, GoUnitViewport, go_syntax_utf16, utf16 as go},
        lezer::SyntaxTree,
    },
    language_data::go_language,
};
use codemirror_state::{
    Assoc,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;
use serde_json::{Value, json};
use std::num::NonZeroUsize;

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/go_body_edits.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}
fn n(v: &Value) -> usize {
    serde_json::from_value(v.clone()).unwrap()
}
fn editor(r: &Value, ext: Extension) -> EditorState {
    let s = r["template"]
        .as_str()
        .unwrap()
        .replace("PAD", &"x".repeat(n(&r["pad"])));
    EditorState::new_with_extensions(
        TextInput::Units(&s.encode_utf16().collect::<Vec<_>>()),
        EditorSelection::single(0, 0),
        Extension::group([ext, go::completion_support()]),
    )
    .unwrap()
}
fn edits(state: &EditorState, rows: &[Value]) -> ChangeSet {
    ChangeSet::of(
        state.text().len(),
        rows.iter().map(|c| {
            Change::new(
                n(&c["from"])..n(&c["to"]),
                Text::from_units(
                    &c["insert"]
                        .as_str()
                        .unwrap()
                        .encode_utf16()
                        .collect::<Vec<_>>(),
                )
                .unwrap(),
            )
        }),
    )
    .unwrap()
}
fn check(state: &EditorState, tree_pin: &Value, services: &Value) {
    let s = go_syntax_utf16(state).unwrap().unwrap();
    assert!(s.complete());
    assert_eq!(s.parsed_to(), state.text().len());
    let mut pending = vec![(0, s.tree().root())];
    let (mut count, mut errors, mut hash) = (0, 0, 2166136261u32);
    while let Some((depth, node)) = pending.pop() {
        let r = node.range();
        for x in [depth, usize::from(node.term()), r.start, r.end] {
            hash = (hash ^ x as u32).wrapping_mul(16777619);
        }
        count += 1;
        errors += usize::from(node.term() == 0);
        pending.extend(node.children().rev().map(|c| (depth + 1, c)));
    }
    assert_eq!(json!([count, errors, hash]), *tree_pin);
    let ctx = IndentContext::new(state, IndentOptions::default()).unwrap();
    for p in services.as_array().unwrap() {
        let at = n(&p["at"]);
        let line = state.text().line_at(at).unwrap();
        assert_eq!(
            json!(get_indentation(&ctx, line.range.start).unwrap()),
            p["indent"]
        );
        let line = n(&p["line"][0])..n(&p["line"][1]);
        assert_eq!(
            json!(foldable(state, line).map(|r| [r.start, r.end])),
            p["fold"]
        );
        let sources = state
            .language_data_at::<go::CompletionSource>("autocomplete", at, Assoc::Before)
            .unwrap();
        assert_eq!(sources.len(), 2);
        let fixed = sources[0](state, at, true).unwrap();
        let local = sources[1](state, at, true).unwrap();
        assert_eq!(json!(fixed.from), p["fixed"]);
        assert_eq!(
            json!([
                local.from,
                local
                    .options
                    .iter()
                    .map(|o| (String::from_utf16(&o.label).unwrap(), o.kind))
                    .collect::<Vec<_>>()
            ]),
            p["local"]
        );
    }
}
fn blocks(tree: &SyntaxTree) -> Vec<codemirror_syntax::SyntaxNode<'_>> {
    let mut found = vec![];
    let mut todo = vec![tree.raw().root()];
    while let Some(n) = todo.pop() {
        if n.name() == "Block" {
            found.push(n);
        }
        todo.extend(n.children().rev());
    }
    found
}
fn physical(tree: &SyntaxTree) -> Value {
    let (mut count, mut hash) = (0, 2166136261u32);
    for obj in tree.raw().wast_objects() {
        let r = obj.range();
        for word in [
            obj.depth() as u32,
            obj.term().map_or(u32::MAX, u32::from),
            r.start as u32,
            r.end as u32,
            obj.lookahead() as u32,
        ]
        .into_iter()
        .chain(obj.words().iter().flatten().copied().map(u32::from))
        {
            hash = (hash ^ word).wrapping_mul(16777619);
        }
        count += 1;
    }
    json!([count, hash])
}
#[test]
fn recovered_and_clean_large_lists_keep_the_pinned_repeat_tree_and_buffers() {
    for row in include_str!("fixtures/go_large_repairs.jsonl").lines() {
        let (line, repeats, expected): (String, usize, Value) = serde_json::from_str(row).unwrap();
        let source = format!("package p\n{}", line.repeat(repeats));
        let units: Vec<_> = source.encode_utf16().collect();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            go_language().utf16_extension(),
        )
        .unwrap();
        let syntax = go_syntax_utf16(&state).unwrap().unwrap();
        assert!(syntax.complete());
        assert_eq!(physical(syntax.tree()), expected, "{repeats} lines");
    }
}

fn wake(view: &mut EditorView) {
    let worker = GoUnitClockScheduler::view_worker();
    for _ in 0..4 {
        let Some(ticket) = worker.pending(view).unwrap() else {
            return;
        };
        worker
            .run(
                view,
                &ticket,
                usize::MAX,
                GoUnitIdleClock {
                    now_ms: &mut || 1000,
                    time_remaining_ms: None,
                    input_pending: None,
                },
            )
            .unwrap();
    }
    assert!(worker.pending(view).unwrap().is_none());
}
#[test]
fn direct_and_hosted_body_edits_match_the_pin() {
    for r in fixtures() {
        for mode in ["direct", "rounds", "timed"] {
            let hosted = mode != "direct";
            let lang = go_language();
            let ext = if mode == "timed" {
                lang.timed_viewport_extension_utf16(|| 0)
            } else if hosted {
                lang.stock_viewport_extension_utf16(NonZeroUsize::new(4).unwrap())
            } else {
                lang.utf16_extension()
            };
            let mut view = EditorView::new(editor(&r, ext));
            if hosted {
                wake(&mut view);
            }
            let retained = view.state().clone();
            check(&retained, &r["before"], &r["beforeServices"]);
            let old = go_syntax_utf16(&retained).unwrap().unwrap();
            let changes = edits(view.state(), r["changes"].as_array().unwrap());
            view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap();
            if hosted {
                wake(&mut view);
            }
            let current = go_syntax_utf16(view.state()).unwrap().unwrap();
            let a = blocks(old.tree());
            let b = blocks(current.tree());
            assert_eq!((a.len(), b.len()), (3, 3));
            assert_eq!(
                json!(
                    a.iter()
                        .zip(&b)
                        .map(|(a, b)| a.shares_record(*b))
                        .collect::<Vec<_>>()
                ),
                r["shared"],
                "{} mode={mode}",
                r["name"]
            );
            check(view.state(), &r["tree"], &r["after"]);
            check(&retained, &r["before"], &r["beforeServices"]);
            let cold = EditorState::new_with_extensions(
                TextInput::Text(view.state().text()),
                EditorSelection::single(0, 0),
                Extension::group([lang.utf16_extension(), go::completion_support()]),
            )
            .unwrap();
            check(&cold, &r["cold"], &r["after"]);
            assert!(
                blocks(go_syntax_utf16(&cold).unwrap().unwrap().tree())
                    .iter()
                    .zip(&a)
                    .all(|(c, a)| !c.shares_record(*a))
            );
            let second = edits(view.state(), std::slice::from_ref(&r["follow"]));
            view.dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&second)),
                ..Default::default()
            }])
            .unwrap();
            if hosted {
                wake(&mut view);
            }
            check(view.state(), &r["final"], &r["finalServices"]);
            let final_syntax = go_syntax_utf16(view.state()).unwrap().unwrap();
            for (i, tree) in [old.tree(), current.tree(), final_syntax.tree()]
                .into_iter()
                .enumerate()
            {
                assert_eq!(
                    physical(tree),
                    r["physical"][i],
                    "{} generation={i} mode={mode}",
                    r["name"]
                );
            }
            let old_objects: Vec<_> = current.tree().raw().wast_objects().collect();
            let mut shared = Vec::new();
            let mut inside = None;
            for obj in final_syntax.tree().raw().wast_objects() {
                if inside.is_some_and(|depth| obj.depth() > depth) {
                    continue;
                }
                inside = None;
                if let Some(term) = obj.term()
                    && old_objects.iter().any(|o| o.same_object(&obj))
                {
                    let range = obj.range();
                    shared.push(json!([term, range.start, range.end]));
                    inside = Some(obj.depth());
                }
            }
            assert_eq!(json!(shared), r["followReuse"], "{} mode={mode}", r["name"]);
        }
    }
}

#[test]
fn a_new_worker_consumes_only_eligible_previous_bodies() {
    for r in fixtures() {
        let ext = go_language().viewport_extension_utf16();
        let state = editor(&r, ext.clone());
        let mut initial = GoUnitViewport::default();
        let old = initial
            .force(&state, state.text().len(), usize::MAX)
            .unwrap()
            .unwrap()
            .state;
        let next = codemirror_state::utf16::TransactionPlan::new(edits(
            &old,
            r["changes"].as_array().unwrap(),
        ))
        .apply(&old)
        .unwrap()
        .state;
        let len = next.text().len();
        let mut warm = GoUnitViewport::default();
        let (warm_rounds, out) = warm.ensure(&next, len, usize::MAX).unwrap();
        assert!(out.unwrap().complete());
        assert!(go_syntax_utf16(&next).unwrap().is_none());
        let fresh = EditorState::new_with_extensions(
            TextInput::Text(next.text()),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap();
        let (cold_rounds, out) = GoUnitViewport::default()
            .ensure(&fresh, len, usize::MAX)
            .unwrap();
        assert!(out.unwrap().complete());
        if r["shared"].as_array().unwrap().contains(&Value::Bool(true)) {
            assert!(
                warm_rounds < cold_rounds,
                "{}: {warm_rounds} vs {cold_rounds}",
                r["name"]
            );
        } else {
            assert_eq!(warm_rounds, cold_rounds);
        }
    }
}
