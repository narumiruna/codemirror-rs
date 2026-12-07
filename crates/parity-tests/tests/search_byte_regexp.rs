//! Replay the scalar-representable part of the pinned Search VM corpus through
//! the public byte SearchQuery, not through a lossless cursor in the test.
use codemirror_rs::{
    EditorSelection, EditorState, Extension, Text, Transaction,
    search::{self, SearchOptions, SearchQuery},
};
use serde_json::{Value, from_value, json};
use std::ops::Range;

fn string(value: &Value) -> Option<String> {
    String::from_utf16(&from_value::<Vec<u16>>(value.clone()).unwrap()).ok()
}
fn byte(s: &str, target: usize) -> Option<usize> {
    let mut units = 0;
    for (at, ch) in s.char_indices() {
        if units == target {
            return Some(at);
        }
        units += ch.len_utf16();
    }
    (units == target).then_some(s.len())
}
fn range(s: &str, pair: &Value) -> Option<Range<usize>> {
    let [a, b] = from_value(pair.clone()).unwrap();
    Some(byte(s, a)?..byte(s, b)?)
}
fn document(row: &Value, command: bool) -> Option<Text> {
    let mut lines = row["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(string)
        .collect::<Option<Vec<_>>>()?;
    let pad = "x".repeat(from_value(row["pad"].clone()).unwrap());
    if command {
        lines.last_mut().unwrap().push_str(&pad);
    } else {
        lines[0].insert_str(0, &pad);
    }
    let mut text = Text::from_lines(&lines.iter().map(String::as_str).collect::<Vec<_>>());
    for edit in row["edits"]
        .as_array()
        .into_iter()
        .flatten()
        .chain((!row["cut"].is_null()).then_some(&row["cut"]))
    {
        text = text.replace(range(text.as_str(), edit)?, "").unwrap();
    }
    Some(text)
}
fn query(row: &Value, pattern: &str) -> SearchQuery {
    SearchQuery::new(
        pattern,
        SearchOptions {
            regexp: true,
            case_sensitive: row["ignoreCase"] != true,
            literal: row["literal"] == true,
            ..Default::default()
        },
    )
    .unwrap()
}
#[test]
fn pinned_windows_edits_captures_and_scalar_policy() {
    let mut tested = 0;
    for row in include_str!("fixtures/search_utf16_regexp.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
    {
        let Some(doc) = document(&row, false) else {
            continue;
        };
        let source = doc.as_str();
        let (Some(pattern), Some(scan)) = (string(&row["pattern"]), range(source, &row["range"]))
        else {
            continue;
        };
        let state = EditorState::from_text(doc.clone());
        for request in row["prime"].as_array().into_iter().flatten() {
            let (p, a, b): (String, usize, usize) = from_value(request.clone()).unwrap();
            query(&row, &p)
                .in_state(&state)
                .cursor(byte(source, a).unwrap()..byte(source, b).unwrap())
                .unwrap();
        }
        let query = query(&row, &pattern);
        let mut cursor = query.in_state(&state).cursor(scan).unwrap();
        let mut hits = Vec::new();
        while let Some(hit) = cursor.try_next().unwrap() {
            assert_eq!(hit.text, &source[hit.range.clone()]);
            hits.push(json!([hit.range.start, hit.range.end, hit.captures]));
            assert!(hits.len() <= source.len() + 1);
        }
        let expected = row["matches"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| {
                let a = byte(source, from_value(m[0].clone()).unwrap())?;
                let b = byte(source, from_value(m[1].clone()).unwrap())?;
                let captures = m[2]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| {
                        if v.is_null() {
                            Some(None)
                        } else {
                            string(v).map(Some)
                        }
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(json!([a, b, captures]))
            })
            .collect::<Vec<_>>();
        assert_eq!(hits, expected, "{}", row["name"]);
        tested += 1;
    }
    assert!(tested >= 40);
}
#[test]
fn pinned_vm_replacement_transactions() {
    let mut tested = 0;
    for row in include_str!("fixtures/search_utf16_regexp_commands.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
    {
        if !row["name"].as_str().unwrap().starts_with("VM ") && row["cut"].is_null() {
            continue;
        }
        let Some(doc) = document(&row, true) else {
            continue;
        };
        let selection = range(doc.as_str(), &row["before"][0]).unwrap();
        let mut state = EditorState::create_from_text(
            doc,
            Some(EditorSelection::single(selection.start, selection.end)),
            Extension::group([search::extension(Default::default())]),
        )
        .unwrap();
        if let Some(p) = row["prime"].as_str() {
            state
                .update(query(&row, p).select_matches(&state).unwrap())
                .unwrap();
        }
        let q = query(&row, &string(&row["pattern"]).unwrap())
            .with_replacement(string(&row["replacement"]).unwrap());
        state
            .update(Transaction::default().with_effects([search::set_search_query(q)]))
            .unwrap();
        let plan = match row["action"].as_str().unwrap() {
            "replaceNext" => search::replace_next(&state),
            "replaceAll" => search::replace_all(&state),
            _ => continue,
        };
        let expected = &row["result"];
        assert_eq!(plan.is_some(), !expected.is_null(), "{}", row["name"]);
        if let Some(plan) = plan {
            assert_eq!(json!(plan.user_event()), expected["event"]);
            state.update(plan).unwrap();
            let source = expected["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| string(v).unwrap())
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(state.text().as_str(), source, "{}", row["name"]);
            let s = &expected["selection"]["ranges"][0];
            assert_eq!(
                state.selection().main().range(),
                range(&source, &json!([s[0], s[1]])).unwrap(),
                "{}",
                row["name"]
            );
        }
        tested += 1;
    }
    assert!(tested >= 6);
}

#[test]
fn split_highlight_edges_are_visible_to_vm_assertions_but_never_to_edits() {
    use codemirror_rs::view::Viewport;
    let mut state = EditorState::with_extensions(
        format!("xx{}😀", "q".repeat(248)),
        search::extension(Default::default()),
    )
    .unwrap();
    state
        .update(search::open_search_panel(&state, search::SearchPanelInput::Missing).unwrap())
        .unwrap();
    let view = Viewport::around(state.text(), std::iter::once(0..1)).unwrap();
    for suffix in ["", r"|(?:\n)(?!)"] {
        for (look, expected) in [(r"(?=\uD83D)", vec![(2, 250)]), (r"(?=(\uD83D))", vec![])] {
            let q = SearchQuery::new(
                &format!(r"(q+)\1{look}{suffix}"),
                SearchOptions {
                    regexp: true,
                    case_sensitive: true,
                    ..Default::default()
                },
            )
            .unwrap();
            state
                .update(Transaction::default().with_effects([search::set_search_query(q)]))
                .unwrap();
            let marks = search::highlight_search_matches(&state, &view).unwrap();
            assert_eq!(
                marks.iter(0).map(|m| (m.from, m.to)).collect::<Vec<_>>(),
                expected
            );
        }
    }
}

#[test]
fn byte_width_is_per_snapshot_and_fixed_when_a_cursor_opens() {
    use search::{CursorOptions, RegExpCursor};
    let latin = "ßssßxxxxxxxxx";
    let make = || Text::new(format!("{latin}\nΩ"));
    let doc = make();
    let independent = make();
    let pattern = r"(ßs+)\1|(?:\n)(?!)";
    let scan = |doc| {
        RegExpCursor::in_range(
            doc,
            pattern,
            0..latin.len(),
            CursorOptions {
                ignore_case: true,
                whole_word: false,
            },
        )
        .unwrap()
    };
    let mut cold = scan(&doc);
    // A width-insensitive matcher on an alias warms later multiline scans.
    RegExpCursor::new(&doc.clone(), r"\n").unwrap();
    let hit = scan(&doc).next().unwrap();
    assert_eq!(hit.range, 0.."ßssß".len());
    assert_eq!(hit.captures, [Some("ßssß"), Some("ßs")]);
    assert!(cold.next().is_none());
    assert!(scan(&independent).next().is_none());

    // The bytes of the wide witness disappear in a different rope leaf.
    // Only a retained backing-width mark can affect the folded comparison.
    let mut source = format!("{latin}{}Ω", "x".repeat(2048));
    let wide = Text::new(&source);
    source.pop();
    let cut = wide.replace(source.len()..wide.len(), "").unwrap();
    assert!(
        RegExpCursor::in_range(
            &cut,
            r"(ßs+)\1",
            0..latin.len(),
            CursorOptions {
                ignore_case: true,
                whole_word: false
            }
        )
        .unwrap()
        .next()
        .is_some()
    );
    assert!(
        RegExpCursor::in_range(
            &Text::new(source),
            r"(ßs+)\1",
            0..latin.len(),
            CursorOptions {
                ignore_case: true,
                whole_word: false
            }
        )
        .unwrap()
        .next()
        .is_none()
    );
}

#[path = "fixtures/search_copy_windows.rs"]
mod copies;

#[test]
fn long_copy_windows_keep_full_byte_captures_and_bulk_edits() {
    for c in copies::cases() {
        let q = SearchQuery::new(
            &c.pattern,
            SearchOptions {
                regexp: true,
                case_sensitive: true,
                ..Default::default()
            },
        )
        .unwrap()
        .with_replacement("<$1|$2|$8|$9>");
        let mut state = EditorState::with_extensions(
            format!("OK\n{}", c.line),
            search::extension(Default::default()),
        )
        .unwrap();
        let mut cursor = q.in_state(&state).cursor(0..state.text().len()).unwrap();
        let ok = cursor.try_next().unwrap().unwrap();
        assert_eq!(ok.range, 0..2);
        assert!(ok.captures[1..].iter().all(Option::is_none));
        if let Some(expected) = &c.captures {
            let hit = cursor.try_next().unwrap().unwrap();
            assert_eq!(hit.range, 3..3 + c.line.len());
            assert_eq!(
                hit.captures,
                expected
                    .iter()
                    .map(|s| Some(s.as_str()))
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(cursor.try_next().unwrap(), None);
        drop(cursor);
        state
            .update(Transaction::default().with_effects([search::set_search_query(q)]))
            .unwrap();
        state.update(search::replace_all(&state).unwrap()).unwrap();
        assert_eq!(state.text().as_str(), c.replaced());
    }
}

#[test]
fn repeated_mandatory_capture_can_reject_the_tail_and_commit_the_first_match() {
    let doc = format!("OK\n{}bb", "a".repeat(8192));
    let q = SearchQuery::new(
        &format!(r"OK|^{}(b|c)\9\1\2\3\4\5\6\7\8\1$", "(a+)".repeat(8)),
        SearchOptions {
            regexp: true,
            case_sensitive: true,
            ..Default::default()
        },
    )
    .unwrap()
    .with_replacement("edit");
    let mut state =
        EditorState::with_extensions(doc, search::extension(Default::default())).unwrap();
    state
        .update(Transaction::default().with_effects([search::set_search_query(q.clone())]))
        .unwrap();
    let mut hits = q.in_state(&state).cursor(0..state.text().len()).unwrap();
    assert_eq!(hits.try_next().unwrap().unwrap().text, "OK");
    assert!(hits.try_next().unwrap().is_none());
    drop(hits);
    assert!(search::select_matches(&state).is_some());
    state.update(search::replace_all(&state).unwrap()).unwrap();
    assert_eq!(
        state.text().as_str(),
        format!("edit\n{}bb", "a".repeat(8192))
    );
}
