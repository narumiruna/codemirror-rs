use codemirror_state::{
    Assoc,
    utf16::{self, numeric},
};
use serde_json::Value;

fn n(v: &Value) -> f64 {
    v.as_str().unwrap().parse().unwrap()
}
fn units(v: &Value) -> Vec<u16> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u16)
        .collect()
}
fn check(actual: f64, expected: &Value, row: &Value) {
    let expected = n(expected);
    assert!(
        actual.is_nan() && expected.is_nan() || actual.to_bits() == expected.to_bits(),
        "{row}: {actual} != {expected}"
    );
}

#[test]
fn numeric_inputs_match_pin() {
    for line in include_str!("fixtures/numeric_helpers.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row.get("units").is_some() {
            let code = n(&row["n"]);
            assert_eq!(
                numeric::from_code_point(code).collect::<Vec<_>>(),
                units(&row["units"]),
                "{row}"
            );
            assert_eq!(
                numeric::code_point_size(code),
                row["size"].as_u64().unwrap() as usize
            );
        } else if let Some(pos) = row.get("extreme") {
            let pos = n(pos);
            let dir = if row["dir"] == true {
                Assoc::After
            } else {
                Assoc::Before
            };
            let text = [u16::from(b'a')];
            check(numeric::code_point_at(&text, pos), &row["at"], &row);
            let result =
                numeric::find_cluster_break(&text, pos, dir, row["ext"].as_bool().unwrap());
            if row["result"] == "stalled" {
                assert!(result.is_none(), "{row}");
            } else {
                check(result.unwrap(), &row["result"], &row);
            }
        } else if row.get("at").is_some() {
            let text = units(&row["text"]);
            let pos = n(&row["p"]);
            check(numeric::code_point_at(&text, pos), &row["at"], &row);
            for (i, (dir, ext)) in [
                (Assoc::Before, false),
                (Assoc::Before, true),
                (Assoc::After, false),
                (Assoc::After, true),
            ]
            .into_iter()
            .enumerate()
            {
                check(
                    numeric::find_cluster_break(&text, pos, dir, ext).unwrap(),
                    &row["breaks"][i],
                    &row,
                );
            }
        } else {
            let text = units(&row["text"]);
            let tab = n(&row["tab"]);
            let end = n(&row["n"]);
            check(
                numeric::count_column(&text, tab, Some(end)),
                &row["count"],
                &row,
            );
            if end == text.len() as f64 {
                check(numeric::count_column(&text, tab, None), &row["count"], &row);
            }
            for (i, strict) in [false, true].into_iter().enumerate() {
                assert_eq!(
                    numeric::find_column(&text, end, tab, strict) as i64,
                    row["find"][i].as_i64().unwrap(),
                    "{row}"
                );
            }
        }
    }
}

#[test]
fn checked_helpers_keep_their_bounds() {
    assert!(utf16::from_code_point(0x110000).is_none());
    assert_eq!(utf16::code_point_at(&[], 0), None);
    assert_eq!(utf16::find_cluster_break(&[], 1, Assoc::After, true), None);
}
