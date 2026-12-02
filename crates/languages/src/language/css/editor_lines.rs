use serde_json::{Value, json};

use crate::{
    Change, ChangeSet,
    language::brackets::{BracketConfig, BracketDirection, BracketMatch},
};

use super::{CssDocument, IndentOptions, StreamSettings, Text};

fn cases() -> impl Iterator<Item = (String, Value, CssDocument)> {
    include_str!("editor_lines.jsonl").lines().map(|line| {
        let row: Value = serde_json::from_str(line).unwrap();
        let label = format!("{} ({})", row["name"], row["mode"]);
        let lines: Vec<_> = row["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        let text = if row["mode"] == "raw" {
            Text::new(lines.join("\n"))
        } else {
            Text::from_lines(&lines)
        };
        let doc = CssDocument::parse_in_editor(text, row["mode"] != "explicit");
        (label, row, doc)
    })
}

fn hit(value: Option<BracketMatch>) -> Value {
    let span = |range: std::ops::Range<usize>| [range.start, range.end];
    json!(value.map(|value| (span(value.start), value.end.map(span), value.matched)))
}

fn check_brackets(doc: &CssDocument, row: &Value, label: &str) {
    let config = BracketConfig {
        brackets: row["options"]["brackets"].as_str().unwrap_or_default(),
        max_scan_distance: row["options"]["maxScanDistance"].as_u64().unwrap_or(0) as usize,
        after_cursor: row["options"]["afterCursor"].as_bool().unwrap_or(true),
    };
    for check in row["checks"].as_array().unwrap() {
        let at = check[0].as_u64().unwrap() as usize;
        assert_eq!(
            hit(doc.bracket_near_with_config(at, config)),
            check[1],
            "{label}: near {at}"
        );
        for (index, direction) in [
            (2, BracketDirection::Backward),
            (3, BracketDirection::Forward),
        ] {
            assert_eq!(
                hit(doc.match_configured_bracket(at, direction, config)),
                check[index],
                "{label}: {direction:?} at {at}"
            );
        }
    }
}

#[test]
fn brackets_use_the_recorded_line_chunks() {
    for (label, row, doc) in cases() {
        check_brackets(&doc, &row, &label);
    }
}

#[test]
fn direct_comment_brackets_use_the_recorded_line_chunks() {
    // Keep the grammar constant here: standalone parsing and indentation
    // are not switched to the editor's parser input policy.
    for (label, row, doc) in cases().filter(|(_, _, doc)| doc.text().as_str().starts_with("/*")) {
        let text = doc.text();
        for standalone in [
            CssDocument::parse(text.clone()),
            CssDocument::parse_styles(text.clone()),
        ] {
            check_brackets(&standalone, &row, &format!("standalone {label}"));
        }
    }
}

#[test]
fn syntax_lines_keep_stored_content_and_indentation() {
    for (label, row, doc) in cases() {
        let lines = doc.syntax_lines();
        let actual: Vec<_> = (1..=lines.line_count())
            .map(|n| {
                let line = lines.line(n).unwrap();
                let indent = doc.indentation(
                    line.range.start,
                    StreamSettings::default(),
                    IndentOptions::default(),
                );
                json!([line.range.start, line.range.end, line.text, indent])
            })
            .collect();
        assert_eq!(json!(actual), row["geometry"], "{label}");
    }
}

#[test]
fn reparse_updates_brackets_when_only_the_break_kind_changes() {
    let (_, row, raw) = cases()
        .find(|(_, row, _)| {
            row["name"] == "forward cutoff with both kinds of content CR" && row["mode"] == "raw"
        })
        .unwrap();
    let cr = raw.text().as_str().find("\r\n").unwrap();
    assert!(raw.text().splits_raw_crlf(cr + 1));
    let changes =
        ChangeSet::single(Change::from_text(cr..cr + 2, Text::from_lines(&["\r", ""]))).unwrap();
    let stored = raw.reparse(&changes).unwrap();
    assert_eq!(stored.text().as_str(), raw.text().as_str());
    assert!(!stored.text().splits_raw_crlf(cr + 1));
    let config = BracketConfig {
        max_scan_distance: row["options"]["maxScanDistance"].as_u64().unwrap() as usize,
        ..Default::default()
    };
    let head = raw.text().as_str().find('(').unwrap();
    assert!(raw.bracket_near_with_config(head, config).unwrap().matched);
    assert!(stored.bracket_near_with_config(head, config).is_none());
    assert_eq!(stored.syntax_lines().line(1).unwrap().range.end, cr + 1);
    assert_eq!(raw.syntax_lines().line(1).unwrap().range.end, cr);
}

#[test]
fn parser_keeps_content_cr_before_a_stored_lf() {
    for (label, row, doc) in cases() {
        let nodes: Vec<_> = doc
            .nodes()
            .map(|node| {
                let range = node.range();
                let depth = std::iter::successors(node.parent(), |node| node.parent()).count();
                json!([node.kind().name(), range.start, range.end, depth])
            })
            .collect();
        assert_eq!(json!(nodes), row["nodes"], "{label}");
    }
}
