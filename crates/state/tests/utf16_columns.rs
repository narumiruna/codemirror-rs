use std::num::NonZeroUsize;

use codemirror_state::utf16::{count_column, find_column};
use serde_json::Value;

#[test]
fn count_and_find_columns_match_pinned_utf16_offsets() {
    for line in include_str!("fixtures/utf16_columns.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let text: Vec<u16> = serde_json::from_value(row["text"].clone()).unwrap();
        let tab_size: NonZeroUsize = serde_json::from_value(row["tabSize"].clone()).unwrap();
        let counts: Vec<usize> = serde_json::from_value(row["count"].clone()).unwrap();
        for (at, expected) in counts.into_iter().enumerate() {
            assert_eq!(
                count_column(&text, tab_size, at),
                expected,
                "{text:?} at {at} with tab size {tab_size}"
            );
        }
        let columns: Vec<[isize; 2]> = serde_json::from_value(row["find"].clone()).unwrap();
        for (column, [loose, strict]) in columns.into_iter().enumerate() {
            assert_eq!(
                find_column(&text, column, tab_size, false),
                usize::try_from(loose).ok()
            );
            assert_eq!(
                find_column(&text, column, tab_size, true),
                usize::try_from(strict).ok()
            );
        }
    }
}
