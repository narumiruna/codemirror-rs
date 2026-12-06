use codemirror_rs::{
    language::javascript::{
        JavascriptOptions, JavascriptTop, javascript_language, javascript_syntax_utf16,
        parse_raw_utf16, parse_raw_utf16_ranges,
    },
    utf16::{EditorSelection, EditorState, TextInput},
};
use serde_json::Value;

#[path = "fixtures/cold_named_layout.rs"]
mod cold_named_layout;

use cold_named_layout::layout;

#[test]
fn strict_javascript_family_uses_pinned_deep_named_layout() {
    for line in include_str!("fixtures/javascript_cold_packing.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let dialect = row["dialect"].as_str().unwrap();
        let options = JavascriptOptions {
            jsx: dialect.ends_with('x'),
            typescript: dialect.starts_with('t'),
        };
        let top = match row["top"].as_str().unwrap() {
            "Script" => JavascriptTop::Script,
            "SingleExpression" => JavascriptTop::SingleExpression,
            other => panic!("unexpected top {other}"),
        };
        let depth = row["depth"].as_u64().unwrap() as usize;
        let fill = row["fill"].as_u64().unwrap() as usize;
        let value = format!("\"{}😀\"", "x".repeat(fill));
        let input = match top {
            JavascriptTop::Script => format!(
                "{}\nlet value = {value};\n{}",
                "{".repeat(depth),
                "}".repeat(depth)
            ),
            JavascriptTop::SingleExpression => {
                format!("{}{value}{}", "[".repeat(depth), "]".repeat(depth))
            }
        };
        let units: Vec<_> = input.encode_utf16().collect();
        let tree = parse_raw_utf16(top, options, &units, true).unwrap();
        assert_eq!(layout(&tree), row["unit"], "raw exact units: {line}");
        let prefix: Vec<_> = "😀!".encode_utf16().collect();
        let split = 1001;
        let gap: Vec<_> = "/* bad 😀 */".encode_utf16().collect();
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
        let tree = parse_raw_utf16_ranges(top, options, &whole, &ranges, true).unwrap();
        assert_eq!(
            layout(&tree),
            row["ranged"],
            "strict disjoint ranges: {line}"
        );
        if top == JavascriptTop::SingleExpression {
            continue;
        }
        let language = javascript_language(options).configure(Some(true), None);
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            language.utf16_extension(),
        )
        .unwrap();
        let attached = javascript_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(
            layout(attached.tree()),
            row["unit"],
            "synchronous strict attachment: {line}"
        );
        let len = units.len();
        let mut job = language.parse_job_utf16(units).unwrap();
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
