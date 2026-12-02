//! Replay Python syntax and services in segmented Markdown fences.

use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text,
    Transaction,
    language::{
        brackets::{BracketMatchingOptions, bracket_matching, state_bracket_matches},
        fold::foldable_in_state,
        markdown::{
            MarkdownNodeKind, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
        },
    },
    language_data::{NativeLanguage, NativeSyntax},
};
use serde_json::{Value, json};

fn check(
    states: &[EditorState],
    expected: &Value,
    fold_lines: bool,
    case: &str,
    failures: &mut Vec<String>,
) {
    let state = &states[0];
    let mut compare = |label: &str, actual: Value, want: &Value| {
        if &actual != want {
            failures.push(format!("{case}: {label}: expected {want}, got {actual}"));
        }
    };
    let snapshot = markdown_snapshot(state).unwrap();
    let NativeSyntax::Markdown(host) = snapshot.syntax() else {
        panic!("expected Markdown")
    };
    let fence = host
        .nodes()
        .find(|node| node.kind() == MarkdownNodeKind::FencedCode)
        .unwrap();
    assert_eq!(
        snapshot
            .published_markdown_code_parser(&fence.range())
            .unwrap()
            .language(),
        NativeLanguage::Python,
        "{case}"
    );
    let mounts = host
        .mounts(|name| (name == "python").then_some(NativeLanguage::Python))
        .collect::<Vec<_>>();
    let [mount] = mounts.as_slice() else {
        panic!("{case}: expected one Python mount")
    };
    let NativeSyntax::Python(python) = mount.syntax() else {
        panic!("expected Python")
    };
    let regions = mount.source_ranges().collect::<Vec<_>>();
    let project = |mut offset: usize, end: bool| {
        for range in &regions {
            if offset < range.len() || (end && offset == range.len()) {
                return range.start + offset;
            }
            offset -= range.len();
        }
        assert_eq!(offset, 0);
        regions.last().unwrap().end
    };
    compare(
        "regions",
        json!(regions.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>()),
        &expected["regions"],
    );
    let nodes = python
        .nodes()
        .map(|node| {
            let depth = std::iter::successors(node.parent(), |parent| parent.parent()).count();
            let range = node.range();
            (
                node.name(),
                project(range.start, false),
                project(range.end, !range.is_empty()),
                depth,
            )
        })
        .collect::<Vec<_>>();
    compare("tree", json!(nodes), &expected["nodes"]);
    let paint = snapshot
        .highlights(0..state.text().len())
        .unwrap()
        .into_iter()
        .filter_map(|span| {
            let tag = span
                .tags
                .iter()
                .find(|tag| matches!(tag.name(), "string" | "lineComment"))?;
            Some(json!([span.range.start, span.range.end, tag.name()]))
        })
        .collect::<Vec<_>>();
    compare("highlights", json!(paint), &expected["paint"]);
    if fold_lines {
        for line in expected["folds"].as_array().unwrap() {
            let start = line[0].as_u64().unwrap() as usize;
            let end = line[1].as_u64().unwrap() as usize;
            let fold = foldable_in_state(state, start, end).map(|r| [r.start, r.end]);
            compare(&format!("fold at {start}..{end}"), json!(fold), &line[2]);
        }
    }
    for probe in expected["brackets"].as_array().unwrap() {
        let (index, at, want): (usize, usize, Value) =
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
            &want,
        );
    }
}

fn fixture() -> impl Iterator<Item = Value> {
    include_str!("fixtures/python_markdown_mount_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn open(text: &Text, policy: Extension) -> [EditorState; 3] {
    let host = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            default_code_language: Some(NativeLanguage::Python),
            ..Default::default()
        },
    );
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
        EditorState::create_from_text(
            text.clone(),
            None,
            Extension::group([host.clone(), bracket_matching(options), policy.clone()]),
        )
        .unwrap()
    })
}

#[test]
fn python_markdown_mounts_replay_pinned_syntax_and_services() {
    let mut failures = Vec::new();
    for row in fixture() {
        let name = row["name"].as_str().unwrap();
        let separator = row["separator"].as_str();
        // Also replay physical CRLF with explicit LF lines. Its CR is content
        // in both variants, but only indexed Text keeps that CR in line queries.
        for indexed in [false, true]
            .into_iter()
            .filter(|&indexed| !indexed || separator == Some("\n"))
        {
            let text = if let Some(lines) = row["input"].as_array() {
                Text::from_lines(
                    &lines
                        .iter()
                        .map(|line| line.as_str().unwrap())
                        .collect::<Vec<_>>(),
                )
            } else {
                let input = row["input"].as_str().unwrap();
                if indexed {
                    Text::from_lines(&input.split('\n').collect::<Vec<_>>())
                } else {
                    Text::new(input)
                }
            };
            let policy = separator.map_or_else(Extension::default, |s| LINE_SEPARATOR.of(s.into()));
            let mut states = open(&text, policy.clone());
            let retained = states.clone();
            let fold_lines = separator != Some("\n") || indexed;
            let case = format!("{name} (indexed={indexed})");
            check(&states, &row["before"], fold_lines, &case, &mut failures);
            for (i, step) in row["steps"].as_array().unwrap().iter().enumerate() {
                let (from, to, insert): (usize, usize, String) =
                    serde_json::from_value(step["change"].clone()).unwrap();
                let transaction =
                    Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap());
                for state in &mut states {
                    state.update(transaction.clone()).unwrap();
                }
                check(
                    &states,
                    &step["after"],
                    fold_lines,
                    &format!("{case}, edit {i}"),
                    &mut failures,
                );
                check(
                    &open(states[0].text(), policy.clone()),
                    &step["after"],
                    fold_lines,
                    &format!("{case}, fresh {i}"),
                    &mut failures,
                );
            }
            check(
                &retained,
                &row["before"],
                fold_lines,
                &format!("{case}, retained"),
                &mut failures,
            );
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn changing_explicit_separator_rebuilds_python_mounts_but_not_retained_states() {
    let default = fixture()
        .find(|row| row["name"] == "quoted default CRLF")
        .unwrap();
    let explicit = fixture()
        .find(|row| row["name"] == "quoted explicit LF with CRLF")
        .unwrap();
    assert_eq!(default["input"], explicit["input"]);
    let text = Text::new(default["input"].as_str().unwrap());
    let slot = Compartment::new();
    let mut states = open(&text, slot.of(LINE_SEPARATOR.of("||".into())));
    let retained = states.clone();
    let mut failures = Vec::new();
    for (separator, expected) in [("\n", &explicit["before"]), ("||", &default["before"])] {
        let tx = Transaction::default()
            .with_effects([slot.reconfigure(LINE_SEPARATOR.of(separator.into()))]);
        for state in &mut states {
            state.update(tx.clone()).unwrap();
        }
        check(
            &states,
            expected,
            separator != "\n",
            &format!("reconfigured to {separator:?}"),
            &mut failures,
        );
    }
    check(
        &retained,
        &default["before"],
        true,
        "retained custom separator",
        &mut failures,
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
