use codemirror_language::StreamDocument;
use codemirror_stream_parser::StreamParser;
use serde_json::{Value, json};

pub fn snapshot(doc: &StreamDocument<'_, impl StreamParser>) -> Value {
    let source = doc.text().as_str();
    let units = |byte| source[..byte].encode_utf16().count();
    let spans: Vec<_> = doc
        .tokens(0..source.len())
        .unwrap()
        .map(|span| {
            let tags: Vec<_> = span
                .tags
                .iter()
                .map(|tag| {
                    let mut name = tag.name().to_owned();
                    for modifier in tag.modifiers() {
                        name.push('.');
                        name.push_str(&format!("{modifier:?}").to_ascii_lowercase());
                    }
                    name
                })
                .collect();
            json!([units(span.range.start), units(span.range.end), tags])
        })
        .collect();
    let indents: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(pos, _)| pos + 1))
        .map(|pos| doc.indentation_signed(pos, Default::default()).unwrap())
        .collect();
    json!({"spans": spans, "indents": indents})
}
