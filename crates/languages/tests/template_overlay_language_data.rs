use codemirror_languages::language::{
    css::css_language,
    html::html_language,
    javascript::{JavascriptOptions, javascript_language},
    jinja::jinja_language,
    liquid::liquid_language,
    php::php_language,
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn text(lines: &Value) -> Text {
    let units: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn check(state: &EditorState, snapshot: &Value, grammar: &str, phase: &str) {
    assert_eq!(state.text(), &text(&snapshot["lines"]), "{grammar} {phase}");
    let ranges: Vec<_> = html_language()
        .find_regions_utf16(state)
        .unwrap()
        .into_iter()
        .map(|range| [range.start, range.end])
        .collect();
    assert_eq!(json!(ranges), snapshot["ranges"], "{grammar} {phase}");
    for (index, side) in [(0, -1.0), (2, 1.0), (1, 0.0), (1, -0.0)] {
        let expected = snapshot["data"][index].as_str().unwrap();
        assert_eq!(expected.len(), state.text().len() + 1);
        for (at, probe) in expected.chars().enumerate() {
            let numeric = state
                .language_data_at_with_side::<char>("probe", at, side)
                .unwrap();
            assert_eq!(numeric, [probe], "{grammar} {phase} at {at}, side {side}");
            if side != 0.0 {
                let assoc = if side < 0.0 {
                    Assoc::Before
                } else {
                    Assoc::After
                };
                assert_eq!(
                    state.language_data_at::<char>("probe", at, assoc).unwrap(),
                    numeric
                );
            }
        }
    }
}

#[test]
fn numeric_sides_follow_stock_overlay_lifecycle() {
    let probe = |name| LanguageData::default().with("probe", name);
    for row in include_str!("fixtures/template_overlay_language_data.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(row).unwrap();
        let grammar = row["grammar"].as_str().unwrap();
        let (overlay, outer_data) = if grammar == "php" {
            let php = php_language();
            (
                php.with_stock_html_overlay().utf16_extension(),
                php.utf16_data(probe('O')),
            )
        } else {
            let template = match grammar {
                "jinja" => jinja_language(),
                "liquid" => liquid_language(),
                _ => panic!("unknown grammar {grammar}"),
            };
            (
                template.with_html_overlay().utf16_extension(),
                template.utf16_data(probe('O')),
            )
        };
        let doc = text(&row["before"]["lines"]);
        let start = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default()
                    .with_line_separator(&[b'|' as u16])
                    .into(),
                overlay,
                outer_data,
                html_language().utf16_data(probe('H')),
                css_language().utf16_data(probe('C')),
                javascript_language(JavascriptOptions::default()).utf16_data(probe('J')),
            ]),
        )
        .unwrap();
        check(&start, &row["before"], grammar, "initial");

        let from = row["edit"]["from"].as_u64().unwrap() as usize;
        let insert = text(&row["edit"]["insert"]);
        let edit = ChangeSet::of(doc.len(), [Change::new(from..from, insert.clone())]).unwrap();
        let applied = start.update(&edit, None).unwrap();
        check(&applied.state, &row["after"], grammar, "split pair");

        let remove_html = ChangeSet::of(
            applied.state.text().len(),
            [Change::new(0..applied.state.text().len(), insert)],
        )
        .unwrap();
        let template_only = applied.state.update(&remove_html, None).unwrap().state;
        check(&template_only, &row["withoutHtml"], grammar, "no overlay");
        let restored = applied.state.update(&applied.inverse, None).unwrap().state;
        check(&restored, &row["before"], grammar, "restored");
        check(&applied.state, &row["after"], grammar, "retained edit");
        check(&start, &row["before"], grammar, "retained initial");
    }
}
