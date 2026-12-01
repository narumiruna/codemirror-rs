use codemirror_state::utf16::{Line, Text};
use serde_json::{Value, json};

#[test]
fn unit_line_queries_match_pinned_bounds_even_inside_surrogate_pairs() {
    for row in include_str!("fixtures/utf16_text_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let recipe: Vec<(usize, Vec<u16>)> = serde_json::from_value(row["recipe"].clone()).unwrap();
        let source: Vec<_> = recipe
            .into_iter()
            .map(|(count, suffix)| {
                let mut units = vec![u16::from(b'a'); count];
                units.extend(suffix);
                units
            })
            .collect();
        let text = Text::from_lines(&source.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let expected = row["lines"].as_array().unwrap();
        assert_eq!(text.line_count(), expected.len(), "{name}");
        for (index, line) in expected.iter().enumerate() {
            let Line {
                number,
                range,
                text: content,
            } = text.line(index + 1).unwrap();
            assert_eq!(
                json!([number, range.start, range.end, content.to_units()]),
                *line,
                "{name}"
            );
            assert_eq!(content.line_count(), 1, "{name}");
        }
        for probe in row["probes"].as_array().unwrap() {
            let pos: usize = serde_json::from_value(probe[0].clone()).unwrap();
            let line = text.line_at(pos).unwrap();
            assert_eq!(
                json!([line.number, line.range.start, line.range.end]),
                probe[1],
                "{name} at {pos}"
            );
            assert_eq!(Some(line.clone()), text.line(line.number));
        }
        assert!(text.line(0).is_none(), "{name}");
        assert!(text.line(text.line_count() + 1).is_none(), "{name}");
        assert!(text.line_at(text.len() + 1).is_none(), "{name}");
    }
}
