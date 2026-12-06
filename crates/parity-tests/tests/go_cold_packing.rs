use codemirror_rs::{
    language::go::go_syntax_utf16,
    language_data::go_language,
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;

use cold_named_layout::layout;

#[test]
fn strict_go_named_ranges_keep_the_pinned_packed_layout() {
    let language = go_language().configure(Some(true), None);
    for line in include_str!("fixtures/go_cold_packing.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let fill = row["fill"].as_u64().unwrap() as usize;
        let tail = row["tail"].as_str().unwrap();
        let source = format!(
            "package p\nvar result = {}\"{}{tail}\"\nvar next = 0\n",
            "!".repeat(depth),
            "x".repeat(fill)
        );
        let units: Vec<_> = source.encode_utf16().collect();
        let raw = language.parse_utf16(&units).unwrap();
        assert_eq!(layout(&raw), row["unit"], "raw: {line}");
        assert_eq!(
            layout(&language.parse(&source).unwrap()),
            row["byte"],
            "raw bytes: {line}"
        );
        let prefix: Vec<_> = "😀!".encode_utf16().collect();
        let gap: Vec<_> = "bad 😀 gap".encode_utf16().collect();
        let split = 901;
        let middle = prefix.len() + split;
        let right = middle + gap.len();
        let full: Vec<_> = prefix
            .iter()
            .chain(&units[..split])
            .chain(&gap)
            .chain(&units[split..])
            .copied()
            .chain(" trailing".encode_utf16())
            .collect();
        let unit_ranges = [prefix.len()..middle, right..right + units.len() - split];
        let ranged = language.parse_utf16_ranges(&full, &unit_ranges).unwrap();
        assert_eq!(layout(&ranged), row["ranged"], "disjoint units: {line}");
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let syntax = go_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(layout(syntax.tree()), row["unit"], "attached: {line}");
        let len = units.len();
        let mut job = language.parse_job_utf16(units);
        let pending = job.advance(len, 128).unwrap();
        assert!(pending.output.is_none() && pending.rounds == 128);
        let output = loop {
            let step = job.advance(len, 2048).unwrap();
            if let Some(output) = step.output {
                break output;
            }
            assert!(step.rounds > 0);
        };
        assert!(output.complete);
        assert_eq!(layout(&output.tree), row["unit"], "owned EOF: {line}");
    }
}
