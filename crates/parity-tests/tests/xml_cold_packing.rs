use codemirror_rs::{
    language_data::xml_language,
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;

use cold_named_layout::layout;

#[test]
fn strict_xml_named_trees_follow_pinned_deep_packing() {
    let language = xml_language().configure(Some(true), None);
    for line in include_str!("fixtures/xml_cold_packing.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let fill = row["fill"].as_u64().unwrap() as usize;
        let tail = row["tail"].as_str().unwrap();
        let input = format!(
            "{}<b p=\"{}{tail}\"/>{}",
            "<a>".repeat(depth),
            "x".repeat(fill),
            "</a>".repeat(depth)
        );
        let units: Vec<_> = input.encode_utf16().collect();
        let tree = language.parse_utf16(&units).unwrap();
        assert_eq!(layout(&tree), row["unit"], "strict exact units: {line}");
        let tree = language.parse(&input).unwrap();
        assert_eq!(layout(&tree), row["byte"], "strict projected bytes: {line}");
        let prefix: Vec<_> = "😀!".encode_utf16().collect();
        let split = 1001;
        let gap: Vec<_> = "bad 😀 tag".encode_utf16().collect();
        let right = prefix.len() + split + gap.len();
        let whole: Vec<_> = prefix
            .iter()
            .chain(&units[..split])
            .chain(&gap)
            .chain(&units[split..])
            .copied()
            .chain(" extra".encode_utf16())
            .collect();
        let ranges = [
            prefix.len()..prefix.len() + split,
            right..right + units.len() - split,
        ];
        let tree = language.parse_utf16_ranges(&whole, &ranges).unwrap();
        assert_eq!(
            layout(&tree),
            row["ranged"],
            "strict disjoint ranges: {line}"
        );
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let attached = codemirror_rs::language::xml::xml_syntax_utf16(&state)
            .unwrap()
            .unwrap();
        assert_eq!(
            layout(attached.tree()),
            row["unit"],
            "synchronous strict attachment: {line}"
        );
        let len = units.len();
        let mut job = language.parse_job_utf16(units);
        let partial = job.advance(len, 128).unwrap();
        assert!(partial.output.is_none() && partial.rounds == 128);
        let output = loop {
            let step = job.advance(len, 4096).unwrap();
            if let Some(output) = step.output {
                break output;
            }
            assert!(step.rounds > 0);
        };
        assert!(output.complete);
        assert_eq!(
            layout(&output.tree),
            row["unit"],
            "owned strict job after EOF: {line}"
        );
    }
}
