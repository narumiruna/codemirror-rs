use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use codemirror_rs::{
    language::{
        go::go_syntax_utf16,
        lezer::{LrUnitFold, NodePropSource, SyntaxTree, UNIT_FOLD},
        lezer_grammar::lezer_syntax_utf16,
        wast::wast_syntax_utf16,
    },
    language_data::{go_language, json_language, lezer_language, wast_language},
    utf16::{
        ChangeSpec, Compartment, EditorSelection, EditorState, Extension, Precedence, Text,
        TextInput, TransactionChanges, TransactionSpec, language::foldable,
    },
};
use serde_json::Value;

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/unit_lr_folding.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn text(row: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn range([from, to]: [usize; 2]) -> Range<usize> {
    from..to
}

fn check_folds(state: &EditorState, row: &Value, key: &str) {
    let queries: Vec<[usize; 2]> = serde_json::from_value(row["queries"].clone()).unwrap();
    let folds: Vec<Option<[usize; 2]>> = serde_json::from_value(row[key].clone()).unwrap();
    assert_eq!(queries.len(), folds.len());
    for (i, (query, fold)) in queries.into_iter().zip(folds).enumerate() {
        let line = range(query);
        if let Some(stored) = state.text().line(i + 1) {
            assert_eq!(line, stored.range);
        }
        assert_eq!(
            foldable(state, line.clone()),
            fold.map(range),
            "{}: {key} at {line:?}",
            row["name"],
        );
    }
}

fn check_tree(tree: &SyntaxTree, text: &Text, row: &Value) {
    assert_eq!(tree.root().range(), 0..text.len());
    if let Some(expected) = row["unfinished"].as_array() {
        let name = expected[0].as_str().unwrap();
        let term = expected[1].as_u64().unwrap();
        let offsets: Vec<usize> = expected[2..]
            .iter()
            .map(|n| n.as_u64().unwrap() as usize)
            .collect();
        let mut pending = vec![tree.root()];
        while let Some(node) = pending.pop() {
            if node.name() == name {
                assert_eq!(u64::from(node.term()), term);
                assert_eq!(node.range(), offsets[0]..offsets[1]);
                let last = node.children().next_back().unwrap();
                assert!(last.is_error());
                assert_eq!(last.range(), offsets[2]..offsets[3]);
                return;
            }
            pending.extend(node.children());
        }
        panic!("missing unfinished {name}");
    }
}

#[test]
fn stock_folds_match_pinned_full_utf16_syntax() {
    for row in fixtures() {
        let text = text(&row);
        let language = row["language"].as_str().unwrap();
        let extension = match language {
            "Go" => go_language().utf16_extension(),
            "Lezer" => lezer_language().utf16_extension(),
            "Wast" => wast_language().utf16_extension(),
            _ => panic!("unexpected language: {language}"),
        };
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            extension,
        )
        .unwrap();
        match language {
            "Go" => check_tree(
                go_syntax_utf16(&state).unwrap().unwrap().tree(),
                &text,
                &row,
            ),
            "Lezer" => check_tree(
                lezer_syntax_utf16(&state).unwrap().unwrap().tree(),
                &text,
                &row,
            ),
            "Wast" => check_tree(
                wast_syntax_utf16(&state).unwrap().unwrap().tree(),
                &text,
                &row,
            ),
            _ => unreachable!(),
        }
        check_folds(&state, &row, "stock");
        if row.get("repaired").is_some() {
            let end = state.text().len();
            let closer: Vec<_> = row["closer"].as_str().unwrap().encode_utf16().collect();
            let suffix = Text::from_lines(&[&[], &closer]).unwrap();
            let changes = [ChangeSpec {
                range: end..end,
                insert: TextInput::Text(&suffix),
            }];
            let repaired = state
                .resolve_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Specs(&changes)),
                    ..Default::default()
                }])
                .unwrap()
                .apply(&state)
                .unwrap()
                .state;
            let expected: Option<[usize; 2]> =
                serde_json::from_value(row["repaired"].clone()).unwrap();
            assert_eq!(
                foldable(&repaired, repaired.text().line(1).unwrap().range),
                expected.map(range)
            );
            check_folds(&state, &row, "stock");
        }
    }
}

#[test]
fn configured_folds_use_only_the_winning_rows_and_keep_old_states() {
    for row in fixtures().filter(|row| row.get("configured").is_some()) {
        let language = row["language"].as_str().unwrap();
        let (rule, other) = match language {
            "Go" => ("Block", lezer_language().utf16_extension()),
            "Lezer" => ("Body", go_language().utf16_extension()),
            "Wast" => ("App", go_language().utf16_extension()),
            _ => panic!("unexpected language: {language}"),
        };
        let configure = |sources: &[NodePropSource]| match language {
            "Go" => go_language().with_node_props(sources).utf16_extension(),
            "Lezer" => lezer_language().with_node_props(sources).utf16_extension(),
            "Wast" => wast_language().with_node_props(sources).utf16_extension(),
            _ => unreachable!(),
        };
        let stock = configure(&[]);
        let slot = Compartment::new();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&text(&row)),
            EditorSelection::single(0, 0),
            slot.of(Extension::group([stock.clone(), other.clone()])),
        )
        .unwrap();
        let reconfigure = |state: &EditorState, ext| {
            state
                .resolve_transaction(&[TransactionSpec {
                    effects: &[slot.reconfigure(ext)],
                    ..Default::default()
                }])
                .unwrap()
                .apply(state)
                .unwrap()
                .state
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let record = calls.clone();
        let replacement: LrUnitFold = Arc::new(move |node, state| {
            record.fetch_add(1, Ordering::Relaxed);
            assert_eq!(node.node_type().unwrap().name(), rule);
            let opener = node.children().next().unwrap();
            assert_eq!(opener.name(), if rule == "App" { "(" } else { "{" });
            let line = state.text().line(2)?.range;
            let from = line.start;
            let index = state
                .text()
                .iter_units(line)
                .ok()?
                .position(|unit| unit == 0xd83e)?;
            Some(opener.range().end..from + index + 1)
        });
        let poison: LrUnitFold = Arc::new(|_, _| panic!("overridden fold callback ran"));
        let original = || {
            let poison = poison.clone();
            UNIT_FOLD.add(move |row| (row.name() == rule).then(|| Some(poison.clone())))
        };
        let configured = configure(&[
            original(),
            UNIT_FOLD.add(move |row| (row.name() == rule).then(|| Some(replacement.clone()))),
        ]);
        let configured_state = reconfigure(
            &state,
            Extension::group([
                stock.clone(),
                other.clone(),
                configured.clone(),
                configured.with_precedence(Precedence::High),
            ]),
        );
        check_folds(&configured_state, &row, "configured");
        calls.store(0, Ordering::Relaxed);
        assert!(foldable(&configured_state, state.text().line(1).unwrap().range).is_some());
        assert_eq!(
            calls.load(Ordering::Relaxed),
            2,
            "one call per eligible ancestor"
        );

        let removed = configure(&[
            original(),
            UNIT_FOLD.add(move |row| (row.name() == rule).then_some(None)),
        ]);
        let removed_state =
            reconfigure(&configured_state, Extension::group([removed, stock, other]));
        check_folds(&removed_state, &row, "removed");
        let json_state = reconfigure(
            &configured_state,
            Extension::group([json_language().utf16_extension(), configure(&[])]),
        );
        assert!(go_syntax_utf16(&json_state).unwrap().is_none());
        assert!(lezer_syntax_utf16(&json_state).unwrap().is_none());
        assert!(wast_syntax_utf16(&json_state).unwrap().is_none());
        check_folds(&configured_state, &row, "configured");
        check_folds(&state, &row, "stock");
    }
}
