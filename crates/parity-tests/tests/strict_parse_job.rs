use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorState, Text, Transaction,
    language::{
        lezer::{LrStateExt, ParseError, SyntaxTree},
        wast::WastStateExt,
    },
    language_data::{NativeLanguage, json_language, wast_language},
    view::{EditorView, LrViewportExt, Viewport, WastViewportExt},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn nodes(tree: &SyntaxTree, source: &str) -> Vec<[usize; 4]> {
    let mut result = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        assert!(source.get(range.clone()).is_some());
        for at in [range.start, range.end] {
            assert!(at == 0 || source.as_bytes().get(at - 1..=at) != Some(b"\r\n"));
        }
        result.push([depth, usize::from(node.term()), range.start, range.end]);
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    result
}

type Output = (SyntaxTree, usize, bool);

fn replay<J>(
    row: &Value,
    make: impl Fn(Text) -> J,
    advance: impl Fn(&mut J, usize) -> Result<Option<Output>, ParseError>,
) {
    let source = row["source"].as_str().unwrap();
    let text = Text::new(source);
    let mut job = make(text.clone());
    for cut in row["cuts"].as_array().unwrap() {
        let at = byte(&cut["at"]);
        let mut cold = make(text.clone());
        for target in [&mut cold, &mut job] {
            let result = (0..128)
                .find_map(|_| advance(target, at).transpose())
                .expect("prefix reached within the test quota");
            if let Some(expected) = cut.get("error") {
                assert!(
                    matches!(result, Err(ParseError::UnexpectedToken { offset, .. }) if offset == byte(expected)),
                    "{} {at}: {result:?}",
                    row["name"]
                );
                assert!(advance(target, at).unwrap().is_none());
            } else {
                let (tree, parsed_to, complete) = result.unwrap();
                assert_eq!(parsed_to, at);
                assert_eq!(complete, at == source.len());
                assert_eq!(
                    json!(nodes(&tree, source)),
                    cut["nodes"],
                    "{} {at}",
                    row["name"]
                );
            }
        }
        if cut.get("error").is_some() {
            // A live error ends this job. Check remaining cutoffs cold.
            job = make(text.clone());
        }
    }
}

#[test]
fn strict_json_and_wast_match_pinned_cutoff_trees_and_live_error_offsets() {
    let json = json_language().configure(Some(true), None);
    let wast = wast_language().configure(Some(true), None);
    for line in include_str!("fixtures/strict_parse_job.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        match row["grammar"].as_str().unwrap() {
            "json" => replay(
                &row,
                |text| json.parse_job(text).unwrap(),
                |job, at| {
                    let step = job.advance(at, 2)?;
                    assert!(step.rounds <= 2);
                    Ok(step.output.map(|output| {
                        assert_eq!(output.language(), NativeLanguage::Json);
                        (output.tree, output.parsed_to, output.complete)
                    }))
                },
            ),
            "wast" => replay(
                &row,
                |text| wast.parse_job(text),
                |job, at| {
                    let step = job.advance(at, 2)?;
                    assert!(step.rounds <= 2);
                    Ok(step
                        .output
                        .map(|output| (output.tree, output.parsed_to, output.complete)))
                },
            ),
            _ => unreachable!(),
        }
    }
}

#[test]
fn strict_json_viewport_keeps_a_published_prefix_on_error_and_recovers_after_repair() {
    let language = json_language().configure(Some(true), None);
    let source = format!("[{}null,]", "\"\u{1f600}\",\r\n".repeat(750));
    let bad = source.rfind(']').unwrap();
    let state =
        EditorState::with_extensions(&source, language.viewport_extension().unwrap()).unwrap();
    assert!(state.json_syntax_tree(0).is_none());
    let mut view = EditorView::<()>::new(state);
    let visible = 0..10;
    let viewport = Viewport::new(
        view.state().text(),
        visible.clone(),
        std::iter::once(visible),
    )
    .unwrap();
    view.set_viewport_geometry(viewport).unwrap();
    let published = view.json_syntax_tree(0).unwrap();
    let saved = view.state().clone();
    assert!(!published.complete);
    assert!(published.parsed_to < bad);
    assert!(view.force_json_parsing(source.len(), 10_000).is_err());
    assert!(
        matches!(view.json_parse_error(), Some(ParseError::UnexpectedToken { offset, .. }) if offset == bad)
    );
    assert!(Arc::ptr_eq(&published, &view.json_syntax_tree(0).unwrap()));
    assert!(!view.json_syntax_tree_available(source.len()));

    let edit = ChangeSet::single(Change::new(bad - 1..bad, "")).unwrap();
    view.update(Transaction::new(edit), (), |_| (None, ()))
        .unwrap();
    let len = view.state().text().len();
    assert!(view.force_json_parsing(len, 10_000).unwrap());
    let complete = view.json_syntax_tree(len).unwrap();
    assert!(complete.complete);
    assert!(view.json_parse_error().is_none());
    assert!(Arc::ptr_eq(&published, &saved.json_syntax_tree(0).unwrap()));
    assert_eq!(saved.text().as_str(), source);
}

#[test]
fn strict_wast_viewport_keeps_a_published_prefix_on_error_and_restarts_after_repair() {
    let language = wast_language().configure(Some(true), None);
    let source = format!("(; 🚀 ;)\r\n{}]", "(func (nop))\r\n".repeat(350));
    let bad = source.len() - 1;
    let state =
        EditorState::with_extensions(&source, language.viewport_extension().unwrap()).unwrap();
    assert!(state.wast_syntax_tree(0).is_none());
    let mut view = EditorView::<()>::new(state);
    let visible = 0..12;
    let viewport = Viewport::new(
        view.state().text(),
        visible.clone(),
        std::iter::once(visible),
    )
    .unwrap();
    view.set_viewport_geometry(viewport).unwrap();
    let published = view.wast_syntax_tree(0).unwrap();
    let saved = view.state().clone();
    assert!(published.parsed_to < bad);
    assert!(view.force_wast_parsing(source.len(), 10_000).is_err());
    assert!(
        matches!(view.wast_parse_error(), Some(ParseError::UnexpectedToken { offset, .. }) if offset == bad)
    );
    assert!(Arc::ptr_eq(&published, &view.wast_syntax_tree(0).unwrap()));
    let repair = ChangeSet::single(Change::new(bad..source.len(), "")).unwrap();
    view.update(Transaction::new(repair), (), |_| (None, ()))
        .unwrap();
    let len = view.state().text().len();
    assert!(view.force_wast_parsing(len, 10_000).unwrap());
    assert!(view.wast_syntax_tree(len).unwrap().complete);
    assert!(view.wast_parse_error().is_none());
    assert!(Arc::ptr_eq(&saved.wast_syntax_tree(0).unwrap(), &published));
}
