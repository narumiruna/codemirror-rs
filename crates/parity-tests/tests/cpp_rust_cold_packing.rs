use codemirror_rs::language::lezer::SyntaxTree;
use codemirror_rs::{
    language::{cpp::cpp_syntax_utf16, rust::rust_syntax_utf16},
    language_data::{cpp_language, rust_language},
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_buffer_hash.rs"]
mod cold_buffer_hash;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;

use cold_named_layout::layout;

macro_rules! verify {
    ($lang:expr, $syntax:ident, $input:expr, $units:expr, $whole:expr, $ranges:expr, $row:expr, $label:expr) => {{
        let lang = $lang;
        let raw = lang.parse_utf16($units).unwrap();
        assert_eq!(layout(&raw), $row["unit"], "exact units: {}", $label);
        let raw_bytes = lang.parse($input).unwrap();
        assert_eq!(
            layout(&raw_bytes),
            $row["byte"],
            "original bytes: {}",
            $label
        );
        let ranged = lang.parse_utf16_ranges($whole, $ranges).unwrap();
        assert_eq!(
            layout(&ranged),
            $row["ranged"],
            "disjoint units: {}",
            $label
        );
        let state = EditorState::new_with_extensions(
            TextInput::Units($units),
            EditorSelection::single(0, 0),
            lang.utf16_extension(),
        )
        .unwrap();
        let syntax = $syntax(&state).unwrap().unwrap();
        assert_eq!(
            layout(syntax.tree()),
            $row["unit"],
            "attached units: {}",
            $label
        );
        if let Some(cut) = $row["staged"]["cut"].as_u64() {
            let hashes = &$row["staged"]["buffers"];
            assert_eq!(cold_buffer_hash::packed(&raw_bytes), hashes["whole"]);
            assert_eq!(cold_buffer_hash::packed(syntax.tree()), hashes["whole"]);
            let mut byte_job = lang.parse_job(codemirror_rs::Text::new($input.as_str()));
            for (stop, expected) in [
                (cut as usize, &$row["staged"]["byte"]),
                ($input.len(), &$row["byte"]),
            ] {
                let result = byte_job
                    .advance(stop, $input.len())
                    .unwrap()
                    .output
                    .unwrap();
                assert_eq!(result.complete, stop == $input.len());
                assert_eq!(
                    cold_buffer_hash::packed(&result.tree),
                    hashes[if result.complete { "whole" } else { "stage" }]
                );
                assert_eq!(layout(&result.tree), *expected, "byte job: {}", $label);
            }
        }
        let len = $units.len();
        let mut job = lang.parse_job_utf16($units.to_vec());
        let stop = $row["staged"]["cut"].as_u64().map_or(len, |n| n as usize);
        let pending = job.advance(stop, 128).unwrap();
        assert!(pending.output.is_none() && pending.rounds == 128);
        if stop < len {
            let hashes = &$row["staged"]["buffers"];
            assert_eq!(cold_buffer_hash::packed(&raw), hashes["whole"]);
            assert_eq!(cold_buffer_hash::packed(&ranged), hashes["ranged"]);
            let stage = job.advance(stop, len).unwrap().output.unwrap();
            assert!(!stage.complete);
            assert_eq!(cold_buffer_hash::packed(&stage.tree), hashes["stage"]);
            assert_eq!(
                layout(&stage.tree),
                $row["staged"]["layout"],
                "stage: {}",
                $label
            );
        }
        let output = loop {
            let step = job.advance(len, 2048).unwrap();
            if let Some(output) = step.output {
                break output;
            }
            assert!(step.rounds > 0);
        };
        assert!(output.complete);
        if stop < len {
            assert_eq!(
                cold_buffer_hash::packed(&output.tree),
                $row["staged"]["buffers"]["whole"]
            );
        }
        assert_eq!(
            layout(&output.tree),
            $row["unit"],
            "owned units: {}",
            $label
        );
    }};
}

#[test]
fn external_token_packing_matches_pinned_named_trees() {
    for line in include_str!("fixtures/cpp_rust_cold_packing.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let lang = row["lang"].as_str().unwrap();
        let depth = row["depth"].as_u64().unwrap() as usize;
        let fill = row["fill"].as_u64().unwrap() as usize;
        let tail = row["tail"].as_str().unwrap();
        let value = format!("\"{}{tail}\"", "x".repeat(fill));
        let input = match lang {
            "cpp" => format!(
                "{}static_assert({}{value});",
                row["fork"].as_str().unwrap_or_default(),
                "!".repeat(depth)
            ),
            "rust" => format!(
                "fn f() {{{}let v = {value};{}",
                "{".repeat(depth),
                "}".repeat(depth + 1)
            ),
            other => panic!("unrecognized language: {other}"),
        };
        let units: Vec<_> = input.encode_utf16().collect();
        let lead: Vec<_> = "😀!".encode_utf16().collect();
        let split = 901;
        let gap: Vec<_> = "bad 😀 gap".encode_utf16().collect();
        let right = lead.len() + split + gap.len();
        let whole: Vec<_> = lead
            .iter()
            .chain(&units[..split])
            .chain(&gap)
            .chain(&units[split..])
            .copied()
            .chain(" trailing".encode_utf16())
            .collect();
        let ranges = [
            lead.len()..lead.len() + split,
            right..right + units.len() - split,
        ];
        if lang == "cpp" {
            for strict in [false, true] {
                verify!(
                    cpp_language().configure(Some(strict), None),
                    cpp_syntax_utf16,
                    &input,
                    &units,
                    &whole,
                    &ranges,
                    row,
                    line
                );
            }
        } else {
            for strict in [false, true] {
                verify!(
                    rust_language().configure(Some(strict), None),
                    rust_syntax_utf16,
                    &input,
                    &units,
                    &whole,
                    &ranges,
                    row,
                    line
                );
            }
        }
    }
}
