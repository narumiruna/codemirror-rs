//! Replay the browser's finite-copy matches and bulk edits through both coordinate APIs.

use std::ops::Range;

use codemirror_rs::{
    EditorState, Text, Transaction,
    search::{self, SearchOptions, SearchQuery},
};
use serde_json::{Value, from_value, json};

fn audit_rows() -> impl Iterator<Item = Value> {
    include_str!("../host-probes/x11/search/package-audit.txt")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}

#[test]
fn finite_copy_replay_matches_browser_ranges_and_exec_arrays() {
    use search::{RegExpCursor, RegExpExec, utf16};
    let mut cases = 0;
    for row in audit_rows() {
        if row[0] != "finite backreference" {
            continue;
        }
        let pattern = row[1].as_str().unwrap();
        let line = format!("{}{}", "a".repeat(30), row[2].as_str().unwrap());
        let source = format!("OK\n{line}");
        let bytes = Text::new(&source);
        let units = codemirror_rs::utf16::Text::from_lines(&[
            &[79, 75],
            &line.encode_utf16().collect::<Vec<_>>(),
        ])
        .unwrap();
        let check = |range: Range<usize>, m: RegExpExec<'_>| {
            let decode = |s: &[u16]| String::from_utf16(s).unwrap();
            let captures: Vec<_> = m.captures.iter().map(|s| s.map(decode)).collect();
            let names = m.groups.map(|g| {
                g.iter()
                    .map(|(k, v)| (k, v.map(decode)))
                    .collect::<Vec<_>>()
            });
            assert_eq!(decode(m.input), if range.start == 0 { "OK" } else { &line });
            assert_eq!(m.index, if range.start == 0 { 0 } else { range.start - 3 });
            let hit = json!([range.start, range.end, captures, names]);
            assert!(
                row[3].as_array().unwrap().contains(&hit),
                "{pattern}: {hit}"
            );
            true
        };
        let mut b = RegExpCursor::new(&bytes, pattern)
            .unwrap()
            .with_exec_test(check);
        let mut u = utf16::RegExpCursor::new(&units, &pattern.encode_utf16().collect::<Vec<_>>())
            .unwrap()
            .with_exec_test(check);
        for hit in row[3].as_array().unwrap() {
            let expected = from_value(hit[0].clone()).unwrap()..from_value(hit[1].clone()).unwrap();
            assert_eq!(b.try_next().unwrap().unwrap().range, expected, "{pattern}");
            assert_eq!(u.try_next().unwrap().unwrap().range, expected, "{pattern}");
        }
        assert_eq!(b.try_next(), Ok(None), "{pattern}");
        assert_eq!(u.try_next(), Ok(None), "{pattern}");
        cases += 1;
    }
    assert_eq!(cases, 24);
}

#[test]
fn nested_wrappers_keep_validity_priority_and_capture_numbers() {
    use codemirror_rs::utf16::Text as UnitText;
    use search::{RegExpCursor, utf16};
    let options = SearchOptions {
        regexp: true,
        case_sensitive: true,
        ..Default::default()
    };
    let mut count = 0;
    for row in audit_rows().filter(|r| r[0] == "nested wrappers") {
        let [prefix, body, tail, input] = [1, 2, 3, 4].map(|i| row[i].as_str().unwrap());
        let pattern = format!(
            "{prefix}{}{body}{}{tail}",
            "(?:".repeat(512),
            ")".repeat(512)
        );
        let units: Vec<_> = pattern.encode_utf16().collect();
        let valid = row[5].as_bool().unwrap();
        assert_eq!(SearchQuery::from_input(&pattern, options).is_valid(), valid);
        assert_eq!(
            utf16::SearchQuery::from_input(&units, options).is_valid(),
            valid
        );
        let bytes = Text::new(input);
        let text = UnitText::from_units(&input.encode_utf16().collect::<Vec<_>>()).unwrap();
        let b = RegExpCursor::new(&bytes, &pattern);
        let u = utf16::RegExpCursor::new(&text, &units);
        if valid {
            let (mut b, mut u) = (b.unwrap(), u.unwrap());
            for hit in row[6].as_array().unwrap() {
                let byte = b.try_next().unwrap().unwrap();
                let unit = u.try_next().unwrap().unwrap();
                let caps: Vec<_> = unit
                    .captures
                    .iter()
                    .map(|c| c.as_ref().map(|s| String::from_utf16(s).unwrap()))
                    .collect();
                assert_eq!(
                    json!([byte.range.start, byte.range.end, byte.captures]),
                    *hit
                );
                assert_eq!(json!([unit.range.start, unit.range.end, caps]), *hit);
            }
            assert_eq!(b.try_next(), Ok(None));
            assert_eq!(u.try_next(), Ok(None));
        } else {
            assert!(matches!(b, Err(search::SearchError::InvalidRegExp(_))));
            assert!(matches!(u, Err(utf16::RegExpError::Pattern(_))));
        }
        count += 1;
    }
    assert_eq!(count, 9);
}

#[test]
fn bulk_edit_commits_only_the_verified_match_after_a_clean_miss() {
    let line = format!("{}bc", "a".repeat(30));
    let mut state =
        EditorState::with_extensions(format!("OK\n{line}"), search::extension(Default::default()))
            .unwrap();
    let query = SearchQuery::new(
        r"OK|^(a|aa)+(b|c)\2$",
        SearchOptions {
            regexp: true,
            case_sensitive: true,
            ..Default::default()
        },
    )
    .unwrap()
    .with_replacement("edit");
    state
        .update(Transaction::default().with_effects([search::set_search_query(query)]))
        .unwrap();
    state.update(search::replace_all(&state).unwrap()).unwrap();
    assert_eq!(state.text().as_str(), format!("edit\n{line}"));
}

#[test]
fn bulk_edit_uses_captures_from_the_winning_fallback_branch() {
    let row = audit_rows()
        .find(|row| row[0] == "replace winning captures")
        .unwrap();
    let expected = row[2].as_str().unwrap();
    check_bulk(r"OK|^(a|aa)+(b|c)\2$|^(a+)(bc)$", "bc", "<$3|$4>", expected);
    let mut count = 0;
    for row in audit_rows().filter(|r| r[0] == "replace partition") {
        assert_eq!(row[4], true);
        check_bulk(
            row[2].as_str().unwrap(),
            row[1].as_str().unwrap(),
            row[3].as_str().unwrap(),
            row[5].as_str().unwrap(),
        );
        count += 1;
    }
    assert_eq!(count, 2);
}

fn check_bulk(pattern: &str, tail: &str, replacement: &str, expected: &str) {
    use codemirror_rs::utf16 as units;
    let line = format!("{}{tail}", "a".repeat(30));
    let mut state =
        EditorState::with_extensions(format!("OK\n{line}"), search::extension(Default::default()))
            .unwrap();
    let q = SearchQuery::new(
        pattern,
        SearchOptions {
            regexp: true,
            case_sensitive: true,
            ..Default::default()
        },
    )
    .unwrap()
    .with_replacement(replacement);
    state
        .update(Transaction::default().with_effects([search::set_search_query(q)]))
        .unwrap();
    state.update(search::replace_all(&state).unwrap()).unwrap();
    assert_eq!(state.text().as_str(), expected);

    let doc =
        units::Text::from_lines(&[&[79, 75], &line.encode_utf16().collect::<Vec<_>>()]).unwrap();
    let state = units::EditorState::new(doc, units::EditorSelection::single(0, 0)).unwrap();
    let plan = units::search::replace_all_regexp_command(
        &state,
        &pattern.encode_utf16().collect::<Vec<_>>(),
        &replacement.encode_utf16().collect::<Vec<_>>(),
        false,
        false,
    )
    .unwrap()
    .unwrap();
    let applied = plan.transaction.apply(&state).unwrap();
    let lines: Vec<_> = expected
        .split('\n')
        .map(|s| s.encode_utf16().collect::<Vec<_>>())
        .collect();
    assert_eq!(applied.state.text().to_lines(), lines);
}
