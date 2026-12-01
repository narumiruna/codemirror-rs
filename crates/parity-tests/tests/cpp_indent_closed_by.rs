use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Transaction,
    language::{IndentOptions, get_indentation, lezer::CLOSED_BY},
    language_data::cpp_language,
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

fn check(state: &EditorState, queries: &Value, name: &str, stage: &str) {
    for query in queries.as_array().unwrap() {
        let at = byte(&query["at"]);
        let actual = [(false, false), (true, false), (true, true)].map(|(sim, double)| {
            let options = IndentOptions {
                simulate_break: sim.then_some(at),
                simulate_double_break: double,
                ..Default::default()
            };
            get_indentation(state, at, options, None).unwrap()
        });
        assert_eq!(
            json!(actual),
            query["columns"],
            "{name}, {stage}, byte {at}"
        );
    }
}

fn check_case(row: &Value) {
    let name = row["name"].as_str().unwrap();
    let source = row["source"].as_str().unwrap();
    let term = byte(&row["term"]);
    let closers = serde_json::from_value::<Vec<String>>(row["closers"].clone()).unwrap();
    let stock = cpp_language();
    let configured = stock.with_node_props(&[
        CLOSED_BY.add(move |ty| (usize::from(ty.term()) == term).then(|| closers.clone()))
    ]);
    let compartment = Compartment::new();
    let mut state =
        EditorState::with_extensions(source, compartment.of(stock.extension())).unwrap();
    let original = state.clone();
    check(&state, &row["before"], name, "stock");

    state
        .update(
            Transaction::default().with_effects([compartment.reconfigure(configured.extension())]),
        )
        .unwrap();
    let retained = state.clone();
    check(&state, &row["configured"], name, "configured");

    let [from, to, insert] = row["edit"].as_array().unwrap().as_slice() else {
        panic!("expected an edit");
    };
    let change = Change::new(byte(from)..byte(to), insert.as_str().unwrap());
    state
        .update(Transaction::new(ChangeSet::single(change).unwrap()))
        .unwrap();
    assert_eq!(state.text().as_str(), row["editedSource"].as_str().unwrap());
    check(&state, &row["edited"], name, "edited");

    state
        .update(Transaction::default().with_effects([compartment.reconfigure(stock.extension())]))
        .unwrap();
    check(&state, &row["reset"], name, "restored");
    check(&retained, &row["configured"], name, "retained configured");
    check(&original, &row["before"], name, "retained stock");
}

fn fixtures() -> impl Iterator<Item = Value> {
    include_str!("fixtures/cpp_indent_closed_by.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn configured_paren_closers_drive_cpp_indentation() {
    for row in fixtures().filter(|row| row["term"] == 13) {
        check_case(&row);
    }
}

#[test]
fn new_template_roles_enable_cpp_delimiter_indentation() {
    check_case(&fixtures().find(|row| row["term"] == 33).unwrap());
}

#[test]
fn explicit_cpp_block_rule_takes_precedence_over_delimiter_roles() {
    check_case(&fixtures().find(|row| row["term"] == 51).unwrap());
}
