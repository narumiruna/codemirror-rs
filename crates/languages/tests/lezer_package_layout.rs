use codemirror_languages::{
    language::lezer::{ParseError, SyntaxTree},
    language_data::lezer_language,
};
use codemirror_state::{Text, utf16};
use serde_json::{Value, json};

fn snapshot(result: Result<SyntaxTree, ParseError>) -> Value {
    let tree = match result {
        Ok(tree) => tree,
        Err(ParseError::UnexpectedToken { offset, .. }) => return json!(offset),
        Err(error) => panic!("unexpected parser error: {error}"),
    };
    let mut rows = Vec::new();
    let mut nodes = vec![tree.root()];
    while let Some(n) = nodes.pop() {
        rows.push(json!([
            n.term(),
            n.range().start,
            n.range().end,
            n.is_packed()
        ]));
        nodes.extend(n.children().rev());
    }
    rows.into()
}

#[test]
fn configured_parser_and_worker_publish_the_pinned_buffer_membership() {
    for line in include_str!("fixtures/lezer_package_layout.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["pattern"]
            .as_str()
            .unwrap()
            .replace("PAD", &"x".repeat(1025));
        let units: Vec<_> = source.encode_utf16().collect();
        let text = utf16::Text::from_units(&units).unwrap();
        for strict in [true, false] {
            let lang = lezer_language().configure(Some(strict), Some("grammar"));
            let mut unit_job = lang.parse_job_utf16(units.clone());
            let mut byte_job = lang.parse_job(Text::new(&source)).unwrap();
            let pos = |key: &str| row[key].as_u64().unwrap() as usize;
            let stage = snapshot(
                unit_job
                    .advance(pos("cut"), 4096)
                    .map(|s| s.output.unwrap().tree),
            );
            let byte_stage = snapshot(
                byte_job
                    .advance(pos("byteCut"), 4096)
                    .map(|s| s.output.unwrap().tree),
            );
            assert_eq!(
                stage,
                row["stages"][usize::from(strict)],
                "{}",
                row["pattern"]
            );
            assert_eq!(
                byte_stage,
                row["byteStages"][usize::from(strict)],
                "{}",
                row["pattern"]
            );
            if stage.is_number() {
                unit_job = lang.parse_job_utf16(units.clone());
            }
            if byte_stage.is_number() {
                byte_job = lang.parse_job(Text::new(&source)).unwrap();
            }
            let unit_work = unit_job
                .advance(units.len(), 4096)
                .map(|s| s.output.unwrap().tree);
            let byte_work = byte_job
                .advance(source.len(), 4096)
                .map(|s| s.output.unwrap().tree);
            for (path, result, rows, error) in [
                ("units", lang.parse_utf16(&text), "rows", "error"),
                ("unit job", unit_work, "rows", "error"),
                ("bytes", lang.parse(&source), "bytes", "byteError"),
                ("byte job", byte_work, "bytes", "byteError"),
            ] {
                let expected = if strict && row[error].is_number() {
                    error
                } else {
                    rows
                };
                assert_eq!(
                    snapshot(result),
                    row[expected],
                    "{path}: {} strict={strict}",
                    row["pattern"]
                );
            }
        }
    }
}
