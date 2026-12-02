use codemirror_state::Text;
use serde_json::{Value, json};

fn from_lines(rows: &Value) -> Text {
    let lines: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.as_str().unwrap())
        .collect();
    Text::from_lines(&lines)
}

fn snapshot(text: &Text) -> Value {
    let end = text.len();
    let chunks = |from, to| {
        let mut cursor = text.cursor_range(from, to).unwrap();
        let mut values = Vec::new();
        while let Some(value) = cursor.next() {
            values.push(json!([value, cursor.line_break()]));
        }
        values
    };
    json!({
        "bytes": text.as_str(),
        "lines": text.to_lines(),
        "joined": text.slice_with_line_separator(0..end, "|").unwrap(),
        "forward": chunks(0, end),
        "backward": chunks(end, 0),
        "bounds": (1..=text.line_count()).map(|n| {
            let range = text.line(n).unwrap().range;
            [range.start, range.end]
        }).collect::<Vec<_>>(),
    })
}

#[test]
fn explicit_lines_survive_construction_and_splices_like_the_pin() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/text_explicit_lines.jsonl")).unwrap();
    let text = from_lines(&row["lines"]);
    let append = from_lines(&row["appended"]);
    let insert = from_lines(&row["insert"]);
    let range = |name| {
        let [from, to]: [usize; 2] = serde_json::from_value(row[name].clone()).unwrap();
        from..to
    };
    assert_eq!(snapshot(&text), row["base"]);
    let slice = text.slice_owned(range("slice")).unwrap();
    assert_eq!(snapshot(&slice), row["sliced"]);
    assert_eq!(
        snapshot(&text.append_text(&append).unwrap()),
        row["appendedDoc"]
    );
    assert_eq!(
        snapshot(&text.replace_text(range("replace"), &insert).unwrap()),
        row["replaced"]
    );

    let alternative = |i| from_lines(&row["alternatives"][i]);
    let (left, right) = (alternative(0), alternative(1));
    assert_eq!(left.as_str(), right.as_str());
    assert_eq!(left.line_count(), right.line_count());
    assert_eq!(json!(left == right), row["alternativesEqual"]);
    assert_eq!(snapshot(&text), row["base"]);
}
