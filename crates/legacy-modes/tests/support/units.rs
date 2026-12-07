use codemirror_legacy_modes::legacy_modes::LegacyUnitDocument;
use codemirror_stream_parser::StreamParser;
use serde_json::{Value, json};
pub fn raw<M: StreamParser>(doc: &LegacyUnitDocument<M>) -> Value {
    json!(
        doc.raw_tokens()
            .unwrap()
            .into_iter()
            .map(|t| json!([t.range.start, t.range.end, t.style]))
            .collect::<Vec<_>>()
    )
}
pub fn snapshot<M: StreamParser>(doc: &LegacyUnitDocument<M>) -> Value {
    let spans = doc
        .tokens(0..doc.text().len())
        .unwrap()
        .map(|s| {
            let names = s
                .tags
                .iter()
                .map(|t| {
                    let mut name = t.name().to_owned();
                    for m in t.modifiers() {
                        name.push('.');
                        name.push_str(&format!("{m:?}").to_ascii_lowercase());
                    }
                    name
                })
                .collect::<Vec<_>>();
            json!([s.range.start, s.range.end, names])
        })
        .collect::<Vec<_>>();
    let indents = (1..=doc.text().line_count())
        .map(|n| {
            doc.indentation(doc.text().line(n).unwrap().range.start)
                .unwrap()
        })
        .collect::<Vec<_>>();
    json!({"spans":spans,"indents":indents})
}
