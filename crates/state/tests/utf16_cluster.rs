//! Cluster breaks captured from @codemirror/state 6.7.6 and its pinned
//! @marijn/find-cluster-break 1.0.4 dependency.

use codemirror_state::{
    Assoc,
    utf16::{find_cluster_break, from_code_point},
};
use serde_json::{Value, from_value};

const FIXTURE: &str = include_str!("fixtures/utf16_cluster.jsonl");

#[test]
fn breaks_match_at_every_utf16_offset_in_both_modes() {
    let modes = [
        (Assoc::Before, true),
        (Assoc::After, true),
        (Assoc::Before, false),
        (Assoc::After, false),
    ];
    for row in FIXTURE.lines().skip(1) {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let units: Vec<u16> = from_value(row["units"].clone()).unwrap();
        let breaks: Vec<[usize; 4]> = from_value(row["breaks"].clone()).unwrap();
        assert_eq!(breaks.len(), units.len() + 1, "{name}");
        for (at, expected) in breaks.into_iter().enumerate() {
            let actual = modes.map(|(direction, include_extending)| {
                find_cluster_break(&units, at, direction, include_extending)
            });
            assert_eq!(actual, expected.map(Some), "{name}, offset {at}");
        }
    }
}

#[test]
fn extending_membership_matches_for_every_code_point() {
    let row: Value = serde_json::from_str(FIXTURE.lines().next().unwrap()).unwrap();
    let ranges: Vec<[u32; 2]> = from_value(row["extending"].clone()).unwrap();
    let mut extending = ranges
        .into_iter()
        .flat_map(|[from, to]| from..to)
        .peekable();
    let mut units = [u16::from(b'.'), 0, 0];
    for code in 0..=0x10ffff {
        let encoded = from_code_point(code).unwrap();
        let len = 1 + encoded.len();
        for (slot, unit) in units[1..len].iter_mut().zip(encoded) {
            *slot = unit;
        }
        let units = &units[..len];
        let without = find_cluster_break(units, 0, Assoc::After, false);
        let with = find_cluster_break(units, 0, Assoc::After, true);
        assert_eq!(
            with != without,
            extending.next_if_eq(&code).is_some(),
            "U+{code:04X}"
        );
    }
    assert_eq!(extending.next(), None);
}

#[test]
fn out_of_bounds_offsets_are_rejected() {
    let units = [0xd83d, 0xde00];
    for direction in [Assoc::Before, Assoc::After] {
        for at in [units.len() + 1, usize::MAX] {
            assert_eq!(find_cluster_break(&units, at, direction, true), None);
        }
    }
}
