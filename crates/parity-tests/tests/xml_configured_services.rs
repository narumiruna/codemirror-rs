use std::sync::Arc;

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, Transaction,
    language::{
        IndentOptions,
        brackets::{
            BracketConfig, BracketMatchingOptions, bracket_matching, state_bracket_matches,
        },
        fold::foldable_in_state,
        get_indentation,
        lezer::{
            BRACKET_MATCHING_HANDLE, FOLD, INDENT, LrBracketHandle, LrFoldCallback,
            LrIndentStrategy, OPENED_BY,
        },
    },
    language_data::{NativeSyntax, XmlLanguage, attached_language_snapshot, xml_language},
    view::EditorView,
};
use serde_json::{Value, json};

fn configured(mode: &str) -> XmlLanguage {
    let fold: LrFoldCallback = Arc::new(|node, _| {
        Some(
            node.children().next()?.range().end - 1..node.children().next_back()?.range().start + 1,
        )
    });
    let element: LrIndentStrategy = Arc::new(|cx| {
        assert!(cx.state().is_some());
        Some(cx.base_indent()? + 7)
    });
    let tag: LrIndentStrategy = Arc::new(|cx| Some(cx.continue_indent().unwrap_or(0) + 1));
    let no_indent: LrIndentStrategy = Arc::new(|_| None);
    let open_handle: LrBracketHandle = Arc::new(|node| node.children().next());
    let close_handle: LrBracketHandle = Arc::new(|node| node.children().next_back());
    let no_handle: LrBracketHandle = Arc::new(|_| None);
    let stock = xml_language();
    match mode {
        "stock" => stock.clone(),
        "custom" => stock.with_node_props(&[
            FOLD.add(move |row| row.is("Element").then(|| Some(fold.clone()))),
            INDENT.add(move |row| match row.name() {
                "Element" => Some(Some(element.clone())),
                "OpenTag" => Some(Some(tag.clone())),
                _ => None,
            }),
            BRACKET_MATCHING_HANDLE.add(move |row| match row.name() {
                "OpenTag" => Some(Some(open_handle.clone())),
                "CloseTag" => Some(Some(close_handle.clone())),
                _ => None,
            }),
        ]),
        "remove" => stock.with_node_props(&[
            FOLD.add(|row| row.is("Element").then_some(None)),
            INDENT.add(move |row| row.is("Element").then(|| Some(no_indent.clone()))),
            BRACKET_MATCHING_HANDLE
                .add(move |row| row.is("OpenTag").then(|| Some(no_handle.clone()))),
            OPENED_BY.add(|row| row.is("CloseTag").then(|| vec!["SelfClosingTag".into()])),
        ]),
        _ => unreachable!(),
    }
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn check_line_services(state: &EditorState, row: &Value) {
    let mode = row["mode"].as_str().unwrap();
    let source = state.text().as_str();
    assert_eq!(source, row["source"].as_str().unwrap());
    for query in row["queries"].as_array().unwrap() {
        let from = byte(&query[0]);
        let to = byte(&query[1]);
        assert_eq!(
            json!(get_indentation(state, from, IndentOptions::default(), None).unwrap()),
            query[2],
            "{mode} indent {from}"
        );
        if from != to {
            let range = foldable_in_state(state, from, to).map(|r| [r.start, r.end]);
            assert_eq!(json!(range), query[3], "{mode} fold {from}..{to}");
        }
    }
}

fn check_state(state: &EditorState, row: &Value) {
    check_line_services(state, row);
    let mode = row["mode"].as_str().unwrap();
    let source = state.text().as_str();
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Xml(doc) = snapshot.syntax() else {
        panic!("expected XML")
    };
    let hits: Vec<_> = source
        .char_indices()
        .map(|(pos, _)| pos)
        .chain([source.len()])
        .filter_map(|at| {
            let m = doc.bracket_near_with_config(at, BracketConfig::default())?;
            Some(json!([
                at,
                [m.start.start, m.start.end],
                m.end.map(|r| [r.start, r.end]),
                m.matched
            ]))
        })
        .collect();
    assert_eq!(json!(hits), row["hits"], "{mode} brackets");
}

#[test]
fn published_xml_uses_configured_fold_indent_and_bracket_rows() {
    let rows: Vec<Value> = include_str!("fixtures/xml_configured_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (pairs, remainder) = rows.as_chunks::<2>();
    assert!(remainder.is_empty());
    for [before, after] in pairs {
        let source = before["source"].as_str().unwrap();
        let language = configured(before["mode"].as_str().unwrap());
        let state = EditorState::with_extensions(
            source,
            Extension::group([
                language.viewport_extension(),
                bracket_matching(BracketMatchingOptions::default()),
            ]),
        )
        .unwrap();
        let mut view = EditorView::<()>::new(state);
        let check = |state: &EditorState, row: &Value| {
            check_line_services(state, row);
            let positions: Vec<_> = state
                .text()
                .as_str()
                .char_indices()
                .map(|(pos, _)| pos)
                .chain([state.text().len()])
                .collect();
            let mut state = state.clone();
            let mut hits = Vec::new();
            for at in positions {
                state
                    .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
                    .unwrap();
                let marks = state_bracket_matches(&state).unwrap();
                assert!(marks.len() <= 1);
                if let Some(hit) = marks.first() {
                    hits.push(json!([
                        at,
                        [hit.start.start, hit.start.end],
                        hit.end.as_ref().map(|r| [r.start, r.end]),
                        hit.matched
                    ]));
                }
            }
            assert_eq!(
                json!(hits),
                row["hits"],
                "{} {} brackets",
                row["mode"],
                row["stage"]
            );
        };
        let retained = view.state().clone();
        check(&retained, before);
        let at = source.find('😀').unwrap();
        let edit = ChangeSet::single(Change::new(at..at + '😀'.len_utf8(), "名")).unwrap();
        view.update(Transaction::new(edit), (), |_| (None, ()))
            .unwrap();
        check(view.state(), after);
        check(&retained, before);
    }
}

#[test]
fn configured_fold_indent_and_bracket_queries_match_the_pinned_editor() {
    let rows: Vec<Value> = include_str!("fixtures/xml_configured_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (pairs, remainder) = rows.as_chunks::<2>();
    assert!(remainder.is_empty());
    for [before, after] in pairs {
        assert_eq!(before["stage"], "before");
        assert_eq!(after["stage"], "after");
        let source = before["source"].as_str().unwrap();
        let mut state = EditorState::with_extensions(
            source,
            configured(before["mode"].as_str().unwrap()).extension(),
        )
        .unwrap();
        check_state(&state, before);
        let retained = state.clone();
        let at = source.find('😀').unwrap();
        let edit = ChangeSet::single(Change::new(at..at + '😀'.len_utf8(), "名")).unwrap();
        state.update(Transaction::new(edit)).unwrap();
        check_state(&state, after);
        check_state(&retained, before);
    }
}
