use codemirror_rs::{
    EditorSelection, EditorState, Extension, LINE_SEPARATOR, Text, Transaction,
    language::brackets::{
        BracketConfig, BracketDirection,
        BracketDirection::{Backward, Forward},
        BracketMatch, BracketMatchingOptions, bracket_matching, state_bracket_match_decorations,
        state_bracket_matches,
    },
    language_data::{
        NativeLanguage, NativeSyntax, attached_language_snapshot, lezer_language, rust_language,
        wast_language,
    },
    view::{EditorView, LrViewportExt, WastViewportExt},
};
use serde_json::{Value, json};

fn query(
    syntax: &NativeSyntax,
    pos: usize,
    dir: Option<BracketDirection>,
    config: BracketConfig<'_>,
) -> Option<BracketMatch> {
    match (syntax, dir) {
        (NativeSyntax::Rust(doc), None) => doc.bracket_near_with_config(pos, config),
        (NativeSyntax::Rust(doc), Some(dir)) => doc.match_bracket_at(pos, dir, config),
        (NativeSyntax::Wast(doc), None) => doc.bracket_near_with_config(pos, config),
        (NativeSyntax::Wast(doc), Some(dir)) => doc.match_bracket(pos, dir, config),
        (NativeSyntax::LezerGrammar(doc), None) => doc.bracket_near_with_config(pos, config),
        (NativeSyntax::LezerGrammar(doc), Some(dir)) => doc.match_bracket_at(pos, dir, config),
        _ => panic!("unexpected syntax"),
    }
}

fn encode(hit: Option<BracketMatch>) -> Value {
    let span = |range: std::ops::Range<usize>| [range.start, range.end];
    hit.map_or(Value::Null, |hit| {
        json!([span(hit.start), hit.end.map(span), hit.matched])
    })
}

fn verify(mode: &str, sync: Extension, viewport: Extension) {
    let rows = include_str!("fixtures/lr_bracket_stored_lines.jsonl")
        .lines()
        .map(|row| serde_json::from_str::<Value>(row).unwrap())
        .filter(|row| row["mode"] == mode);
    for row in rows {
        let name = &row["name"];
        let (text, line_policy) = if let Some(lines) = row["lines"].as_array() {
            let lines: Vec<_> = lines.iter().map(|line| line.as_str().unwrap()).collect();
            (
                Text::from_lines(&lines),
                LINE_SEPARATOR.of(row["separator"].as_str().unwrap().into()),
            )
        } else {
            (
                Text::new(row["source"].as_str().unwrap()),
                Extension::default(),
            )
        };
        let opts = &row["options"];
        let options = BracketMatchingOptions {
            brackets: opts["brackets"].as_str().map(Into::into),
            after_cursor: opts["afterCursor"].as_bool(),
            max_scan_distance: serde_json::from_value(opts["maxScanDistance"].clone()).unwrap(),
            ..Default::default()
        };
        let config = options.config();
        let create = |support| {
            EditorState::create_from_text(
                text.clone(),
                None,
                Extension::group([
                    line_policy.clone(),
                    bracket_matching(options.clone()),
                    support,
                ]),
            )
            .unwrap()
        };
        let mut state = create(sync.clone());
        let snapshot = attached_language_snapshot(&state).unwrap();
        let syntax = snapshot.syntax();
        let mut view = EditorView::<()>::new(create(viewport.clone()));
        assert!(attached_language_snapshot(view.state()).is_none());
        assert!(
            match mode {
                "rust" => view
                    .force_lr_parsing(NativeLanguage::Rust, text.len(), 20_000)
                    .unwrap(),
                "wast" => view.force_wast_parsing(text.len(), 20_000).unwrap(),
                "lezer" => view.force_lezer_parsing(text.len(), 20_000).unwrap(),
                _ => unreachable!(),
            },
            "{mode}: {name}"
        );

        for check in row["checks"].as_array().unwrap() {
            let pos = serde_json::from_value::<usize>(check[0].clone()).unwrap();
            let label = format!("{mode}: {name} at {pos}");
            let selection = EditorSelection::single(pos, pos);
            state
                .update(Transaction::default().with_selection(selection.clone()))
                .unwrap();
            view.set_selection(selection).unwrap();

            assert_eq!(
                encode(query(syntax, pos, None, config)),
                check[1],
                "{label}: direct caret"
            );
            for (i, dir) in [Backward, Forward].into_iter().enumerate() {
                assert_eq!(
                    encode(query(syntax, pos, Some(dir), config)),
                    check[2][i],
                    "{label}: {dir:?}"
                );
            }
            for (state, path) in [(&state, "synchronous"), (view.state(), "published")] {
                let hits = state_bracket_matches(state).unwrap();
                assert!(hits.len() <= 1, "{label}: {path}");
                assert_eq!(
                    encode(hits.into_iter().next()),
                    check[1],
                    "{label}: {path} caret"
                );
                let marks = state_bracket_match_decorations(state).unwrap();
                let marks: Vec<_> = marks
                    .iter(0)
                    .map(|mark| {
                        let matched = match mark.value.class() {
                            "cm-matchingBracket" => true,
                            "cm-nonmatchingBracket" => false,
                            class => panic!("{label}: unexpected {path} mark {class}"),
                        };
                        (mark.from, mark.to, matched)
                    })
                    .collect();
                assert_eq!(json!(marks), check[3], "{label}: {path} marks");
            }
        }
        if let Some(source) = row["source"].as_str() {
            // Unlike content CRLF, a raw ending has no caret between its bytes.
            // Neither byte may serve as half of a bracket range.
            let mid = source.find('\n').unwrap();
            let open = source.rfind('(').unwrap();
            assert!(text.splits_raw_crlf(mid));
            for brackets in ["(\r", "(\n"] {
                let config = BracketConfig {
                    brackets,
                    ..BracketConfig::default()
                };
                for dir in [None, Some(Backward), Some(Forward)] {
                    assert_eq!(
                        query(syntax, mid, dir, config),
                        None,
                        "{mode}: raw split {dir:?}"
                    );
                }
                assert_eq!(
                    query(syntax, open, Some(Forward), config),
                    Some(BracketMatch {
                        start: open..open + 1,
                        end: None,
                        matched: false,
                    }),
                    "{mode}: raw half endpoint {brackets:?}"
                );
                assert_eq!(
                    query(syntax, mid + 1, Some(Backward), config),
                    None,
                    "{mode}: raw half start"
                );
            }
        }
    }
}

#[test]
fn rust_stored_bracket_queries_match_the_pin() {
    let lang = rust_language();
    verify("rust", lang.extension(), lang.viewport_extension());
}

#[test]
fn wast_stored_bracket_queries_match_the_pin() {
    let lang = wast_language();
    verify("wast", lang.extension(), lang.viewport_extension().unwrap());
}

#[test]
fn lezer_grammar_stored_bracket_queries_match_the_pin() {
    let lang = lezer_language();
    verify(
        "lezer",
        lang.extension(),
        lang.viewport_extension().unwrap(),
    );
}
