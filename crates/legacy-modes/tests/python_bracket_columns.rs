use codemirror_language::{StreamDocument, StreamLanguage, StreamSettings};
use codemirror_legacy_modes::{
    LegacyMode,
    legacy_modes::{LegacyPythonConfig, mk_python},
};
use codemirror_state::{Change, ChangeSet, Text};
use codemirror_stream_parser::stream_parser::{StreamParser, Tokenizer};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/python_bracket_columns.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn indentations(doc: &StreamDocument<'_, impl StreamParser>) -> Value {
    let source = doc.text().as_str();
    let indents: Vec<_> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(i, _)| i + 1))
        .map(|pos| json!([pos, doc.indentation(pos, Default::default()).unwrap()]))
        .collect();
    json!(indents)
}

fn check_case<M: StreamParser>(mode: &M, language: &StreamLanguage<M>, case: &Value) -> Value {
    let settings = StreamSettings::default();
    let source = case["source"].as_str().unwrap();
    let tokens: Vec<_> = Tokenizer::new(mode, source, settings.tab_size, settings.indent_unit)
        .map(|token| {
            let token = token.unwrap();
            assert_eq!(token.text, &source[token.range.clone()]);
            json!([token.range.start, token.range.end, token.style])
        })
        .collect();
    assert_eq!(json!(tokens), case["tokens"], "{}: tokens", case["id"]);

    let doc = language.parse(Text::new(source), settings).unwrap();
    indentations(&doc)
}

#[test]
fn matches_pinned_python_bracket_alignment() {
    let configured = mk_python(LegacyPythonConfig {
        hanging_indent: Some(5),
        ..LegacyPythonConfig::default()
    });
    let language = configured.language();
    let mismatches: Vec<_> = cases()
        .filter_map(|case| {
            let actual = match case["mode"].as_str().unwrap() {
                "python" => check_case(&LegacyMode::Python, LegacyMode::Python.language(), &case),
                "cython" => check_case(&LegacyMode::Cython, LegacyMode::Cython.language(), &case),
                "configured" => check_case(&configured, &language, &case),
                name => panic!("unexpected mode: {name}"),
            };
            (actual != case["indents"])
                .then(|| format!("{}: expected {}, got {actual}", case["id"], case["indents"]))
        })
        .collect();
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn replacing_a_scalar_updates_configured_python_alignment() {
    let bmp = cases().find(|case| case["id"] == "edit-bmp").unwrap();
    let supplementary = cases()
        .find(|case| case["id"] == "edit-supplementary")
        .unwrap();
    let source = bmp["source"].as_str().unwrap();
    let language = mk_python(LegacyPythonConfig {
        hanging_indent: Some(5),
        ..LegacyPythonConfig::default()
    })
    .language();
    let mut doc = language
        .parse(Text::new(source), StreamSettings::default())
        .unwrap();
    assert_eq!(indentations(&doc), bmp["indents"]);

    let from = source.find('β').unwrap();
    for (old, new, expected) in [('β', '🧪', &supplementary), ('🧪', 'β', &bmp)] {
        let change = Change::new(from..from + old.len_utf8(), new.to_string());
        doc.apply_changes(&ChangeSet::single(change).unwrap())
            .unwrap();
        assert_eq!(doc.text().as_str(), expected["source"].as_str().unwrap());
        assert_eq!(
            indentations(&doc),
            expected["indents"],
            "{}",
            expected["id"]
        );
    }
}
