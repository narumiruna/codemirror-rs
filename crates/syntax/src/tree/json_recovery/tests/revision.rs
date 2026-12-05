use std::borrow::Cow;

use codemirror_state::{Change, ChangeSet, Text, utf16 as unit};

use super::*;
use crate::tree::json_recovery::select::interior_gap;

fn owned_units(s: &str) -> unit::Text {
    unit::Text::from_lines(&[&s.encode_utf16().collect::<Vec<_>>()]).unwrap()
}

fn unit_tree(parser: &Parser, units: &[u16]) -> SyntaxTree {
    parser
        .parse_incremental_json_units(units.to_vec(), false, &[])
        .unwrap()
}

fn budget() -> Work {
    Work::for_test(65_536)
}

// Convert the test's reference edit offsets into actual byte and raw unit
// ChangeDesc gaps. The runtime selector sees native coordinates only.
fn revisions(
    doc: &str,
    edits: &[(Range<usize>, &str)],
) -> (Text, ChangeSet, unit::Text, unit::ChangeSet) {
    let at = |pos| {
        let mut unit = 0;
        for (at, ch) in doc.char_indices() {
            if pos == unit {
                return at;
            }
            unit += ch.len_utf16();
        }
        assert_eq!(pos, unit);
        doc.len()
    };
    let bytes = ChangeSet::new(
        edits
            .iter()
            .map(|(r, s)| Change::new(at(r.start)..at(r.end), *s))
            .collect(),
    )
    .unwrap();
    let mut next_byte = Text::new(doc);
    bytes.apply_to(&mut next_byte).unwrap();
    let units = owned_units(doc);
    let changes = unit::ChangeSet::of(
        units.len(),
        edits
            .iter()
            .map(|(r, s)| unit::Change::new(r.clone(), owned_units(s))),
    )
    .unwrap();
    (next_byte, bytes, changes.apply(&units).unwrap(), changes)
}

#[test]
fn runtime_selection_matches_pinned_open_edges_and_shift() {
    let parser = Parser::stock_json();
    let doc = seed(&"a".repeat(1500), ",", "}");
    let units: Vec<_> = doc.encode_utf16().collect();
    let bytes_tree = byte_tree(&parser, &doc);
    let units_tree = unit_tree(&parser, &units);
    for (insert_at, expected, exact) in [
        (None, 27..1652, true),
        (Some(2), 28..1653, true),
        (Some(8), 75..1653, false),
        (Some(1582), 27..1557, false),
        (Some(1583), 27..1558, false),
        (Some(1647), 27..1581, false),
        (Some(1648), 27..1623, true),
    ] {
        let shift = usize::from(insert_at.is_some_and(|at| at <= 73));
        let mut edits = vec![(1..2, "]"), (4093..4094, "[0]")];
        if let Some(at) = insert_at {
            edits.insert(1, (at..at, " "));
        }
        let (next_byte, byte_changes, next_unit, unit_changes) = revisions(&doc, &edits);
        let byte_desc = byte_changes.desc(doc.len()).unwrap();
        let unit_desc = unit_changes.desc();
        let byte_gap = byte_desc.gaps().find(|(a, _)| a.contains(&73)).unwrap();
        let unit_gap = unit_desc.gaps().find(|(a, _)| a.contains(&73)).unwrap();
        assert_eq!(byte_gap, unit_gap);
        if insert_at.is_none() {
            assert_eq!(byte_gap, (2..4093, 2..4093));
        }
        let next_units = next_unit.to_units();
        for (tree, before, after, gap) in [
            (
                &bytes_tree,
                Source::Bytes(Cow::Borrowed(&doc)),
                Source::Bytes(Cow::Borrowed(next_byte.as_str())),
                byte_gap,
            ),
            (
                &units_tree,
                Source::Units(Cow::Borrowed(&units)),
                Source::Units(Cow::Borrowed(&next_units)),
                unit_gap,
            ),
        ] {
            let packing = tree
                .json_recovery
                .as_ref()
                .unwrap()
                .packing
                .as_ref()
                .expect("eligible packed projection");
            let safe = packing.open_window(gap.0.clone(), &budget()).unwrap();
            assert_eq!((safe.start + shift)..(safe.end + shift), expected);
            assert_eq!(
                packing
                    .direct_at(73, &safe, &budget())
                    .is_some_and(|p| p.kind == pack::Kind::Target),
                exact
            );
            let result =
                tree.select_json_recovery(&parser, &before, &after, gap.clone(), &budget());
            assert_eq!(result.is_some(), exact);
            assert_eq!(tree.reused_subtrees(), 0);
            if let Some(result) = result {
                assert_eq!(result.span, (73 + shift)..(1582 + shift));
                assert_eq!(result.read_end, 1583 + shift);
                assert_eq!(result.exit, 4);
                assert_eq!(result.node, lone_proof(tree).node);
                assert_eq!(tree.node_record(result.node).unwrap().name(), "Object");
            }
            if insert_at.is_none() {
                assert!(
                    tree.select_json_recovery(
                        &Parser::stock_json(),
                        &before,
                        &after,
                        gap.clone(),
                        &budget()
                    )
                    .is_none()
                );
                let low = Work::for_test(16);
                assert!(
                    tree.select_json_recovery(&parser, &before, &after, gap.clone(), &low)
                        .is_none()
                );
                assert!(low.try_spend(16));
                for at in [1582, 1583] {
                    // A stale unchanged-gap claim is denied even when the
                    // changed unit is just outside the Object's exact read.
                    let stale = match &after {
                        Source::Bytes(s) => {
                            let mut text = s.to_string();
                            text.replace_range(at..at + 1, "\t");
                            Source::Bytes(Cow::Owned(text))
                        }
                        Source::Units(s) => {
                            let mut units = s.to_vec();
                            units[at] = u16::from(b'\t');
                            Source::Units(Cow::Owned(units))
                        }
                        Source::Ranged(_) => unreachable!(),
                    };
                    assert!(
                        tree.select_json_recovery(&parser, &before, &stale, gap.clone(), &budget())
                            .is_none()
                    );
                }
            }
        }
    }
}

#[test]
fn thresholds_use_real_utf16_lengths_at_the_selector() {
    let parser = Parser::stock_json();
    for len in [4096, 4097] {
        let mut doc = seed(&format!("🗺{}", "a".repeat(1498)), ",", "}");
        if len == 4096 {
            doc.remove(doc.len() - 3);
        }
        let units: Vec<_> = doc.encode_utf16().collect();
        let tail = units.len() - 2;
        let (next_byte, bc, next_unit, uc) =
            revisions(&doc, &[(1..2, "]"), (tail..tail + 1, "[0]")]);
        assert_eq!(next_unit.len(), len);
        assert_eq!(next_byte.len(), len + 2);
        let next_units = next_unit.to_units();
        for (tree, before, after, gap, end) in [
            (
                byte_tree(&parser, &doc),
                Source::Bytes(Cow::Borrowed(&doc)),
                Source::Bytes(Cow::Borrowed(next_byte.as_str())),
                bc.desc(doc.len())
                    .unwrap()
                    .gaps()
                    .find(|(a, _)| a.contains(&73))
                    .unwrap(),
                1584,
            ),
            (
                unit_tree(&parser, &units),
                Source::Units(Cow::Borrowed(&units)),
                Source::Units(Cow::Borrowed(&next_units)),
                uc.desc().gaps().find(|(a, _)| a.contains(&73)).unwrap(),
                1582,
            ),
        ] {
            assert!(tree.json_recovery.as_ref().unwrap().packing.is_some());
            let result = tree.select_json_recovery(&parser, &before, &after, gap, &budget());
            assert_eq!(
                result.map(|sel| (sel.span, sel.read_end)),
                (len == 4097).then_some((73..end, end + 1))
            );
        }
    }
    for len in [127, 128] {
        let doc = format!(
            "[0,\"{}{}\",0]{}",
            "🗺".repeat(32),
            "a".repeat(len - 67),
            " ".repeat(4097)
        );
        let units: Vec<_> = doc.encode_utf16().collect();
        let (next_byte, bc, next_unit, uc) =
            revisions(&doc, &[(1..2, "]"), (2 + len..3 + len, "1")]);
        let byte_gap = bc
            .desc(doc.len())
            .unwrap()
            .gaps()
            .find(|(a, _)| a.start == 2)
            .unwrap();
        assert_eq!(byte_gap.0.len(), len + 64);
        let unit_gap = uc.desc().gaps().find(|(a, _)| a.start == 2).unwrap();
        assert_eq!(unit_gap.0, 2..2 + len);
        let next_units = next_unit.to_units();
        for (before, after, tree, gap) in [
            (
                Source::Bytes(Cow::Borrowed(&doc)),
                Source::Bytes(Cow::Borrowed(next_byte.as_str())),
                byte_tree(&parser, &doc),
                byte_gap,
            ),
            (
                Source::Units(Cow::Borrowed(&units)),
                Source::Units(Cow::Borrowed(&next_units)),
                unit_tree(&parser, &units),
                unit_gap,
            ),
        ] {
            assert_eq!(
                interior_gap(&before, &gap.0, units.len(), &budget()),
                (len == 128).then_some(2..2 + len)
            );
            assert!(
                tree.select_json_recovery(&parser, &before, &after, gap, &budget())
                    .is_none()
            );
        }
    }
}
