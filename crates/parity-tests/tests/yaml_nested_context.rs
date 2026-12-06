use codemirror_rs::{
    language::lezer::ParseError,
    language_data::yaml_language,
    utf16::{Change, ChangeSet, EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;

use cold_named_layout::layout;

#[test]
fn nested_yaml_context_matches_pinned_strict_trees() {
    let language = yaml_language().configure(Some(true), None);
    for line in include_str!("fixtures/yaml_nested_context.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let (open, close) = match row["kind"].as_str().unwrap() {
            "sequence" => ("[", "]"),
            "mapping" => ("{item: ", "}"),
            other => panic!("unexpected case {other}"),
        };
        let input = format!(
            "root: {}\"😀\"{}\nnext: ok",
            open.repeat(depth),
            close.repeat(depth)
        );
        let units: Vec<_> = input.encode_utf16().collect();
        let tree = language
            .parse_utf16(&units)
            .unwrap_or_else(|err| panic!("{line}: {err:?}"));
        assert_eq!(layout(&tree), row["unit"], "raw exact units: {line}");
        let byte = language.parse(&input).unwrap();
        assert_eq!(layout(&byte), row["byte"], "raw bytes: {line}");
        let split = 101;
        let prefix: Vec<_> = "😀!".encode_utf16().collect();
        let gap: Vec<_> = "not YAML 😀".encode_utf16().collect();
        let right = prefix.len() + split + gap.len();
        let whole: Vec<_> = prefix
            .iter()
            .chain(&units[..split])
            .chain(&gap)
            .chain(&units[split..])
            .copied()
            .chain(" trailing".encode_utf16())
            .collect();
        let ranges = [
            prefix.len()..prefix.len() + split,
            right..right + units.len() - split,
        ];
        let tree = language.parse_utf16_ranges(&whole, &ranges).unwrap();
        assert_eq!(layout(&tree), row["ranged"], "disjoint exact units: {line}");
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let attached = codemirror_rs::language::yaml::yaml_syntax_utf16(&state)
            .unwrap()
            .unwrap();
        assert_eq!(
            layout(attached.tree()),
            row["unit"],
            "synchronous attachment: {line}"
        );
        let closer = units
            .iter()
            .position(|&unit| unit == u16::from(b'\n'))
            .unwrap()
            - 1;
        let mut bad = units.clone();
        bad.remove(closer);
        let offset = row["errorAt"].as_u64().unwrap() as usize;
        assert!(
            matches!(language.parse_utf16(&bad), Err(ParseError::UnexpectedToken { offset: actual, .. }) if actual == offset),
            "{line}"
        );
        let edit = ChangeSet::of(
            units.len(),
            [Change::new(closer..closer + 1, Default::default())],
        )
        .unwrap();
        assert!(state.update(&edit, None).is_err());
        assert_eq!(state.text().to_units(), units);
        assert_eq!(
            layout(attached.tree()),
            row["unit"],
            "retained strict state: {line}"
        );
        let len = units.len();
        let mut job = language.parse_job_utf16(units);
        let partial = job.advance(len, 16).unwrap();
        assert!(partial.output.is_none() && partial.rounds == 16);
        let output = loop {
            let step = job.advance(len, 128).unwrap();
            if let Some(output) = step.output {
                break output;
            }
            assert!(step.rounds > 0);
        };
        assert!(output.complete);
        assert_eq!(
            layout(&output.tree),
            row["unit"],
            "owned job after EOF: {line}"
        );
    }
}
