use codemirror_state::utf16::{ChangeSet, Text};
use serde_json::{Value, json};

#[test]
fn iter_changes_preserves_exact_unit_ranges_and_inserted_lines() {
    for record in include_str!("fixtures/unit_change_groups.jsonl").lines() {
        let row: Value = serde_json::from_str(record).unwrap();
        let set = ChangeSet::from_json(row["wire"].as_str().unwrap()).unwrap();
        let before = Text::from_json(row["before"].as_str().unwrap()).unwrap();
        for (individual, name) in [(false, "grouped"), (true, "individual")] {
            let rows = set
                .iter_changes(individual)
                .map(|(a, b, insert)| json!([a.start, a.end, b.start, b.end, insert.to_json()]))
                .collect::<Vec<_>>();
            assert_eq!(json!(rows), row[name], "{}: {name}", row["name"]);
        }
        assert_eq!(
            set.apply(&before).unwrap().to_json(),
            row["after"].as_str().unwrap(),
            "{}: applied text",
            row["name"]
        );
    }
}
