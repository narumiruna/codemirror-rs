use codemirror_state::{
    Assoc, EditError, MapMode, SerializationError,
    utf16::{
        ChangeDesc, ChangeSet, EditorSelection, EditorState, Text, read_json_string,
        write_json_string,
    },
};
use serde_json::Value;

fn wire<'a>(record: &'a Value, field: &str) -> &'a str {
    record[field].as_str().unwrap()
}

fn read_state(source: &str, separator: Option<&[u16]>) -> EditorState {
    match separator {
        None => EditorState::from_json(source),
        Some(separator) => EditorState::from_json_with_line_separator(source, separator),
    }
    .unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn check_state(state: &EditorState, expected: &Value, separator: Option<&[u16]>, name: &str) {
    let [anchor, head]: [usize; 2] = serde_json::from_value(expected["selection"].clone()).unwrap();
    let range = state.selection().main();
    assert_eq!([range.anchor(), range.head()], [anchor, head], "{name}");
    assert_eq!(state.text().to_json(), wire(expected, "lines"), "{name}");
    let output = match separator {
        None => state.to_json(),
        Some(separator) => state.to_json_with_line_separator(separator),
    };
    assert_eq!(output, wire(expected, "wire"), "{name}");
}

#[test]
fn exact_json_replays_pinned_state() {
    for row in include_str!("fixtures/utf16_wire.jsonl").lines() {
        // The fixture's strings contain JSON source, not decoded editor strings.
        let row: Value = serde_json::from_str(row).unwrap();
        let name = wire(&row, "name");
        if let Some(source) = row["restoreInput"].as_str() {
            check_state(&read_state(source, None), &row["restored"], None, name);
            continue;
        }
        let separator: Option<Vec<u16>> = serde_json::from_value(row["separator"].clone()).unwrap();
        let separator = separator.as_deref();
        let before = &row["before"];
        let text = Text::from_json(wire(before, "lines")).unwrap();
        let [anchor, head] =
            serde_json::from_value::<[usize; 2]>(before["selection"].clone()).unwrap();
        let selection = EditorSelection::single(anchor, head);
        let state = EditorState::new(text, selection.clone()).unwrap();
        check_state(&state, before, separator, name);

        let changes = ChangeSet::from_json(wire(&row, "changesInput")).unwrap();
        assert_eq!(changes.to_json(), wire(&row, "changes"), "{name}");
        let desc = ChangeDesc::from_json(wire(&row, "desc")).unwrap();
        assert_eq!(&desc, changes.desc(), "{name}");
        assert_eq!(desc.to_json(), wire(&row, "desc"), "{name}");
        let mapped_positions: Vec<_> = (0..=state.text().len())
            .map(|pos| {
                [
                    desc.map_pos(pos, Assoc::Before, MapMode::Simple),
                    desc.map_pos(pos, Assoc::After, MapMode::Simple),
                ]
            })
            .collect();
        assert_eq!(
            serde_json::json!(mapped_positions),
            row["mappedPositions"],
            "{name}"
        );
        let tx = state.update(&changes, None).unwrap();
        check_state(&tx.state, &row["after"], separator, name);
        assert_eq!(tx.inverse.to_json(), wire(&row, "inverse"), "{name}");
        let pinned_inverse = ChangeSet::from_json(wire(&row, "inverse")).unwrap();
        let restored = tx
            .state
            .update(&pinned_inverse, Some(selection))
            .unwrap()
            .state;
        assert_eq!(restored, state, "{name}");

        for (input, expected) in [("before", "restoredBefore"), ("after", "restoredAfter")] {
            let restored = read_state(wire(&row[input], "wire"), separator);
            check_state(&restored, &row[expected], separator, name);
        }
    }
}

#[test]
fn standalone_json_strings_preserve_every_unit_and_reject_invalid_input() {
    let expected = [0xd800, 0, 0xd83d, 0xde00, 0xdc00, 13, 10, 34, 92, 47];
    assert_eq!(
        read_json_string(r#" "\ud800\u0000😀\uDc00\r\n\"\\\/" "#).unwrap(),
        expected
    );
    let mut encoded = String::new();
    write_json_string(&mut encoded, expected).unwrap();
    assert_eq!(read_json_string(&encoded).unwrap(), expected);
    for invalid in [
        "null",
        "[]",
        "\"\0\"",
        r#""\u1z00""#,
        r#""\x00""#,
        r#""a" "b""#,
    ] {
        assert_eq!(
            read_json_string(invalid),
            Err(SerializationError::InvalidFormat("UTF-16 JSON string"))
        );
    }
}

#[test]
fn string_escapes_preserve_units_and_emit_canonical_json() {
    let lines = Text::from_json(r#" ["\uD83D\uDE00\uD800\u0041\uDC00\/", "\r\n", ""] "#).unwrap();
    assert_eq!(
        lines.to_lines(),
        [
            vec![0xd83d, 0xde00, 0xd800, 65, 0xdc00, 47],
            vec![13, 10],
            vec![]
        ]
    );
    assert_eq!(lines.to_json(), r#"["😀\ud800A\udc00/","\r\n",""]"#);

    let units = (0..=u16::MAX).collect::<Vec<_>>();
    let all = Text::from_lines(&[&units]).unwrap();
    assert_eq!(Text::from_json(&all.to_json()).unwrap(), all);
}

#[test]
fn state_reads_escaped_keys_and_validates_selection_against_parsed_text() {
    let state = EditorState::from_json(
        r#" {"doc":null, "d\u006fc":"A\ud800\r\n\udc00", "selectio\u006e":
        {"main":0, "ranges":[{"he\u0061d":0,"anchor":3,"extra":"\ud800"}]},
        "\ud800":{"nested":["\udc00",true,1e400]} } "#,
    )
    .unwrap();
    assert_eq!(
        state.to_json(),
        r#"{"doc":"A\ud800\n\udc00","selection":{"ranges":[{"anchor":3,"head":0}],"main":0}}"#
    );
    assert_eq!(
        EditorState::from_json(
            r#"{"doc":"a\r\nb","selection":{"ranges":[{"anchor":0,"head":0},{"anchor":4,"head":0}],"main":0}}"#
        ),
        Err(SerializationError::Edit(EditError::InvalidSelection))
    );
}

#[test]
fn malformed_json_and_invalid_shapes_are_rejected() {
    for source in [
        "",
        "[]",
        "null",
        "[0]",
        "[[]]",
        r#"["\uDE0"]"#,
        r#"["\uDx00"]"#,
        r#"["\v"]"#,
        "[\"\0\"]",
        "[\"\n\"]",
        r#"["\ud800",]"#,
        r#"["\ud800"]null"#,
    ] {
        assert!(Text::from_json(source).is_err(), "{source:?}");
    }
    for source in [
        "null",
        "[[]]",
        "[[-1]]",
        "[true]",
        "[0.25]",
        "[1e-2]",
        "[01]",
        r#"["1"]"#,
        r#"[["1","\ud800"]]"#,
        "[[1, false]]",
        "[[1, [2]]]",
        r#"[[1,"\u123"]]"#,
        "[[1,]]",
        "[1] x",
    ] {
        assert!(ChangeSet::from_json(source).is_err(), "{source:?}");
    }
    for source in [
        "null", "[1]", "[-1,1]", "[1,-2]", "[1,0.5]", "[true,1]", "[1,null]",
    ] {
        assert!(ChangeDesc::from_json(source).is_err(), "{source:?}");
    }
    for source in [
        r#"[]"#,
        r#"{}"#,
        r#"{"doc":false}"#,
        r#"{"doc":"","selection":[]}"#,
        r#"{"doc":"","selection":{"ranges":[],"main":0}}"#,
        r#"{"doc":"","selection":{"ranges":[{}],"main":0}}"#,
        r#"{"doc":"","selection":{"ranges":[{"anchor":-1,"head":0}],"main":0}}"#,
        r#"{"doc":"","selection":{"ranges":[{"anchor":0,"head":0}],"main":1}}"#,
        r#"{"doc":"","selection":{"ranges":[{"anchor":0,"head":0}],"main":"0"}}"#,
        r#"{"doc":"","selection":{"ranges":[{"anchor":0,"head":0}],"main":0},"ignored":["bad \x"]}"#,
        r#"{"doc":"","selection":{"ranges":[{"anchor":0,"head":0}],"main":0},}"#,
    ] {
        assert!(EditorState::from_json(source).is_err(), "{source:?}");
    }
}

#[test]
fn change_counts_check_numeric_and_section_overflow() {
    for source in [format!("[{}0]", usize::MAX), format!("[{},1]", usize::MAX)] {
        assert_eq!(
            ChangeSet::from_json(&source),
            Err(SerializationError::LengthOverflow)
        );
    }
    let max_units = isize::MAX as usize / size_of::<u16>();
    assert_eq!(
        ChangeSet::from_json(&format!(r#"[{max_units},[0,"x"]]"#)),
        Err(SerializationError::LengthOverflow)
    );
    assert_eq!(
        ChangeDesc::from_json(&format!("[0,{max_units},0,1]")),
        Err(SerializationError::LengthOverflow)
    );
    let changes = ChangeSet::from_json("[1]").unwrap();
    assert_eq!(
        changes.apply(&Text::default()),
        Err(EditError::MismatchedLength)
    );
}
