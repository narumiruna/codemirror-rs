use std::num::NonZeroUsize;

use codemirror_languages::{
    language::json::{JsonUnitScheduler, JsonUnitSyntax, JsonUnitViewport, json_syntax_utf16},
    language_data::json_language,
};
use codemirror_state::utf16::{
    ChangeSpec, EditorSelection, EditorState, Text, TextInput, TransactionChanges, TransactionSpec,
};
use codemirror_syntax::{SyntaxNode, SyntaxTree};
use codemirror_view::view::utf16::{EditorView, Viewport};
use serde_json::{Value, json};

fn snapshot(state: &EditorState) -> std::sync::Arc<JsonUnitSyntax> {
    json_syntax_utf16(state).unwrap().unwrap()
}

fn nodes(tree: &SyntaxTree) -> impl Iterator<Item = (usize, SyntaxNode<'_>)> {
    let mut pending = vec![(0, tree.root())];
    std::iter::from_fn(move || {
        let (depth, node) = pending.pop()?;
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
        Some((depth, node))
    })
}

fn object(tree: &SyntaxTree, start: usize) -> SyntaxNode<'_> {
    nodes(tree)
        .find(|(_, n)| n.name() == "Object" && n.range().start == start)
        .unwrap()
        .1
}

fn sample(syntax: &JsonUnitSyntax, old: Option<SyntaxNode<'_>>) -> Value {
    let tree = syntax.tree().raw();
    let rows: Vec<_> = nodes(tree)
        .map(|(depth, node)| {
            let range = node.range();
            [depth, usize::from(node.term()), range.start, range.end]
        })
        .collect();
    let mut value = json!({"coverage": syntax.parsed_to(), "rows": rows});
    if let Some(old) = old {
        value["sharedObject"] = json!(nodes(tree).any(|(_, n)| n.shares_record(old)));
    }
    value
}

fn shared_records(old: &SyntaxTree, new: &SyntaxTree) -> Vec<[usize; 5]> {
    nodes(new)
        .flat_map(|(_, new)| {
            nodes(old)
                .filter(move |(_, old)| new.shares_record(*old))
                .map(move |(_, old)| {
                    let (before, after) = (old.range(), new.range());
                    assert_eq!(old.term(), new.term());
                    [
                        usize::from(old.term()),
                        before.start,
                        before.end,
                        after.start,
                        after.end,
                    ]
                })
        })
        .collect()
}

#[test]
fn stock_staged_json_reuses_only_the_standalone_buffer_width_object() {
    for line in include_str!("fixtures/json_unit_buffer_boundary.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let kind = expected["kind"].as_str().unwrap();
        let repeated = kind == "standalone";
        let later = kind == "after-buffer";
        let shared: &[usize] = if repeated {
            &[30]
        } else if later {
            &[1057]
        } else {
            &[]
        };
        check(
            &expected,
            1024,
            repeated,
            later,
            if later { 1058 } else { 31 },
            shared,
        );
    }
}

#[test]
fn stock_staged_narrow_object_matches_pins() {
    check_narrow(false);
}

#[test]
fn stock_staged_narrow_pair_matches_pins() {
    check_narrow(true);
}

fn check_narrow(pair: bool) {
    for line in include_str!("fixtures/json_unit_narrow_warm.jsonl")
        .lines()
        .rev()
    {
        let expected: Value = serde_json::from_str(line).unwrap();
        if expected["pair"] != pair {
            continue;
        }
        let shared: Vec<usize> = serde_json::from_value(expected["sharedStarts"].clone()).unwrap();
        check(
            &expected,
            expected["width"].as_u64().unwrap() as usize,
            expected["repeated"].as_bool().unwrap(),
            expected["pair"].as_bool().unwrap(),
            expected["target"].as_u64().unwrap() as usize,
            &shared,
        );
    }
}

fn check(
    expected: &Value,
    width: usize,
    repeated: bool,
    pair: bool,
    target: usize,
    shared: &[usize],
) {
    let kind = expected["kind"].as_str().unwrap();
    let prefix = if repeated {
        format!("[0,{}0,", " ".repeat(25))
    } else {
        format!("[{}", " ".repeat(29))
    };
    let mut doc = format!("{prefix}{{\"k\":\"{}\"}},0", "a".repeat(width - 8));
    if pair {
        doc.push_str(&format!(",{{\"k\":\"{}\"}},0", "a".repeat(1017)));
    }
    doc.push_str(&" ".repeat(4093 - doc.len()));
    doc.push_str(",0]");
    let before = Text::from_units(&doc.encode_utf16().collect::<Vec<_>>()).unwrap();
    let insert = if repeated { [32, 49] } else { [32, 32] };
    let mut after = before.to_units();
    after.splice(1..2, insert);
    after[4095] = 49;
    for strict in [false, true] {
        let language = json_language().configure(Some(strict), None);
        let seed = EditorState::new_with_extensions(
            TextInput::Text(&before),
            EditorSelection::single(0, 0),
            language.stock_viewport_extension_utf16(NonZeroUsize::new(2).unwrap()),
        )
        .unwrap();
        let old = snapshot(&seed);
        let old_raw = old.tree().raw();
        assert!(old_raw.has_fragment_objects(), "missing seed");
        assert_eq!(object(old_raw, 30).range(), 30..30 + width);
        let old_object = object(old_raw, target - 1);
        assert_eq!(sample(&old, None), expected["seed"]);
        let mut view = EditorView::new(seed.clone());
        let mut scheduler = JsonUnitScheduler::new(&view).unwrap();
        let tr = view
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Specs(&[
                    ChangeSpec {
                        range: 1..2,
                        insert: TextInput::Units(&insert),
                    },
                    ChangeSpec {
                        range: 4094..4095,
                        insert: TextInput::Units(&[49]),
                    },
                ])),
                ..TransactionSpec::default()
            }])
            .unwrap();
        scheduler.update(&tr).unwrap();
        let edited = view.state().clone();
        assert_eq!(edited.text().to_units(), after);
        assert_eq!(
            sample(&snapshot(&edited), Some(old_object)),
            expected["edit"]
        );

        let mut publish = |cutoff| {
            let viewport = Viewport::new(view.state().text(), 0..cutoff, []).unwrap();
            let geometry = view.set_viewport(viewport).unwrap().unwrap();
            scheduler.update(&geometry).unwrap();
            let ticket = scheduler.idle_work().unwrap();
            let wake = scheduler
                .run_idle(&mut view, &ticket, 128)
                .unwrap()
                .unwrap();
            assert!(wake.published && wake.rounds > 0 && wake.rounds <= 128);
            assert_eq!(wake.target, cutoff);
            snapshot(view.state())
        };
        let warm = publish(target);
        assert_eq!(
            sample(&warm, Some(old_object)),
            expected["warm"],
            "{kind} strict={strict}"
        );
        for start in shared {
            assert!(
                old_raw
                    .wast_objects()
                    .any(|o| o.term() == Some(9) && o.range().start == *start)
            );
        }
        let old_spans: Vec<_> = shared
            .iter()
            .map(|&pos| object(old_raw, pos).range())
            .collect();
        let expected_records: Vec<_> = nodes(old_raw)
            .filter_map(|(depth, node)| {
                let span = node.range();
                (depth >= 2
                    && old_spans
                        .iter()
                        .any(|old_span| span.start >= old_span.start && span.end <= old_span.end))
                .then_some([
                    usize::from(node.term()),
                    span.start,
                    span.end,
                    span.start + 1,
                    span.end + 1,
                ])
            })
            .collect();
        assert_eq!(expected_records.len(), 7 * shared.len());
        assert_eq!(shared_records(old_raw, warm.tree().raw()), expected_records);
        assert!(!warm.complete() && !warm.tree().raw().has_incremental_state());
        let fresh = EditorState::new_with_extensions(
            TextInput::Text(edited.text()),
            EditorSelection::single(0, 0),
            language.viewport_extension_utf16(),
        )
        .unwrap();
        let cold_at = |cutoff| {
            let (_, cold) = JsonUnitViewport::default()
                .ensure(&fresh, cutoff, 128)
                .unwrap();
            let cold = cold.unwrap();
            assert!(shared_records(old_raw, cold.tree().raw()).is_empty());
            sample(&cold, Some(old_object))
        };
        assert_eq!(cold_at(target), expected["cold"]);
        if !expected["followUp"].is_null() {
            let cutoff = old_object.range().end + 1;
            let next = publish(cutoff);
            assert!(shared_records(old_raw, next.tree().raw()).is_empty());
            assert!(shared_records(warm.tree().raw(), next.tree().raw()).is_empty());
            assert_eq!(sample(&next, Some(old_object)), expected["followUp"]);
            assert_eq!(cold_at(cutoff), expected["followUp"]);
        }
        assert_eq!(sample(&snapshot(&seed), None), expected["seed"]);
        assert_eq!(
            sample(&snapshot(&edited), Some(old_object)),
            expected["edit"]
        );
        assert_eq!(sample(&warm, Some(old_object)), expected["warm"]);
    }
}
