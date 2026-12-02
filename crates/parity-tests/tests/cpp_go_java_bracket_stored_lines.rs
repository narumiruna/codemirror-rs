use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::brackets::{
        BracketConfig, BracketDirection, BracketMatch, BracketMatchingOptions, bracket_matching,
        state_bracket_matches,
    },
    language_data::{
        NativeLanguage, NativeSyntax, attached_language_snapshot, cpp_language, go_language,
        java_language,
    },
    view::{EditorView, LrViewportExt},
};
use serde_json::{Value, json};

fn marks(state: &EditorState) -> Value {
    let mut marks = state_bracket_matches(state)
        .unwrap()
        .into_iter()
        .flat_map(|hit| {
            let row = |range: std::ops::Range<usize>| (range.start, range.end, hit.matched);
            [Some(row(hit.start)), hit.end.map(row)]
                .into_iter()
                .flatten()
        })
        .collect::<Vec<_>>();
    marks.sort_unstable();
    json!(marks)
}

fn directional_hit(hit: BracketMatch) -> Value {
    json!([
        [hit.start.start, hit.start.end, hit.matched],
        hit.end.map(|end| (end.start, end.end, hit.matched)),
    ])
}

#[test]
fn cpp_go_java_brackets_distinguish_content_from_raw_crlf() {
    let mut failures = Vec::new();
    for row in include_str!("fixtures/cpp_go_java_bracket_stored_lines.jsonl").lines() {
        let row: Value = serde_json::from_str(row).unwrap();
        let name = &row["name"];
        let (language, synchronous, viewport) = match row["language"].as_str().unwrap() {
            "cpp" => (
                NativeLanguage::Cpp,
                cpp_language().extension(),
                cpp_language().viewport_extension(),
            ),
            "go" => (
                NativeLanguage::Go,
                go_language().extension(),
                go_language().viewport_extension(),
            ),
            "java" => (
                NativeLanguage::Java,
                java_language().extension(),
                java_language().viewport_extension(),
            ),
            _ => unreachable!(),
        };
        let text = if let Some(raw) = row["input"].as_str() {
            Text::new(raw)
        } else {
            let lines: Vec<_> = row["input"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| line.as_str().unwrap())
                .collect();
            Text::from_lines(&lines)
        };
        let pairs = row["options"]["brackets"].as_str();
        let create = |support| {
            let mut extensions = vec![
                support,
                bracket_matching(BracketMatchingOptions {
                    brackets: pairs.map(Into::into),
                    ..Default::default()
                }),
            ];
            if let Some(separator) = row["separator"].as_str() {
                extensions.push(LINE_SEPARATOR.of(separator.into()));
            }
            EditorState::create_from_text(text.clone(), None, Extension::group(extensions)).unwrap()
        };
        let mut state = create(synchronous);
        let snapshot = attached_language_snapshot(&state).unwrap();
        let mut view = EditorView::<()>::new(create(viewport));
        assert!(view.force_lr_parsing(language, text.len(), 20_000).unwrap());
        let config = BracketConfig {
            brackets: pairs.unwrap_or_default(),
            ..Default::default()
        };
        let directional = |at, dir| match snapshot.syntax() {
            NativeSyntax::Cpp(doc) => doc.match_bracket_at(at, dir, config),
            NativeSyntax::Go(doc) => doc.match_bracket_at(at, dir, config),
            NativeSyntax::Java(doc) => doc.match_bracket_at(at, dir, config),
            _ => unreachable!(),
        };
        for check in row["checks"].as_array().unwrap() {
            let at: usize = serde_json::from_value(check[0].clone()).unwrap();
            let selection = EditorSelection::single(at, at);
            state
                .update(Transaction::default().with_selection(selection.clone()))
                .unwrap();
            view.set_selection(selection).unwrap();
            for (label, state) in [("synchronous", &state), ("published", view.state())] {
                let actual = marks(state);
                if actual != check[1] {
                    failures.push(format!(
                        "{language:?} {name} {label} {at}: expected {}, got {actual}",
                        check[1]
                    ));
                }
            }
            for (index, dir) in [BracketDirection::Backward, BracketDirection::Forward]
                .into_iter()
                .enumerate()
            {
                let actual = json!(directional(at, dir).map(directional_hit));
                let expected = &check[2][index];
                if &actual != expected {
                    failures.push(format!(
                        "{language:?} {name} {dir:?} {at}: expected {expected}, got {actual}"
                    ));
                }
            }
        }
        if let Some(raw) = row["input"].as_str() {
            // CodeMirror compresses CRLF to LF. There is no JS position for
            // this physical byte boundary in the native raw input.
            let at = raw.find("\r\n").unwrap() + 1;
            state
                .update(Transaction::default().with_selection(EditorSelection::single(at, at)))
                .unwrap();
            assert_eq!(marks(&state), json!([]));
            assert_eq!(directional(at, BracketDirection::Backward), None);
            assert_eq!(directional(at, BracketDirection::Forward), None);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
