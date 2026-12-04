use std::ops::Range;

use codemirror_commands::utf16::CommentTokens;
use codemirror_languages::language::{
    css::css_language,
    html::{html_language, html_syntax_utf16},
    javascript::{JavascriptOptions, javascript_language},
    jinja::{jinja_language, jinja_syntax_utf16},
    lezer::{select_lr_parent_syntax_utf16, unit_highlight_snapshot},
    liquid::{liquid_language, liquid_syntax_utf16},
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn bounds(ranges: impl IntoIterator<Item = Range<usize>>) -> Value {
    json!(ranges.into_iter().map(span).collect::<Vec<_>>())
}

fn from_units(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}

#[test]
fn edited_overlay_keeps_original_ranges_and_updates_nested_mounts() {
    let source = "{{ head }}<script>call({{ arg }}x)</script><style>p{color:red}</style>\
                  <box style=\"color:red\">x</box>{{ tail }}";
    let open = source.find("<box").unwrap() + 1;
    let close = source.find("</box").unwrap() + 2;
    let at = open + 2;
    let gap: Vec<_> = "{{ hole }}".encode_utf16().collect();
    let units: Vec<_> = source.encode_utf16().collect();
    let html = html_language();
    for lang in [jinja_language(), liquid_language()] {
        let enabled = lang.with_html_overlay();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            enabled.utf16_extension(),
        )
        .unwrap();
        let js = javascript_language(JavascriptOptions::default());
        assert!(
            js.is_active_at_utf16(&state, source.find("call(").unwrap(), Assoc::After)
                .unwrap()
        );
        let css = css_language();
        for at in [
            source.find("p{color:").unwrap(),
            source.find("style=\"").unwrap() + "style=\"".len(),
        ] {
            assert!(css.is_active_at_utf16(&state, at, Assoc::After).unwrap());
        }
        let tags = |state: &EditorState| {
            match_brackets(state, open, Assoc::After, BracketConfig::default())
                .unwrap()
                .map(|found| (found.start, found.end, found.matched))
        };
        let original = Some((open..open + 3, Some(close..close + 3), true));
        assert_eq!(tags(&state), original);
        let change = ChangeSet::of(
            state.text().len(),
            [Change::new(at..at, Text::from_lines(&[&gap]).unwrap())],
        )
        .unwrap();
        let applied = state.update(&change, None).unwrap();
        assert_eq!(
            tags(&applied.state),
            Some((
                open..open + 3 + gap.len(),
                Some(close + gap.len()..close + gap.len() + 3),
                true
            ))
        );
        assert!(
            lang.is_active_at_utf16(&applied.state, at, Assoc::After)
                .unwrap()
        );
        assert!(
            html.is_active_at_utf16(&applied.state, at, Assoc::Before)
                .unwrap()
        );
        assert_eq!(tags(&state), original);
        let restored = applied.state.update(&applied.inverse, None).unwrap().state;
        assert_eq!(tags(&restored), original);
    }
}

#[test]
fn mounted_services_match_sha512_verified_wrappers() {
    for row in include_str!("fixtures/template_html_unit_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["kind"] == "state")
    {
        let lang = match row["grammar"].as_str().unwrap() {
            "jinja" => jinja_language(),
            "liquid" => liquid_language(),
            grammar => panic!("unexpected grammar {grammar}"),
        };
        let html = html_language();
        let label = format!("{} {}", lang.name(), row["label"]);
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default()
                    .with_line_separator(&[b'|' as u16])
                    .into(),
                lang.with_html_overlay().utf16_extension(),
                lang.utf16_data(LanguageData::default().with("probe", lang.name())),
                html.utf16_data(LanguageData::default().with("probe", "html")),
            ]),
        )
        .unwrap();
        assert_eq!(state.text(), &doc);
        assert!(html_syntax_utf16(&state).unwrap().is_none(), "{label}");
        let syntax = jinja_syntax_utf16(&state)
            .unwrap()
            .or_else(|| liquid_syntax_utf16(&state).unwrap())
            .unwrap();
        let overlay = syntax.html_overlay();
        let ranges = overlay.map_or(&[][..], |html| html.included_ranges());
        assert_eq!(bounds(ranges.iter().cloned()), row["ranges"], "{label}");
        assert_eq!(
            bounds(html.find_regions_utf16(&state).unwrap()),
            row["ranges"],
            "{label}"
        );
        assert_eq!(
            bounds(lang.find_regions_utf16(&state).unwrap()),
            row["regions"],
            "{label}"
        );

        let mut data = Vec::<(usize, [Value; 2])>::new();
        let mut brackets = Vec::new();
        for at in 0..=doc.len() {
            let sides = [Assoc::Before, Assoc::After];
            let rows = sides.map(|side| {
                let word_chars = state.language_data_at::<Vec<u16>>("wordChars", at, side).unwrap();
                let comments = state.language_data_at::<CommentTokens>("commentTokens", at, side).unwrap();
                json!([
                    html.is_active_at_utf16(&state, at, side).unwrap(),
                    lang.is_active_at_utf16(&state, at, side).unwrap(),
                    state.language_data_at::<&str>("probe", at, side).unwrap(),
                    word_chars.iter().map(|units| from_units(units)).collect::<Vec<_>>(),
                    comments.iter().map(|tokens| match (&tokens.line, &tokens.block) {
                        (Some(line), None) => json!({"line": from_units(line)}),
                        (None, Some((open, close))) => json!({"block": {"open": from_units(open), "close": from_units(close)}}),
                        _ => panic!("unexpected comment data: {tokens:?}"),
                    }).collect::<Vec<_>>(),
                ])
            });
            if data.last().is_none_or(|(_, last)| last != &rows) {
                data.push((at, rows));
            }
            for (direction, side) in [-1, 1].into_iter().zip(sides) {
                if let Some(found) =
                    match_brackets(&state, at, side, BracketConfig::default()).unwrap()
                {
                    brackets.push(json!([
                        at,
                        direction,
                        span(found.start),
                        found.end.map(span),
                        found.matched
                    ]));
                }
            }
        }
        assert_eq!(json!(data), row["data"], "{label} data");
        assert_eq!(json!(brackets), row["brackets"], "{label} brackets");

        let context = IndentContext::new(&state, IndentOptions::default()).unwrap();
        let mut folds = Vec::new();
        let mut indents = Vec::new();
        for n in 1..=doc.line_count() {
            let line = doc.line(n).unwrap().range;
            indents.push(get_indentation(&context, line.start).unwrap());
            folds.push(foldable(&state, line).map(span));
        }
        assert_eq!(json!(indents), row["indents"], "{label} indentation");
        assert_eq!(json!(folds), row["folds"], "{label} folds");
        for query in row["simulated"].as_array().unwrap() {
            let (at, expected): (usize, [Option<usize>; 2]) =
                serde_json::from_value(query.clone()).unwrap();
            let actual = [false, true].map(|simulate_double_break| {
                let context = IndentContext::new(
                    &state,
                    IndentOptions {
                        simulate_break: Some(at),
                        simulate_double_break,
                        ..Default::default()
                    },
                )
                .unwrap();
                get_indentation(&context, at).unwrap()
            });
            assert_eq!(actual, expected, "{label} simulated indent at {at}");
        }

        for query in row["parents"].as_array().unwrap() {
            let at = query[0].as_u64().unwrap() as usize;
            let selected = state
                .update(
                    &ChangeSet::of(doc.len(), []).unwrap(),
                    Some(EditorSelection::single(at, at)),
                )
                .unwrap()
                .state;
            let actual = select_lr_parent_syntax_utf16(&selected)
                .unwrap()
                .map(|plan| {
                    let main = plan.selection.unwrap().main();
                    [main.from(), main.to()]
                });
            assert_eq!(json!(actual), query[1], "{label} parent at {at}");
        }

        let highlights = unit_highlight_snapshot(&state).unwrap().unwrap();
        for query in row["highlights"].as_array().unwrap() {
            let [start, end]: [usize; 2] = serde_json::from_value(query[0].clone()).unwrap();
            let mut spans: Vec<(usize, usize, String)> = Vec::new();
            for item in highlights.highlights(start..end).unwrap() {
                let tags = item
                    .tags
                    .iter()
                    .map(|tag| {
                        assert!(tag.modifiers().is_empty(), "{label} {tag:?}");
                        tag.name()
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let [from, to] = span(item.range);
                if let Some(last) = spans
                    .last_mut()
                    .filter(|last| last.1 == from && last.2 == tags)
                {
                    last.1 = to;
                } else {
                    spans.push((from, to, tags));
                }
            }
            assert_eq!(
                json!(spans),
                query[1],
                "{label} highlights at {start}..{end}"
            );
        }
        for range in ranges {
            assert_eq!(
                highlights.highlight_context(range.clone()),
                overlay.unwrap().tree().highlight_context(),
                "{label}"
            );
        }
        for pair in ranges.windows(2) {
            assert_eq!(
                highlights.highlight_context(pair[0].end..pair[1].start),
                syntax.tree().highlight_context(),
                "{label}"
            );
            assert_eq!(
                highlights.highlight_context(pair[0].start..pair[1].end),
                None,
                "{label}"
            );
        }
    }
}
