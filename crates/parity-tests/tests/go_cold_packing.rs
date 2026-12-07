use codemirror_rs::language::lezer::SyntaxTree;
use codemirror_rs::{
    language::go::go_syntax_utf16,
    language_data::go_language,
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_buffer_hash.rs"]
mod cold_buffer_hash;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;

use cold_named_layout::layout;

#[test]
fn go_named_ranges_keep_the_pinned_packed_layout() {
    for strict in [false, true] {
        let language = go_language().configure(Some(strict), None);
        for line in include_str!("fixtures/go_cold_packing.jsonl").lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            let depth = row["depth"].as_u64().unwrap() as usize;
            let fill = row["fill"].as_u64().unwrap() as usize;
            let tail = row["tail"].as_str().unwrap();
            let source = format!(
                "package p\n{}var result = {}\"{}{tail}\"\nvar next = 0\n",
                row["fork"].as_str().unwrap_or_default(),
                "!".repeat(depth),
                "x".repeat(fill)
            );
            let units: Vec<_> = source.encode_utf16().collect();
            let raw = language.parse_utf16(&units).unwrap();
            assert_eq!(
                cold_buffer_hash::packed(&raw),
                row["staged"]["buffers"]["whole"]
            );
            assert_eq!(layout(&raw), row["unit"], "raw: {line}");
            let raw_bytes = language.parse(&source).unwrap();
            assert_eq!(
                cold_buffer_hash::packed(&raw_bytes),
                row["staged"]["buffers"]["whole"]
            );
            assert_eq!(layout(&raw_bytes), row["byte"], "raw bytes: {line}");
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
            assert_eq!(
                cold_buffer_hash::packed(&ranged),
                row["staged"]["buffers"]["ranged"]
            );
            assert_eq!(layout(&ranged), row["ranged"], "disjoint units: {line}");
            let state = EditorState::new_with_extensions(
                TextInput::Units(&units),
                EditorSelection::single(0, 0),
                language.utf16_extension(),
            )
            .unwrap();
            let syntax = go_syntax_utf16(&state).unwrap().unwrap();
            assert_eq!(
                cold_buffer_hash::packed(syntax.tree()),
                row["staged"]["buffers"]["whole"]
            );
            assert_eq!(layout(syntax.tree()), row["unit"], "attached: {line}");
            let mut byte_job = language.parse_job(codemirror_rs::Text::new(source.as_str()));
            let byte_cut = row["staged"]["cut"].as_u64().unwrap() as usize;
            for (stop, expected) in [
                (byte_cut, &row["staged"]["byte"]),
                (source.len(), &row["byte"]),
            ] {
                let result = byte_job
                    .advance(stop, source.len())
                    .unwrap()
                    .output
                    .unwrap();
                assert_eq!(result.complete, stop == source.len());
                assert_eq!(
                    cold_buffer_hash::packed(&result.tree),
                    row["staged"]["buffers"][if result.complete { "whole" } else { "stage" }]
                );
                assert_eq!(layout(&result.tree), *expected, "byte job: {line}");
            }
            let len = units.len();
            let mut job = language.parse_job_utf16(units);
            let cut = row["staged"]["cut"].as_u64().unwrap() as usize;
            let pending = job.advance(cut, 128).unwrap();
            assert!(pending.output.is_none() && pending.rounds == 128);
            let stage = job.advance(cut, len).unwrap().output.unwrap();
            assert!(!stage.complete);
            assert_eq!(
                cold_buffer_hash::packed(&stage.tree),
                row["staged"]["buffers"]["stage"]
            );
            assert_eq!(
                layout(&stage.tree),
                row["staged"]["layout"],
                "stage: {line}"
            );
            let output = loop {
                let step = job.advance(len, 2048).unwrap();
                if let Some(output) = step.output {
                    break output;
                }
                assert!(step.rounds > 0);
            };
            assert!(output.complete);
            assert_eq!(
                cold_buffer_hash::packed(&output.tree),
                row["staged"]["buffers"]["whole"]
            );
            assert_eq!(layout(&output.tree), row["unit"], "owned EOF: {line}");
        }
    }
}
