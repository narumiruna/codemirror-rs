//! Changed range groups from @codemirror/state 6.7.6, in native byte offsets.

use std::ops::Range;

use codemirror_state::{ChangeDesc, Text};
use serde_json::{Value, json};

fn ranges_json(ranges: impl Iterator<Item = (Range<usize>, Range<usize>)>) -> Value {
    Value::Array(
        ranges
            .map(|(old, new)| json!([old.start, old.end, new.start, new.end]))
            .collect(),
    )
}

#[test]
fn changed_ranges_can_be_grouped_without_losing_section_boundaries() {
    for line in include_str!("fixtures/change_desc_range_groups.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        let before = Text::new(case["before"].as_str().unwrap());
        let after = Text::new(case["after"].as_str().unwrap());
        let desc = ChangeDesc::from_utf16_json(&case["sections"], &before, &after).unwrap();
        assert_eq!(
            ranges_json(desc.changed_ranges()),
            case["individual"],
            "individual: {}",
            case["id"]
        );
        assert_eq!(
            ranges_json(desc.changed_range_groups()),
            case["grouped"],
            "grouped: {}",
            case["id"]
        );
    }
}
