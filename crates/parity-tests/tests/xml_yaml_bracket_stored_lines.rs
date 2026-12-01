use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::brackets::{
        BracketDirection::{Backward, Forward},
        BracketMatch, BracketMatchingOptions, bracket_matching, state_bracket_match_decorations,
    },
    language_data::{
        NativeLanguage, NativeSyntax, attached_language_snapshot, xml_language, yaml_language,
    },
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

fn marks(state: &EditorState) -> Value {
    let marks: Vec<_> = state_bracket_match_decorations(state)
        .unwrap()
        .iter(0)
        .map(|mark| {
            (
                mark.from,
                mark.to,
                mark.value.class() == "cm-matchingBracket",
            )
        })
        .collect();
    json!(marks)
}

fn directional_hit(hit: BracketMatch) -> Value {
    json!([
        [hit.start.start, hit.start.end, hit.matched],
        hit.end.map(|end| (end.start, end.end, hit.matched)),
    ])
}

#[test]
fn xml_yaml_brackets_distinguish_content_from_raw_crlf() {
    let mut failures = Vec::new();
    for row in include_str!("fixtures/xml_yaml_bracket_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = row["name"].as_str().unwrap();
        let (language, synchronous, viewport) = match row["language"].as_str().unwrap() {
            "xml" => (
                NativeLanguage::Xml,
                xml_language().extension(),
                xml_language().viewport_extension(),
            ),
            "yaml" => (
                NativeLanguage::Yaml,
                yaml_language().extension(),
                yaml_language().viewport_extension(),
            ),
            other => panic!("unexpected language {other}"),
        };
        let raw = row["input"].as_str();
        let text = raw.map_or_else(
            || {
                let lines: Vec<_> = row["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|line| line.as_str().unwrap())
                    .collect();
                Text::from_lines(&lines)
            },
            Text::new,
        );
        let options = BracketMatchingOptions {
            brackets: row["options"]["brackets"].as_str().map(Into::into),
            max_scan_distance: row["options"]["maxScanDistance"]
                .as_u64()
                .map(|n| usize::try_from(n).unwrap()),
            ..Default::default()
        };
        let config = options.config();
        let create = |support| {
            let mut extensions = vec![support, bracket_matching(options.clone())];
            if let Some(separator) = row["separator"].as_str() {
                extensions.push(LINE_SEPARATOR.of(separator.into()));
            }
            EditorState::create_from_text(text.clone(), None, Extension::group(extensions)).unwrap()
        };
        let mut state = create(synchronous);
        let snapshot = attached_language_snapshot(&state).unwrap();
        let mut view = EditorView::<()>::new(create(viewport));
        assert!(view.force_lr_parsing(language, text.len(), 20_000).unwrap());
        let directional = |at, dir| match snapshot.syntax() {
            NativeSyntax::Yaml(doc) => doc.match_bracket_at(at, dir, config),
            NativeSyntax::Xml(doc) => doc.match_bracket_at(at, dir, config),
            _ => unreachable!(),
        };
        let mut check_caret = |at, expected_marks: &Value, directions: [&Value; 2]| {
            let selection = EditorSelection::single(at, at);
            state
                .update(Transaction::default().with_selection(selection.clone()))
                .unwrap();
            view.set_selection(selection).unwrap();
            for (label, state) in [("synchronous", &state), ("published", view.state())] {
                let actual = marks(state);
                if &actual != expected_marks {
                    failures.push(format!(
                        "{language:?} {name} {label} {at}: expected {expected_marks}, got {actual}"
                    ));
                }
            }
            for (dir, expected) in [Backward, Forward].into_iter().zip(directions) {
                let actual = json!(directional(at, dir).map(directional_hit));
                if &actual != expected {
                    failures.push(format!(
                        "{language:?} {name} {dir:?} {at}: expected {expected}, got {actual}"
                    ));
                }
            }
        };
        for check in row["checks"].as_array().unwrap() {
            let at: usize = serde_json::from_value(check[0].clone()).unwrap();
            check_caret(at, &check[1], [&check[2][0], &check[2][1]]);
        }
        if let Some(raw) = raw {
            // CodeMirror has no position between the two bytes of a raw ending.
            let split = raw.find("\r\n").unwrap() + 1;
            assert!(text.splits_raw_crlf(split));
            check_caret(split, &json!([]), [&Value::Null; 2]);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
