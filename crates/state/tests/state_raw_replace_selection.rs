use codemirror_state::{
    ALLOW_MULTIPLE_SELECTIONS, Assoc, EditorSelection, EditorState, Extension, LINE_SEPARATOR,
};
use serde_json::{Value, json};

fn observe(selection: &EditorSelection) -> Value {
    let ranges: Vec<_> = selection
        .ranges()
        .iter()
        .map(|range| {
            let assoc = match range.assoc() {
                Some(Assoc::Before) => -1,
                None => 0,
                Some(Assoc::After) => 1,
            };
            json!([range.anchor(), range.head(), assoc])
        })
        .collect();
    json!({"main": selection.main_index(), "ranges": ranges})
}

fn check_cases(parsed: bool) {
    for line in include_str!("fixtures/state_raw_replace_selection.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let (id, source, insert) = (
            row["id"].as_str().unwrap(),
            row["source"].as_str().unwrap(),
            row["insert"].as_str().unwrap(),
        );
        let ranges: Vec<[usize; 2]> = serde_json::from_value(row["inputs"].clone()).unwrap();
        let main = serde_json::from_value(row["main"].clone()).unwrap();
        let selection = EditorSelection::new(
            ranges
                .into_iter()
                .map(|[anchor, head]| EditorSelection::range(anchor, head, None, None, None))
                .collect(),
            main,
        )
        .unwrap();
        let extension = Extension::group(
            std::iter::once(ALLOW_MULTIPLE_SELECTIONS.of(true)).chain(
                row["separator"]
                    .as_str()
                    .map(|separator| LINE_SEPARATOR.of(separator.to_owned())),
            ),
        );
        let mut state = EditorState::create(source, Some(selection), extension).unwrap();
        let transaction = if parsed {
            state.replace_selection_parsed(insert)
        } else {
            state.replace_selection(insert)
        }
        .unwrap();
        let planned = observe(transaction.selection().unwrap());
        state.update(transaction).unwrap();
        let expected = &row["results"][usize::from(parsed)];
        assert_eq!(state.text().as_str(), expected["doc"], "{id}: document");
        assert_eq!(planned, expected["planned"], "{id}: planned selection");
        assert_eq!(
            observe(state.selection()),
            expected["applied"],
            "{id}: applied selection"
        );
    }
}

#[test]
fn raw_replacement_matches_pinned_text_replacement() {
    check_cases(false);
}

#[test]
fn parsed_replacement_matches_pinned_string_replacement() {
    check_cases(true);
}
