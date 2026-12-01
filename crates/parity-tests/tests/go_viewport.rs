use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{
        go::GoParseJob,
        lezer::{LrParseOutput, LrStateExt, ParseError, SyntaxTree},
    },
    language_data::{NativeLanguage, attached_language_snapshot, go_language},
    view::{EditorView, LrViewportExt, Viewport},
};
use serde_json::{Value, json};

const GO: NativeLanguage = NativeLanguage::Go;

fn row(step: &str) -> Value {
    include_str!("fixtures/go_viewport_browser.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["step"] == step)
        .unwrap()
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn describe(tree: &SyntaxTree) -> Value {
    let root = tree.root();
    let mut stack = vec![root];
    let mut terms = Vec::new();
    while let Some(node) = stack.pop() {
        if matches!(node.name(), "String" | "CallExpr" | "⚠") {
            let range = node.range();
            terms.push([usize::from(node.term()), range.start, range.end]);
        }
        stack.extend(node.children().rev());
    }
    json!({"root": root.range().end, "terms": &terms[..terms.len().min(5)], "tail": &terms[terms.len().saturating_sub(5)..]})
}

fn inspect(view: &EditorView<()>, step: &str) -> Arc<LrParseOutput> {
    let expected = row(step);
    let tree = view.lr_syntax_tree(GO, 0).unwrap();
    assert_eq!(tree.language(), GO);
    assert_eq!(tree.parsed_to, byte(&expected["coverage"]));
    let data = describe(&tree.tree);
    for field in ["root", "terms", "tail"] {
        assert_eq!(data[field], expected[field], "{step} {field}");
    }
    tree
}

#[test]
fn go_viewport_replays_implicit_semicolons_and_edit_coverage() {
    let source = format!(
        "package main\r\n{}",
        "func 次() {\r\n    draw(`😀外`)\r    println(true)\r\n}\r\n".repeat(360)
    );
    let state = EditorState::with_extensions(&source, go_language().viewport_extension()).unwrap();
    assert!(attached_language_snapshot(&state).is_none());
    let mut view = EditorView::<()>::new(state);
    let visible = 0..byte(&row("install")["visible"]);
    view.set_viewport_geometry(
        Viewport::new(
            view.state().text(),
            visible.clone(),
            std::iter::once(visible),
        )
        .unwrap(),
    )
    .unwrap();
    let initial = inspect(&view, "install");
    let saved = view.state().clone();
    let stage = row("stage");
    let at = byte(&stage["target"]);
    let staged = view.ensure_lr_syntax_tree(GO, at, 12_000).unwrap().unwrap();
    assert_eq!(describe(&staged.tree), stage["staged"]);
    assert!(Arc::ptr_eq(&initial, &inspect(&view, "install")));
    assert!(view.force_lr_parsing(GO, at, 0).unwrap());
    assert!(Arc::ptr_eq(&staged, &inspect(&view, "published")));
    let at = source.find('😀').unwrap();
    let changes = ChangeSet::single(Change::new(at..at + '😀'.len_utf8(), "古")).unwrap();
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
    inspect(&view, "edit");
    assert_eq!(
        describe(&saved.lr_syntax_tree(GO, 0).unwrap().tree),
        row("edit")["retained"]
    );
    assert!(
        view.force_lr_parsing(GO, view.state().text().len(), 20_000)
            .unwrap()
    );
    assert!(inspect(&view, "full").complete);
}

#[test]
fn go_staging_keeps_the_live_context_in_small_work_steps() {
    let source = "package a\r\nfunc f() {\r\n print(`😀`)\r print(true)\r\n}\r\n";
    let mut job = GoParseJob::new(Text::new(source));
    for at in [
        source.find("\r\n").unwrap() + 1,
        source.find('😀').unwrap() + 1,
        source.len(),
    ] {
        let output = (0..500)
            .find_map(|_| {
                let progress = job.advance(at, 1).unwrap();
                assert!(progress.rounds <= 1);
                progress.output
            })
            .expect("Go parse stage finishes in bounded rounds");
        if at == source.len() {
            assert!(output.complete);
            let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
            let raw = go_language().parse(&normalized).unwrap();
            let nodes = |tree: &SyntaxTree| {
                let mut result = Vec::new();
                let mut stack = vec![tree.root()];
                while let Some(node) = stack.pop() {
                    result.push(node.term());
                    stack.extend(node.children().rev());
                }
                result
            };
            assert_eq!(nodes(&output.tree), nodes(&raw));
        }
    }
}

#[test]
fn go_strict_cutoff_errors_match_the_pin_without_consuming_staged_work() {
    let mut job = None;
    for line in include_str!("fixtures/go_viewport_browser.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["step"] != "strict" {
            continue;
        }
        let source = row["source"].as_str().unwrap();
        let job = job.get_or_insert_with(|| {
            go_language()
                .configure(Some(true), None)
                .parse_job(Text::new(source))
        });
        let cutoff = byte(&row["cutoff"]);
        let result = job.advance(cutoff, 1000);
        if row["error"].is_null() {
            let output = result.unwrap().output.unwrap();
            assert!(!output.complete);
            assert_eq!(output.parsed_to, cutoff);
            assert_eq!(output.tree.root().range().end, byte(&row["root"]));
        } else {
            assert!(
                matches!(result, Err(ParseError::UnexpectedToken { offset, .. }) if offset == byte(&row["error"])),
                "cutoff {cutoff}: {result:?}"
            );
        }
    }
}
