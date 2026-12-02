//! Replay a stock Python body mounted by YAML frontmatter.

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, LINE_SEPARATOR, TAB_SIZE, Text,
    Transaction,
    language::{
        INDENT_UNIT, IndentOptions, IndentStyle,
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        get_indentation,
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::{NativeLanguage, NativeSyntax},
};
use serde_json::{Value, json};

fn check(
    states: &[EditorState],
    mounted: &YamlFrontmatterDocument,
    expected: &Value,
    case: &str,
    failures: &mut Vec<String>,
) {
    let state = &states[0];
    let mut compare = |label: &str, actual: Value, want: &Value| {
        if &actual != want {
            failures.push(format!("{case}: {label}: expected {want}, got {actual}"));
        }
    };
    let NativeSyntax::Python(python) = mounted.body() else {
        panic!("{case}: expected a Python mount");
    };
    let body = mounted.body_range();
    compare("body", json!([body.start, body.end]), &expected["body"]);
    assert_eq!(
        python.text(),
        &state.text().slice_owned(body.clone()).unwrap()
    );
    assert!(!python.is_recovered(), "{case}");
    let nodes = python
        .nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            let range = node.range();
            (
                node.name(),
                body.start + range.start,
                body.start + range.end,
                depth,
            )
        })
        .collect::<Vec<_>>();
    compare("tree", json!(nodes), &expected["nodes"]);
    let lines = (1..=state.text().line_count())
        .map(|number| {
            let line = state.text().line(number).unwrap().range;
            let indent =
                get_indentation(state, line.start, IndentOptions::default(), None).unwrap();
            let fold = foldable_in_state(state, line.start, line.end).map(|r| [r.start, r.end]);
            (line.start, line.end, indent, fold)
        })
        .collect::<Vec<_>>();
    compare(
        "line geometry, indentation and folds",
        json!(lines),
        &expected["lines"],
    );
    for probe in expected["brackets"].as_array().unwrap() {
        let (index, at, matched, ranges): (usize, usize, bool, Vec<[usize; 2]>) =
            serde_json::from_value(probe.clone()).unwrap();
        let mut state = states[index].clone();
        state
            .set_selection(EditorSelection::single(at, at))
            .unwrap();
        let mut marks = state_bracket_matches(&state)
            .unwrap()
            .into_iter()
            .flat_map(|hit| {
                [Some(hit.start), hit.end]
                    .into_iter()
                    .flatten()
                    .map(move |range| (hit.matched, [range.start, range.end]))
            })
            .collect::<Vec<_>>();
        marks.sort_unstable();
        compare(
            &format!("brackets (config {index}) at {at}"),
            json!(marks),
            &json!(
                ranges
                    .into_iter()
                    .map(|range| (matched, range))
                    .collect::<Vec<_>>()
            ),
        );
    }
}

#[test]
fn python_frontmatter_replays_stored_and_raw_line_geometry() {
    let field =
        YamlFrontmatterLanguage::new(NativeLanguage::Python).state_field(Extension::default());
    let snapshot = |state: &EditorState| state.context().field(&field).unwrap().unwrap();
    let mut failures = Vec::new();
    for row in include_str!("fixtures/python_frontmatter_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let stored = row["input"].is_array();
        let text = if let Some(lines) = row["input"].as_array() {
            let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
            Text::from_lines(&lines)
        } else {
            Text::new(row["input"].as_str().unwrap())
        };
        let open = |text: &Text| {
            [
                BracketMatchingOptions::default(),
                BracketMatchingOptions {
                    max_scan_distance: Some(1),
                    ..Default::default()
                },
                BracketMatchingOptions {
                    brackets: Some("\t\r".into()),
                    ..Default::default()
                },
            ]
            .map(|options| {
                let separator = if stored {
                    LINE_SEPARATOR.of("||".into())
                } else {
                    Extension::default()
                };
                EditorState::create_from_text(
                    text.clone(),
                    None,
                    Extension::group([
                        field.extension(),
                        bracket_matching(options),
                        separator,
                        TAB_SIZE.of(4.try_into().unwrap()),
                        INDENT_UNIT.of(IndentStyle::parse("    ").unwrap()),
                    ]),
                )
                .unwrap()
            })
        };
        let mut states = open(&text);
        let retained = states.clone();
        let check_states =
            |states: &[EditorState], expected: &Value, case: &str, failures: &mut Vec<String>| {
                let mounted = snapshot(&states[0]);
                check(
                    states,
                    mounted.as_ref().as_ref().unwrap(),
                    expected,
                    case,
                    failures,
                );
            };
        check_states(&states, &row["before"], name, &mut failures);
        for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(step["change"].clone()).unwrap();
            let transaction =
                Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap());
            for state in &mut states {
                state.update(transaction.clone()).unwrap();
            }
            check_states(
                &states,
                &step["after"],
                &format!("{name} edit {i}"),
                &mut failures,
            );
            check_states(
                &open(states[0].text()),
                &step["after"],
                &format!("{name} fresh {i}"),
                &mut failures,
            );
        }
        check_states(
            &retained,
            &row["before"],
            &format!("{name} retained"),
            &mut failures,
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
