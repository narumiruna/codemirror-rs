//! Compare query validation, cursor construction, and execution separately.

use codemirror_search::{RegExpCursor, SearchOptions, SearchQuery, utf16};
use codemirror_state::{Text, utf16::Text as UnitText};

#[test]
fn oversized_literal_runs_do_not_hide_syntax_or_run_as_the_validation_source() {
    let run = "a".repeat((1 << 20) + 1);
    let options = SearchOptions {
        regexp: true,
        ..Default::default()
    };
    let doc = Text::new("ab");
    let raw = UnitText::from_units(&[97, 98]).unwrap();
    for pattern in [
        run.clone(),
        format!("{run}(?:b)"),
        format!("^(x|(?:{run})+)(b)?$"),
        format!(r"^(?<v>\p{{ASCII}}[a-z]{{2}}\x61{run})(?i:\k<v>)$"),
    ] {
        let units: Vec<_> = pattern.encode_utf16().collect();
        assert!(SearchQuery::new(&pattern, options).unwrap().is_valid());
        assert!(utf16::SearchQuery::from_input(&units, options).is_valid());
        let mut bytes = RegExpCursor::new(&doc, &pattern).unwrap();
        let mut cursor = utf16::RegExpCursor::new(&raw, &units).unwrap();
        assert_eq!(bytes.try_next(), Err(utf16::RegExpError::ResourceLimit));
        assert_eq!(cursor.try_next(), Err(utf16::RegExpError::ResourceLimit));
        assert_eq!(bytes.try_next(), Ok(None));
        assert_eq!(cursor.try_next(), Ok(None));
    }
    for tail in [
        "(",
        "[z-a]",
        r"\p{Unknown}",
        "{3,2}",
        r"\2(a)",
        "(?invalid:a)",
        r"\xZA",
        r"\k<unknown>",
        r"(?<x>a)(?<x>b)",
    ] {
        let pattern = format!("{run}{tail}");
        let units: Vec<_> = pattern.encode_utf16().collect();
        assert!(
            !SearchQuery::from_input(&pattern, options).is_valid(),
            "{tail}"
        );
        assert!(
            !utf16::SearchQuery::from_input(&units, options).is_valid(),
            "{tail}"
        );
        assert!(
            matches!(
                utf16::RegExpCursor::new(&raw, &units),
                Err(utf16::RegExpError::Pattern(_))
            ),
            "{tail}"
        );
    }
    assert_eq!(
        RegExpCursor::new(&doc, "a(?:b)")
            .unwrap()
            .try_next()
            .unwrap()
            .unwrap()
            .range,
        0..2
    );
}

#[test]
fn unequal_copies_end_the_scan_but_equal_copies_keep_the_winning_captures() {
    for (tail, group) in [("bc", None), ("bb", Some("b")), ("cc", Some("c"))] {
        let line = format!("{}{tail}", "a".repeat(30));
        let doc = Text::new(format!("OK\n{line}"));
        let mut cursor = RegExpCursor::new(&doc, r"OK|^(a|aa)+(b|c)\2$").unwrap();
        let ok = cursor.try_next().unwrap().unwrap();
        assert_eq!(ok.range, 0..2);
        assert_eq!(ok.captures, [Some("OK"), None, None]);
        if group.is_some() {
            let hit = cursor.try_next().unwrap().unwrap();
            assert_eq!(hit.range, 3..35);
            assert_eq!(hit.captures, [Some(line.as_str()), Some("a"), group]);
        }
        assert_eq!(cursor.try_next(), Ok(None));
    }
}
