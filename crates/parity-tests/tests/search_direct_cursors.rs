//! Replay direct cursor contracts that differ from parsing a flat string or running a command.

use codemirror_rs::{
    Text,
    search::{self, RegExpCursor, SearchCursor},
    utf16,
};
use serde_json::{Value, from_value, json};
use std::ops::Range;

fn controls(kind: &str) -> Vec<Value> {
    let rows: Vec<Value> = include_str!("../host-probes/x11/search/package-audit.txt")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .filter(|r: &Value| r[0] == kind)
        .collect();
    assert_eq!(rows.len(), 2, "{kind}");
    rows
}

fn range(row: &Value) -> Range<usize> {
    from_value(row[0].clone()).unwrap()..from_value(row[1].clone()).unwrap()
}

#[test]
fn an_empty_query_has_a_direct_cursor_but_commands_open_the_panel() {
    use codemirror_rs::{
        EditorState,
        search::{SearchAction, SearchActionResult, SearchOptions, SearchPanelInput},
    };
    for row in controls("empty query cursor") {
        let options = SearchOptions {
            regexp: row[1].as_bool().unwrap(),
            ..Default::default()
        };
        let mut state = EditorState::with_extensions("xy\nz", search::extension(options)).unwrap();
        let text = utf16::Text::from_lines(&[&[120, 121], &[122]]).unwrap();
        let units = utf16::EditorState::new_with_extensions(
            utf16::TextInput::Text(&text),
            utf16::EditorSelection::single(0, 0),
            search::utf16::extension(options),
        )
        .unwrap();
        let q = search::get_search_query(&state);
        let uq = search::utf16::get_search_query(&units);
        assert_eq!(row[2], q.is_valid());
        assert_eq!(row[2], uq.is_valid());
        {
            let mut byte = q.in_state(&state).cursor(1..4).unwrap();
            let mut unit = uq.cursor(&units, 1..4).unwrap();
            for hit in row[3].as_array().unwrap() {
                let range = range(hit);
                assert_eq!(byte.try_next().unwrap().unwrap().range, range);
                assert_eq!(unit.try_next().unwrap().unwrap().range, range);
            }
            assert_eq!(byte.try_next(), Ok(None));
            assert_eq!(unit.try_next(), Ok(None));
        }
        assert!(q.select_matches(&state).is_none());
        let SearchActionResult::OpenSearchPanel(Some(plan)) =
            SearchAction::SelectMatches.run(&state, SearchPanelInput::Missing)
        else {
            panic!("expected panel open")
        };
        state.update(plan).unwrap();
        let search::utf16::QueryCommandResult::OpenPanel(Some(plan)) =
            search::utf16::QueryCommand::SelectMatches
                .run(&units, SearchPanelInput::Missing)
                .unwrap()
        else {
            panic!("expected unit panel open")
        };
        assert_eq!(row[4], true);
        assert_eq!(row[5], search::search_panel_open(&state));
        assert_eq!(
            row[5],
            search::utf16::search_panel_open(&plan.apply(&units).unwrap().state)
        );
    }
}

#[test]
fn direct_cursors_and_queries_use_text_of_line_boundaries() {
    for row in controls("stored cursor windows") {
        let lines: Vec<String> = from_value(row[1].clone()).unwrap();
        let bytes = Text::from_lines(&lines.iter().map(String::as_str).collect::<Vec<_>>());
        let units: Vec<Vec<_>> = lines.iter().map(|s| s.encode_utf16().collect()).collect();
        let text =
            utf16::Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let mut b = Vec::new();
        let mut u = Vec::new();
        let byte = SearchCursor::new(&bytes, "B")
            .with_candidate_test(|r, buf, at| {
                b.push(json!([r.start, r.end, buf, at]));
                true
            })
            .next()
            .unwrap();
        let unit = search::utf16::SearchCursor::new_normalized(&text, &[66], false)
            .with_candidate_test(|r, buf, at| {
                u.push(json!([
                    r.start,
                    r.end,
                    String::from_utf16(buf).unwrap(),
                    at
                ]));
                true
            })
            .next()
            .unwrap();
        assert_eq!(byte.range, unit.range);
        assert_eq!(json!(b), row[2]);
        assert_eq!(json!(u), row[2]);

        let pattern = row[3].as_str().unwrap();
        let raw: Vec<_> = pattern.encode_utf16().collect();
        let exec_row = |r: Range<usize>, m: search::RegExpExec<'_>| {
            json!([
                r.start,
                r.end,
                String::from_utf16(m.input).unwrap(),
                m.index
            ])
        };
        b.clear();
        u.clear();
        {
            let mut byte = RegExpCursor::new(&bytes, pattern)
                .unwrap()
                .with_exec_test(|r, m| {
                    b.push(exec_row(r, m));
                    true
                });
            let mut unit = search::utf16::RegExpCursor::new(&text, &raw)
                .unwrap()
                .with_exec_test(|r, m| {
                    u.push(exec_row(r, m));
                    true
                });
            let q = search::SearchQuery::new(
                pattern,
                search::SearchOptions {
                    regexp: true,
                    case_sensitive: true,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut query = q.cursor(&bytes, 0..bytes.len()).unwrap();
            for hit in row[4].as_array().unwrap() {
                let r = range(hit);
                assert_eq!(byte.try_next().unwrap().unwrap().range, r);
                assert_eq!(unit.try_next().unwrap().unwrap().range, r);
                assert_eq!(query.try_next().unwrap().unwrap().range, r);
            }
            assert_eq!(byte.try_next(), Ok(None));
            assert_eq!(unit.try_next(), Ok(None));
            assert_eq!(query.try_next(), Ok(None));
        }
        assert_eq!(json!(b), row[4]);
        assert_eq!(json!(u), row[4]);
    }
}
