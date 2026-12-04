//! Replay zero-width matches inside surrogate pairs against pinned Search 6.7.3.

use codemirror_rs::{
    search::SearchError,
    utf16::{
        EditorSelection, EditorState, Text,
        search::{RegExpCursor, RegExpError, replace_all_regexp_command},
    },
};
use serde_json::{Value, json};

#[test]
fn zero_width_matches_keep_pinned_ranges_captures_and_replacement() {
    for line in include_str!("fixtures/search_utf16_regexp_non_word_boundary.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let pad = serde_json::from_value(row["pad"].clone()).unwrap();
        lines[0].splice(0..0, std::iter::repeat_n(u16::from(b'x'), pad));
        let lines: Vec<_> = lines.iter().map(Vec::as_slice).collect();
        let doc = Text::from_lines(&lines).unwrap();
        let pattern: Vec<u16> = serde_json::from_value(row["pattern"].clone()).unwrap();
        let [from, to] = serde_json::from_value(row["range"].clone()).unwrap();
        let ignore_case = row["ignoreCase"].as_bool().unwrap();
        let mut cursor = RegExpCursor::in_range(&doc, &pattern, from..to, ignore_case)
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        let matches: Vec<_> = cursor
            .by_ref()
            .take(doc.len() + 2)
            .map(|hit| json!([hit.range.start, hit.range.end, hit.captures]))
            .collect();
        assert_eq!(json!(matches), row["matches"], "{name}");
        assert!(cursor.next().is_none(), "{name}: cursor did not finish");

        if let Some(replacement) = row.get("replacement") {
            let replacement: Vec<u16> = serde_json::from_value(replacement.clone()).unwrap();
            let state = EditorState::new(doc.clone(), EditorSelection::single(0, 0)).unwrap();
            let plan =
                replace_all_regexp_command(&state, &pattern, &replacement, ignore_case, false)
                    .unwrap_or_else(|err| panic!("{name}: {err}"))
                    .expect("oracle replaced matches");
            let changes = &plan.transaction.changes;
            let edits: Vec<_> = changes
                .sections()
                .scan(0, |from, (len, insert)| {
                    let start = *from;
                    *from += len;
                    Some(insert.map(|text| json!([start, *from, text.to_lines()])))
                })
                .flatten()
                .collect();
            let tx = plan.transaction.apply(&state).unwrap();
            let takes: Vec<_> = tx
                .inverse
                .desc()
                .changed_range_groups()
                .map(|(at, _)| [at.start, at.end])
                .collect();
            assert_eq!(
                json!({"lines": tx.state.text().to_lines(), "edits": edits, "takes": takes}),
                row["result"],
                "{name}"
            );
            assert_eq!(&tx.inverse.apply(tx.state.text()).unwrap(), &doc, "{name}");
        }
    }
}

#[test]
fn pair_interior_matching_does_not_bypass_syntax_or_work_limits() {
    let doc = Text::from_lines(&[&[b'x' as u16, 0xd83d, 0xde00, b'a' as u16]]).unwrap();
    for pattern in [
        r"\B+".into(),
        r"\B{1}".into(),
        r"[\B]".into(),
        r"(?:\B|a){768,}".into(),
        r"\B(?=a{1,})".into(),
        r"(\B)(?:a|b){17}".into(),
        r"(?:\B|a){16}".into(),
        r"\B(a)?\2".into(),
        r"\B(?<name>a)?\k<missing>".into(),
        r"(\B\2)(a)|(\B)".into(),
        r"(\B)\1+|(\B)".into(),
        // The guarded source fits; the pair-lead branch exceeds the byte cap.
        format!(r"(\B)\1|(\B)|{}", "a".repeat(280)),
        // The guarded source fits; the pair-lead branch exceeds the work cap.
        format!(r"(\B)(\1)|(\B)|(?:a{{16}}){{10}}{}", "a".repeat(30)),
        format!(r"\B{}a{}", "(?:".repeat(13), ")".repeat(13)),
        format!(r"\B{}", "a".repeat(383)),
        // The source fits, but the extra pair-lead branch would exceed the size cap.
        format!(r"\B|{}", "a".repeat(381)),
        // This source's work fits, but there is not enough work left for the new branch.
        format!(r"\B|(?:a{{16}}){{12}}{}", "a".repeat(35)),
        format!(r"(?!.())|{}", "a".repeat(375)),
    ] {
        let units: Vec<_> = pattern.encode_utf16().collect();
        assert!(
            matches!(
                RegExpCursor::new(&doc, &units),
                Err(RegExpError::Pattern(SearchError::InvalidRegExp(_)))
            ),
            "{pattern}"
        );
    }

    // A consuming `\B` pattern with similar work does not need the extra branch.
    let ordinary_empty: Vec<_> = format!("()|{}", "a".repeat(381)).encode_utf16().collect();
    assert!(RegExpCursor::new(&doc, &ordinary_empty).is_ok());

    // Without an interior fallback, the guarded programs fit both limits.
    for pattern in [
        format!(r"(\B)\1|(\b)|{}", "a".repeat(280)),
        format!(r"(\B)(\1)|(\b)|(?:a{{16}}){{10}}{}", "a".repeat(30)),
    ] {
        let guarded: Vec<_> = pattern.encode_utf16().collect();
        assert!(RegExpCursor::new(&doc, &guarded).is_ok(), "{pattern}");
    }

    let consuming: Vec<_> = format!(r"\B(?:a{{16}}){{12}}{}", "a".repeat(35))
        .encode_utf16()
        .collect();
    assert!(
        RegExpCursor::new(&doc, &consuming)
            .unwrap()
            .next()
            .is_none()
    );
}
