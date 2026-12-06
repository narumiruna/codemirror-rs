use codemirror_rs::{
    language::{
        lezer::ParseError,
        python::{python_language, python_syntax_utf16},
    },
    utf16::{Change, ChangeSet, EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;
use cold_named_layout::layout;

#[test]
fn strict_python_preserves_context_beyond_256_frames() {
    let language = python_language().configure(Some(true), None);
    for line in include_str!("fixtures/python_nested_context.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let name = row["name"].as_str().unwrap();
        let leading = if name == "indentation" {
            let mut source = String::new();
            for level in 0..depth {
                source.push_str(&" ".repeat(level));
                source.push_str("if True:\n");
            }
            source.push_str(&" ".repeat(depth));
            source
        } else {
            row["head"].as_str().unwrap().to_owned()
        };
        let atom: Vec<u16> = serde_json::from_value(row["atom"].clone()).unwrap();
        let open = row["open"].as_str().unwrap().repeat(depth);
        let close = row["close"].as_str().unwrap().repeat(depth);
        let units: Vec<u16> = leading
            .encode_utf16()
            .chain(open.encode_utf16())
            .chain(atom)
            .chain(close.encode_utf16())
            .chain(row["tail"].as_str().unwrap().encode_utf16())
            .collect();
        let raw = language
            .parse_utf16(&units)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(layout(&raw), row["unit"], "raw: {name}");
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let syntax = python_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(layout(syntax.tree()), row["unit"], "attached: {name}");
        if let Some(at) = row["recovery"]["at"].as_u64() {
            let at = at as usize;
            let mut invalid = units.clone();
            invalid.remove(at);
            let offset = row["recovery"]["offset"].as_u64().unwrap() as usize;
            let error = language
                .parse_utf16(&invalid)
                .expect_err("missing closer is rejected");
            assert!(
                matches!(error, ParseError::UnexpectedToken {offset: actual,..} if actual==offset),
                "{name} expected {offset}, got {error:?}"
            );
            let invalid = ChangeSet::of(
                state.text().len(),
                [Change::new(at..at + 1, Default::default())],
            )
            .unwrap();
            assert!(state.update(&invalid, None).is_err());
            assert_eq!(state.text().to_units(), units);
            assert_eq!(layout(syntax.tree()), row["unit"], "retained: {name}");
        }
    }
}
