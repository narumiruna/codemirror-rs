use std::{ops::Range, sync::Arc};

use codemirror_language::brackets::{
    BracketConfig, BracketDirection, BracketMatch, BracketMatchDecision, BracketMatchingOptions,
    bracket_match_provider, bracket_matching, directional_bracket_near, match_bracket,
    match_configured_editor_text, match_named_siblings, named_delimiter,
    state_bracket_match_decorations, state_bracket_matches,
};
use codemirror_state::{EditorSelection, EditorState, Extension, Text};
use serde_json::{Value, json};

fn snapshot(hit: Option<BracketMatch>) -> Value {
    let bytes = |range: Range<usize>| [range.start, range.end];
    hit.map_or(Value::Null, |hit| {
        json!([bytes(hit.start), hit.end.map(bytes), hit.matched])
    })
}

// Use the same named siblings as the browser fixture. Each node spans two
// bytes so the plain scan cannot accidentally stand in for a marked match.
fn named_match(
    len: usize,
    pos: usize,
    direction: BracketDirection,
    pairs: &str,
) -> Option<BracketMatch> {
    use BracketDirection::{Backward, Forward};
    let (start, name) = match direction {
        Forward if pos < 2 => (0..2, "<"),
        Backward if pos > len - 2 => (len - 2..len, ">"),
        _ => return None,
    };
    Some(match_named_siblings(
        start,
        direction,
        named_delimiter(name, direction, pairs)?,
        ["<", ">"].into_iter(),
        |name| (if name == "<" { 0..2 } else { len - 2..len }, name),
        |name, dir| named_delimiter(name, dir, pairs).is_some(),
    ))
}

fn check_fixture(syntax: bool) {
    for line in include_str!("fixtures/bracket_utf16_pairs.jsonl").lines() {
        let case: Value = serde_json::from_str(line).unwrap();
        if case["syntax"] != syntax {
            continue;
        }
        let text = Text::new(case["source"].as_str().unwrap());
        let pairs = case["brackets"].as_str().unwrap();
        let pos = usize::try_from(case["pos"].as_u64().unwrap()).unwrap();
        let dir = if case["dir"] == -1 {
            BracketDirection::Backward
        } else {
            BracketDirection::Forward
        };
        let options = BracketMatchingOptions {
            brackets: Some(Arc::from(pairs)),
            ..BracketMatchingOptions::default()
        };
        let direct = if syntax {
            named_match(text.len(), pos, dir, pairs)
        } else {
            match_configured_editor_text(&text, pos, dir, options.config(), |_| true)
        };
        assert_eq!(snapshot(direct), case["hit"], "directional match: {line}");

        let provider = |use_syntax| {
            bracket_match_provider(move |state, context, head| {
                let config = context.config();
                BracketMatchDecision::Handled(directional_bracket_near(
                    state.text().as_str(),
                    head,
                    config.after_cursor,
                    |pos, dir| {
                        if use_syntax {
                            named_match(state.text().len(), pos, dir, config.brackets)
                        } else {
                            context.scan(pos, dir, |_| true)
                        }
                    },
                ))
            })
        };
        let state = EditorState::create_from_text(
            text,
            Some(EditorSelection::single(pos, pos)),
            Extension::group([
                bracket_matching(options),
                if syntax {
                    provider(true)
                } else {
                    Extension::default()
                },
            ]),
        )
        .unwrap();
        if !syntax {
            let mut with_provider = state.clone();
            with_provider
                .update(
                    codemirror_state::Transaction::default()
                        .with_effects([provider(false).append()]),
                )
                .unwrap();
            assert_eq!(
                state_bracket_matches(&state),
                state_bracket_matches(&with_provider),
                "provider scan: {line}"
            );
        }
        let marks = state_bracket_match_decorations(&state).unwrap();
        let marks: Vec<_> = marks
            .iter(0)
            .map(|mark| json!([mark.from, mark.to, mark.value.class()]))
            .collect();
        assert_eq!(json!(marks), case["marks"], "editor marks: {line}");
    }
}

#[test]
fn configured_plain_brackets_count_pair_indices_in_utf16() {
    check_fixture(false);
}

#[test]
fn configured_named_brackets_count_pair_indices_in_utf16() {
    check_fixture(true);
}

#[test]
fn complete_supplementary_pairs_keep_native_byte_ranges() {
    use BracketDirection::{Backward, Forward};
    let text = Text::new("🙂x🙃");
    let config = BracketConfig {
        brackets: "🙂🙃<>",
        ..BracketConfig::default()
    };
    let expected = BracketMatch {
        start: 0..4,
        end: Some(5..9),
        matched: true,
    };
    assert_eq!(
        match_configured_editor_text(&text, 0, Forward, config, |_| true),
        Some(expected)
    );
    assert_eq!(
        named_delimiter("🙂", Forward, config.brackets),
        Some(Some("🙃"))
    );
    assert_eq!(
        named_delimiter("🙃", Backward, config.brackets),
        Some(Some("🙂"))
    );
    let mixed = BracketConfig {
        brackets: "🙂<>",
        ..config
    };
    assert_eq!(
        match_configured_editor_text(&text, 0, Forward, mixed, |_| true),
        None
    );
    assert_eq!(named_delimiter("🙂", Forward, mixed.brackets), None);
}

#[test]
fn standalone_byte_matcher_keeps_scalar_pairs() {
    let text = Text::new("😀x<");
    let config = BracketConfig {
        brackets: "😀<>",
        ..BracketConfig::default()
    };
    assert_eq!(
        match_bracket(&text, 0, BracketDirection::Forward, config, |_, _| true),
        Some(BracketMatch {
            start: 0..4,
            end: Some(5..6),
            matched: true,
        })
    );
}
