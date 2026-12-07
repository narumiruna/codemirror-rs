use codemirror_language::StreamSettings;
use codemirror_legacy_modes::LegacyMode;
use codemirror_state::utf16::{Change, ChangeSet, Text};
use serde_json::{Value, json};

#[path = "support/units.rs"]
mod units;
use units::{raw, snapshot};

#[test]
fn original_units_do_not_compete_for_scanner_slots() {
    let source = Text::from_units(
        &std::iter::once(u16::from(b'+'))
            .chain(0xe000..=0xf8ff)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let row = include_str!("fixtures/legacy_edit_matrix.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|r| r["promotionLimit"] == "unit-alphabet")
        .unwrap();
    let mut doc = LegacyMode::Diff
        .parse_utf16(source.clone(), Default::default())
        .unwrap();
    let edit = ChangeSet::of(
        source.len(),
        [Change::new(1..1, Text::from_units(&[0xd800]).unwrap())],
    )
    .unwrap();
    assert_eq!(snapshot(&doc), row["before"]);
    doc.apply_changes(&edit).unwrap();
    assert_eq!(snapshot(&doc), row["after"]);
    doc.apply_changes(
        &ChangeSet::of(doc.text().len(), [Change::new(1..2, Text::default())]).unwrap(),
    )
    .unwrap();
    assert_eq!(doc.text(), &source);
    assert_eq!(snapshot(&doc), row["before"]);
}

#[test]
fn dense_alphabet_keeps_the_stock_line_cutoff() {
    let row = include_str!("fixtures/legacy_edit_matrix.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|r| r["promotionLimit"] == "dense-line-cutoff")
        .unwrap();
    let source = Text::from_units(
        &(0xe000..=0xf8ff)
            .chain(0xd800..=0xdfff)
            .chain(0xd800..=0xdfff)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let mut doc = LegacyMode::Brainfuck
        .parse_utf16(source.clone(), Default::default())
        .unwrap();
    assert_eq!(snapshot(&doc), row["before"]);
    for (unit, stage) in [(43, "after"), (0xe000, "before")] {
        doc.apply_changes(
            &ChangeSet::of(
                source.len(),
                [Change::new(0..1, Text::from_units(&[unit]).unwrap())],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(snapshot(&doc), row[stage]);
    }
}

#[test]
fn yacas_no_progress_is_bounded_and_does_not_publish_a_failed_edit() {
    use codemirror_legacy_modes::legacy_modes::LegacyUnitError;
    let row: Value = include_str!("fixtures/legacy_edit_matrix.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["stall"] == "yacas")
        .unwrap();
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let mode = LegacyMode::Yacas;
    assert_eq!(row["attempts"].as_array().unwrap().len(), 10);
    assert!(matches!(
        mode.parse_utf16(text, Default::default()),
        Err(LegacyUnitError::NoProgress { position: 0 })
    ));
    let source = Text::from_units(&[120, 10, 121]).unwrap();
    let mut doc = mode
        .parse_utf16(source.clone(), Default::default())
        .unwrap();
    let edit = ChangeSet::of(
        3,
        [Change::new(
            2..3,
            Text::from_units(&[0xd83e, 0xddea]).unwrap(),
        )],
    )
    .unwrap();
    assert!(matches!(
        doc.apply_changes(&edit),
        Err(LegacyUnitError::NoProgress { position: 2 })
    ));
    assert_eq!(doc.text(), &source);
}

#[test]
fn ceylon_empty_number_reports_the_unit_position_and_retains_the_checkpoint() {
    use codemirror_legacy_modes::legacy_modes::LegacyUnitError;
    let row: Value = include_str!("fixtures/legacy_edit_matrix.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|r| r["stall"] == "ceylon")
        .unwrap();
    assert_eq!(row["attempts"], json!(vec![("number", 0); 10]));
    let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
    let bad = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let safe = Text::from_units(&"x\n#a".encode_utf16().collect::<Vec<_>>()).unwrap();
    let mut doc = LegacyMode::Ceylon
        .parse_utf16(safe.clone(), Default::default())
        .unwrap();
    let edit = ChangeSet::of(safe.len(), [Change::new(3..4, bad.slice(3..4).unwrap())]).unwrap();
    assert!(matches!(
        doc.apply_changes(&edit),
        Err(LegacyUnitError::NoProgress { position: 2 })
    ));
    assert_eq!(doc.text(), &safe);
    assert!(matches!(
        LegacyMode::Ceylon.parse_utf16(bad, Default::default()),
        Err(LegacyUnitError::NoProgress { position: 2 })
    ));
}

#[test]
fn stock_unit_cursors_and_line_edits_do_not_join_surrogates() {
    let mut modes = 0;
    let mut splits = 0;
    let mut diffs = Vec::new();
    for row in include_str!("fixtures/legacy_edit_matrix.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let (module, name, text, at, remove, insert) = if let Some(module) = row["module"].as_str()
        {
            modes += 1;
            let source = row["source"].as_str().unwrap();
            let old = row["remove"].as_str().unwrap();
            (
                module,
                row["name"].as_str().unwrap(),
                Text::from_units(&source.encode_utf16().collect::<Vec<_>>()).unwrap(),
                source[..source.find(old).unwrap()].encode_utf16().count(),
                old.encode_utf16().count(),
                row["insert"]
                    .as_str()
                    .unwrap()
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            )
        } else if let Some(mode) = row["unitMode"].as_array() {
            splits += 1;
            let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
            let text =
                Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
            let line = text
                .line(row["line"].as_u64().unwrap() as usize + 1)
                .unwrap();
            (
                mode[0].as_str().unwrap(),
                mode[1].as_str().unwrap(),
                text,
                line.range.start + row["column"].as_u64().unwrap() as usize,
                1,
                serde_json::from_value(row["insertUnits"].clone()).unwrap(),
            )
        } else {
            continue;
        };
        let mode =
            LegacyMode::from_export(&format!("@codemirror/legacy-modes/mode/{module}"), name)
                .unwrap();
        let old = text.slice(at..at + remove).unwrap();
        let settings = StreamSettings {
            tab_size: 8.try_into().unwrap(),
            indent_unit: 3,
        };
        let mut doc = mode.parse_utf16(text.clone(), settings).unwrap();
        for (step, stage) in [(0, "before"), (1, "after"), (2, "before")] {
            for (what, actual, expected) in [
                ("raw", raw(&doc), &row["raw"][step % 2]),
                ("syntax", snapshot(&doc), &row[stage]),
            ] {
                if actual != *expected {
                    diffs.push(format!(
                        "{module}/{name}/{stage}/{what}: expected {expected}, got {actual}"
                    ));
                }
            }
            if step == 2 {
                break;
            }
            let (len, replace) = if step == 0 {
                (remove, Text::from_units(&insert).unwrap())
            } else {
                (insert.len(), old.clone())
            };
            let changes =
                ChangeSet::of(doc.text().len(), [Change::new(at..at + len, replace)]).unwrap();
            doc.apply_changes(&changes).unwrap();
        }
        assert_eq!(doc.text(), &text);
    }
    assert_eq!(modes, 144);
    assert_eq!(splits, 143 + 144 + 19);
    assert!(diffs.is_empty(), "\n{}", diffs.join("\n"));
}
