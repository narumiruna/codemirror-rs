use std::{cell::Cell, sync::LazyLock};

use codemirror_language::{ParseJob, ParseService, incremental_lr, viewport_lr};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_syntax::{ParseError, Parser, SyntaxTree, session::RecoveringSession};
use serde_json::{Value, json};

fn signature(tree: &SyntaxTree) -> Value {
    let (mut hash, mut count) = (2166136261u32, 0);
    let mut stack = vec![(0, tree.root())];
    while let Some((depth, node)) = stack.pop() {
        let range = node.range();
        for word in [depth, usize::from(node.term()), range.start, range.end] {
            hash = (hash ^ word as u32).wrapping_mul(16777619);
        }
        count += 1;
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!({"hash": hash, "count": count})
}

fn edit<J: ParseJob>(service: &mut ParseService<J>, from: usize, to: usize, insert: &str) {
    service
        .apply_changes(&ChangeSet::single(Change::new(from..to, insert)).unwrap())
        .unwrap();
}

#[test]
fn deadline_pauses_a_real_lr_frontier_and_edits_reuse_only_an_unread_tail() {
    static JSON: LazyLock<Parser> = LazyLock::new(Parser::stock_json);
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/parse_service_slice.json")).unwrap();
    let expected = &pin["prefix"];
    let starts = Cell::new(0);
    let job = viewport_lr(|text| {
        starts.set(starts.get() + 1);
        RecoveringSession::new_json(&JSON, text)
    });
    let mut service = ParseService::new(Text::new("[0,1,2,3,4,5]"), job);
    service.set_viewport(0..3).unwrap();
    assert_eq!(
        json!(service.work_until(usize::MAX, || true).unwrap()),
        expected["firstDone"]
    );
    assert!(service.syntax_tree().is_none());
    edit(&mut service, 11, 12, "55");
    service.work(100).unwrap();
    let snapshot = service.syntax_tree().unwrap();
    assert_eq!(json!(snapshot.parsed_to()), expected["coverage"]);
    assert_eq!(signature(snapshot.tree()), expected["partial"]);
    assert_eq!(starts.get(), 1);
    edit(&mut service, 1, 2, "10");
    let full = service.ensure(usize::MAX, 100).unwrap().unwrap();
    assert_eq!(signature(full.tree()), expected["full"]);
    assert_eq!(starts.get(), 2);
}

#[test]
fn mapped_lr_work_survives_multiple_edits_and_a_rejected_parse() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/parse_service_slice.json")).unwrap();
    let parser = Parser::stock_json();
    let text = Text::new(format!("[{}0]", "0,".repeat(1200)));
    let mut service = ParseService::new(text, incremental_lr(&parser));
    service.work(1).unwrap();
    assert_eq!(
        signature(service.syntax_tree().unwrap().tree()),
        pin["trees"][0]
    );
    edit(&mut service, 1401, 1401, "10,");
    edit(&mut service, 1604, 1605, "2");
    service.work(1).unwrap();
    let tree = service.syntax_tree().unwrap().tree();
    assert!(tree.reuse_stats().resumed_at > 0);
    assert!(tree.reused_suffix_actions() > 0);
    assert_eq!(signature(tree), pin["trees"][1]);
    edit(&mut service, 2004, 2005, "?");
    let ParseError::UnexpectedToken { offset, .. } = service.work(1).unwrap_err() else {
        panic!("expected syntax error");
    };
    assert_eq!(json!({"error": offset}), pin["trees"][2]);
    assert!(service.syntax_tree().is_none());
    edit(&mut service, 2004, 2005, "3");
    service.work(1).unwrap();
    let tree = service.syntax_tree().unwrap().tree();
    assert_eq!(signature(tree), pin["trees"][3]);
    assert!(tree.reuse_stats().resumed_at > 0);
}
