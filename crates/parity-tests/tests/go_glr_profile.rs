use std::{ops::Range, sync::Arc};

use codemirror_rs::{
    Change, ChangeSet, ConfigurationError, EditError, EditorSelection, EditorState, Extension,
    Text, Transaction,
    language::{
        INDENT_UNIT, IndentStyle,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        go::{GoDocument, GoNode},
        lezer::{LrStateExt, ParseError, SyntaxNode, SyntaxTree},
    },
    language_data::{NativeLanguage, NativeSyntax, attached_language_snapshot, go_language},
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

const GO: NativeLanguage = NativeLanguage::Go;

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/go_glr_profile.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn rows<N: Copy>(
    root: N,
    source: &str,
    span: impl Fn(N) -> Range<usize>,
    term: impl Fn(N) -> u16,
    children: impl Fn(N) -> Vec<N>,
) -> Value {
    assert_eq!(span(root), 0..source.len());
    let mut pending = vec![(root, 0)];
    let mut rows = Vec::new();
    while let Some((node, depth)) = pending.pop() {
        let range = span(node);
        assert!(source.get(range.clone()).is_some(), "{range:?}");
        let term = term(node);
        assert_ne!(term, 0, "unexpected error node at {range:?}");
        rows.push((depth, term, range.start, range.end));
        pending.extend(children(node).into_iter().rev().map(|n| (n, depth + 1)));
    }
    json!(rows)
}

fn tree_rows(tree: &SyntaxTree, source: &str) -> Value {
    rows(
        tree.root(),
        source,
        SyntaxNode::range,
        SyntaxNode::term,
        |n| n.children().collect(),
    )
}

fn doc_rows(doc: &GoDocument) -> Value {
    assert!(!doc.is_recovered());
    rows(
        doc.root(),
        doc.text().as_str(),
        GoNode::range,
        GoNode::term,
        |n| n.children().collect(),
    )
}

#[test]
fn valid_ambiguities_match_the_pinned_raw_trees() {
    for strict in [false, true] {
        let language = go_language().configure(Some(strict), None);
        for row in fixtures() {
            let (source, expected) = if row["after"].is_null() {
                (row["source"].as_str().unwrap(), &row["rows"])
            } else {
                (row["after"].as_str().unwrap(), &row["rawAfter"])
            };
            let tree = language
                .parse(source)
                .unwrap_or_else(|error| panic!("{} strict={strict}: {error:?}", row["name"]));
            assert_eq!(
                tree_rows(&tree, source),
                *expected,
                "{} strict={strict}",
                row["name"]
            );
            // ASCII fixtures have the same byte and UTF-16 ranges.
            if source.is_ascii() {
                let units: Vec<_> = source.encode_utf16().collect();
                let tree = language.parse_utf16(&units).unwrap_or_else(|error| {
                    panic!("{} UTF-16 strict={strict}: {error:?}", row["name"])
                });
                assert_eq!(
                    tree_rows(&tree, source),
                    *expected,
                    "{} UTF-16 strict={strict}",
                    row["name"]
                );
            }
        }
    }
}

#[test]
fn valid_ambiguities_match_the_pinned_attached_trees() {
    for strict in [false, true] {
        let language = go_language().configure(Some(strict), None);
        for row in fixtures().filter(|row| row["after"].is_null()) {
            let source = row["source"].as_str().unwrap();
            let state = EditorState::with_extensions(source, language.extension()).unwrap();
            assert_eq!(
                state_rows(&state),
                row["rows"],
                "{} strict={strict}",
                row["name"]
            );
        }
    }
}

#[test]
fn valid_ambiguities_match_the_pinned_viewport_trees_in_small_steps() {
    for strict in [false, true] {
        let language = go_language().configure(Some(strict), None);
        for row in fixtures() {
            let (source, expected) = if row["after"].is_null() {
                (row["source"].as_str().unwrap(), &row["rows"])
            } else {
                (row["after"].as_str().unwrap(), &row["next"]["rows"])
            };
            let mut job = language.parse_job(Text::new(source));
            let output = (0..source.len() + 1)
                .find_map(|_| {
                    let step = job.advance(source.len(), 1).unwrap_or_else(|error| {
                        panic!("{} strict={strict}: {error:?}", row["name"])
                    });
                    assert!(step.rounds <= 1);
                    step.output
                })
                .expect("parse should finish in bounded rounds");
            assert!(output.complete);
            assert_eq!(output.parsed_to, source.len());
            assert_eq!(
                tree_rows(&output.tree, source),
                *expected,
                "{} strict={strict}",
                row["name"]
            );
        }
    }
}

fn state_rows(state: &EditorState) -> Value {
    if let Some(snapshot) = attached_language_snapshot(state) {
        let NativeSyntax::Go(doc) = snapshot.syntax() else {
            panic!("expected Go syntax")
        };
        doc_rows(doc)
    } else {
        let output = state.lr_syntax_tree(GO, state.text().len()).unwrap();
        assert!(output.complete);
        tree_rows(&output.tree, state.text().as_str())
    }
}

fn services(state: &EditorState, expected: &Value) -> Value {
    let indent_at = byte(&expected["indent"][0]);
    let indent = get_indentation(state, indent_at, Default::default(), None).unwrap();
    let fold = &expected["fold"];
    let folded = foldable_in_state(state, byte(&fold[0]), byte(&fold[1]));
    let at = byte(&expected["bracket"][0]);
    let mut selected = state.clone();
    selected
        .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
        .unwrap();
    let brackets = state_bracket_matches(&selected).unwrap();
    let bracket = brackets.first().map(|hit| {
        assert!(hit.matched);
        json!([
            at,
            [hit.start.start, hit.start.end],
            hit.end.clone().map(|r| [r.start, r.end])
        ])
    });
    json!({"rows": state_rows(state), "indent": [indent_at, indent],
        "fold": [fold[0], fold[1], folded.map(|r| [r.start, r.end])], "bracket": bracket})
}

#[test]
fn edits_replay_pinned_services_from_attached_and_published_syntax() {
    let row = fixtures()
        .find(|row| row["name"] == "service edit")
        .unwrap();
    let source = row["source"].as_str().unwrap();
    let after = row["after"].as_str().unwrap();
    let edit = &row["edit"];
    let at = byte(&edit[0]);
    let change =
        |range, insert| Transaction::new(ChangeSet::single(Change::new(range, insert)).unwrap());
    let grow = || change(at..byte(&edit[1]), edit[2].as_str().unwrap());
    for strict in [false, true] {
        let language = go_language().configure(Some(strict), None);
        let create = |extension| {
            EditorState::with_extensions(
                source,
                Extension::group([
                    extension,
                    INDENT_UNIT.of(IndentStyle::parse("  ").unwrap()),
                    bracket_matching(BracketMatchingOptions::default()),
                ]),
            )
            .unwrap()
        };
        let mut state = create(language.extension());
        let retained = state.clone();
        assert_eq!(services(&state, &row["before"]), row["before"]);
        state.update(grow()).unwrap();
        assert_eq!(state.text().as_str(), after);
        assert_eq!(services(&state, &row["next"]), row["next"]);
        assert_eq!(services(&retained, &row["before"]), row["before"]);
        if strict {
            let snapshot = attached_language_snapshot(&state).unwrap();
            assert!(matches!(
                state.update(change(at..at, "@")),
                Err(EditError::Configuration(ConfigurationError::StrictSyntax(
                    ParseError::UnexpectedToken { .. }
                )))
            ));
            assert_eq!(state.text().as_str(), after);
            assert!(Arc::ptr_eq(
                &snapshot,
                &attached_language_snapshot(&state).unwrap()
            ));
        }

        let mut view = EditorView::<()>::new(create(language.viewport_extension()));
        assert!(view.force_lr_parsing(GO, source.len(), 500).unwrap());
        let retained = view.state().clone();
        view.update(grow(), (), |_| (None, ())).unwrap();
        assert!(view.force_lr_parsing(GO, after.len(), 500).unwrap());
        assert_eq!(view.state().text().as_str(), after);
        assert_eq!(services(view.state(), &row["next"]), row["next"]);
        assert_eq!(services(&retained, &row["before"]), row["before"]);
    }
}
