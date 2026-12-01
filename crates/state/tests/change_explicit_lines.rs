use codemirror_state::{
    Change, ChangePermission, ChangeSet, ChangeSpec, EditorState, Extension, Text, Transaction,
    change_filter,
};
use serde_json::{Value, json};

fn from_lines(value: &Value) -> Text {
    let lines: Vec<_> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    Text::from_lines(&lines)
}

fn create(text: Text, extension: Extension) -> EditorState {
    EditorState::create_from_text(text, None, extension).unwrap()
}

fn change(state: &EditorState, edit: &Value) -> ChangeSet {
    let pos = |index: usize| usize::try_from(edit[index].as_u64().unwrap()).unwrap();
    let insert = from_lines(&edit[2]);
    state
        .changes_from_specs(&[ChangeSpec::Text(pos(0)..pos(1), &insert)])
        .unwrap()
}

fn apply(set: &ChangeSet, source: &Text) -> Text {
    let mut text = source.clone();
    set.apply_to(&mut text).unwrap();
    text
}

#[test]
fn change_equality_distinguishes_whether_a_line_feed_can_join_a_carriage_return() {
    let raw = ChangeSet::single(Change::new(1..1, "\nb")).unwrap();
    let insert = Text::from_lines(&["", "b"]);
    let logical = ChangeSet::single(Change::from_text(1..1, insert)).unwrap();
    let source = Text::new("\r");
    assert_ne!(raw, logical);
    assert_eq!(apply(&raw, &source).to_lines(), ["", "b"]);
    assert_eq!(apply(&logical, &source).to_lines(), ["\r", "b"]);
}

#[test]
fn text_changes_retain_explicit_lines_through_transforms_and_dispatch() {
    for line in include_str!("fixtures/change_explicit_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let source = from_lines(&row["lines"]);
        let mut state = create(source.clone(), Extension::default());
        let base = change(&state, &row["edit"]);
        let wire = base.to_utf16_json(&source).unwrap();
        assert_eq!(wire, row["base"], "{name}: wire");
        let decoded = ChangeSet::from_utf16_json(&wire, &source).unwrap();
        assert_eq!(decoded, base, "{name}: roundtrip");
        assert_eq!(
            json!(apply(&decoded, &source).to_lines()),
            row["decoded"],
            "{name}"
        );

        let over = change(&state, &row["concurrent"]);
        state.update(Transaction::new(base.clone())).unwrap();
        assert_eq!(
            json!(state.text().to_lines()),
            row["result"],
            "{name}: dispatch"
        );
        let inverse = base.inverted(&source).unwrap();
        assert_eq!(
            inverse.to_utf16_json(state.text()).unwrap(),
            row["inverse"],
            "{name}"
        );
        assert_eq!(apply(&inverse, state.text()), source, "{name}: inverse");

        let composed = base
            .compose(&change(&state, &row["next"]), source.len())
            .unwrap();
        assert_eq!(
            composed.to_utf16_json(&source).unwrap(),
            row["compose"],
            "{name}"
        );
        assert_eq!(
            json!(apply(&composed, &source).to_lines()),
            row["composed"],
            "{name}"
        );

        let rebased = base.map(&over.desc(source.len()).unwrap(), false).unwrap();
        let over = apply(&over, &source);
        assert_eq!(rebased.to_utf16_json(&over).unwrap(), row["map"], "{name}");
        assert_eq!(
            json!(apply(&rebased, &over).to_lines()),
            row["mapped"],
            "{name}"
        );

        let [start, end]: [usize; 2] = serde_json::from_value(row["protect"].clone()).unwrap();
        let state = create(
            source.clone(),
            change_filter(move |_, _| {
                ChangePermission::Protect(std::iter::once(start..end).collect())
            }),
        );
        let transaction = state.filter_transaction(Transaction::new(base)).unwrap();
        assert_eq!(
            transaction.changes().to_utf16_json(&source).unwrap(),
            row["filter"],
            "{name}"
        );
        assert_eq!(
            json!(apply(transaction.changes(), &source).to_lines()),
            row["filtered"],
            "{name}"
        );
    }
}
