use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{IndentOptions, fold::foldable_in_state, get_indentation},
    language_data::{NativeSyntax, attached_language_snapshot, cpp_language, go_language},
};
use serde_json::{Value, json};

fn check(state: &EditorState, expected: &Value, label: &str) {
    assert_eq!(state.text().as_str(), expected["text"], "text: {label}");
    let snapshot = attached_language_snapshot(state).unwrap();
    macro_rules! capture {
        ($doc:ident) => {{
            assert!(!$doc.is_recovered(), "recovery: {label}");
            let nodes = $doc
                .nodes()
                .map(|node| {
                    let range = node.range();
                    let depth =
                        std::iter::successors(node.parent(), |parent| parent.parent()).count();
                    let ty = node.node_type();
                    json!([depth, ty.term(), ty.name(), range.start, range.end])
                })
                .collect::<Vec<_>>();
            (nodes, $doc.syntax_lines())
        }};
    }
    let (nodes, lines) = match snapshot.syntax() {
        NativeSyntax::Cpp(doc) => capture!(doc),
        NativeSyntax::Go(doc) => capture!(doc),
        _ => unreachable!(),
    };
    assert_eq!(json!(nodes), expected["nodes"], "tree: {label}");
    assert_eq!(lines, state.text(), "stored lines: {label}");
    let lines: Vec<_> = (1..=lines.line_count())
        .map(|number| {
            let line = lines.line(number).unwrap();
            let (from, to) = (line.range.start, line.range.end);
            let indent = |at| get_indentation(state, at, IndentOptions::default(), None).unwrap();
            let fold = foldable_in_state(state, from, to).map(|range| [range.start, range.end]);
            json!([from, to, line.text, indent(from), indent(to), fold])
        })
        .collect();
    assert_eq!(json!(lines), expected["lines"], "line services: {label}");
}

fn check_case(name: &str, strict: bool) {
    let row = include_str!("fixtures/cpp_go_explicit_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["name"] == name)
        .unwrap();
    let extension = match name {
        "cpp" => cpp_language().configure(Some(strict), None).extension(),
        "go" => go_language().configure(Some(strict), None).extension(),
        _ => unreachable!(),
    };
    let slot = Compartment::new();
    let policy = slot.of(LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()));
    let mut state = EditorState::create(
        row["source"].as_str().unwrap(),
        None,
        Extension::group([policy, extension]),
    )
    .unwrap();
    let retained = state.clone();
    check(&state, &row["before"], "initial explicit separator");

    let (at, insert): (usize, String) = serde_json::from_value(row["edit"].clone()).unwrap();
    let change = ChangeSet::single(Change::new(at..at, insert)).unwrap();
    state.update(Transaction::new(change)).unwrap();
    check(&state, &row["after"], "edit just before a stored break");

    state
        .update(Transaction::default().with_effects([slot.reconfigure(Extension::default())]))
        .unwrap();
    check(&state, &row["after"], "remove the separator facet");
    check(&retained, &row["before"], "retained snapshot");
}

#[test]
fn cpp_non_strict_keeps_stored_lines() {
    check_case("cpp", false);
}

#[test]
fn cpp_strict_keeps_stored_lines() {
    check_case("cpp", true);
}

#[test]
fn go_non_strict_keeps_stored_lines() {
    check_case("go", false);
}

#[test]
fn go_strict_keeps_stored_lines() {
    check_case("go", true);
}
