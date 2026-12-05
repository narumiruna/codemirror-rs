use std::{ops::Range, sync::Arc};

use codemirror_languages::language::{
    html::{html_language, html_syntax_utf16},
    lezer::{ParseError, SyntaxNode, select_lr_parent_syntax_utf16, unit_highlight_snapshot},
    php::{PhpLanguage, PhpTop, php_language, php_syntax_utf16},
    utf16::{
        BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
    },
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
    },
};
use serde_json::{Value, json};

fn records(kind: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/php_stock_html_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["kind"] == kind)
}

fn lines(value: &Value) -> Text {
    let units: Vec<Vec<u16>> = serde_json::from_value(value.clone()).unwrap();
    Text::from_lines(&units.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn nodes(root: SyntaxNode<'_>) -> Vec<Value> {
    let mut stack = vec![(0, root)];
    let mut rows = Vec::new();
    while let Some((depth, node)) = stack.pop() {
        let [start, end] = span(node.range());
        rows.push(json!([depth, node.term(), node.name(), start, end]));
        stack.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    rows
}

fn state_for(doc: &Text, language: &PhpLanguage) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default()
                .with_line_separator(&[b'|' as u16])
                .into(),
            language.utf16_extension(),
            html_language().utf16_data(LanguageData::default().with("probe", "html")),
            php_language().utf16_data(LanguageData::default().with("probe", "php")),
        ]),
    )
}

fn check(state: &EditorState, expected: &Value, name: &str) {
    let php = php_language();
    let html = html_language();
    let syntax = php_syntax_utf16(state).unwrap().unwrap();
    assert_eq!(syntax.text(), state.text(), "{name} source");
    assert!(
        html_syntax_utf16(state).unwrap().is_none(),
        "{name} direct HTML"
    );
    assert_eq!(
        json!(nodes(syntax.tree().root())),
        expected["host"],
        "{name} host"
    );
    let overlay = syntax.html();
    let ranges = overlay.map_or(&[][..], |html| html.ranges());
    let bounds = || ranges.iter().cloned().map(span).collect::<Vec<_>>();
    assert_eq!(json!(bounds()), expected["ranges"], "{name} overlay ranges");
    assert_eq!(
        json!(overlay.map(|html| nodes(html.root()))),
        expected["html"],
        "{name} HTML"
    );
    if let Some(html) = overlay {
        assert_eq!(
            html.tree().root().range(),
            0..ranges.last().unwrap().end - ranges[0].start
        );
        assert_eq!(
            html.root().range(),
            ranges[0].start..ranges.last().unwrap().end
        );
    }
    let regions =
        |regions: Vec<Range<usize>>| json!(regions.into_iter().map(span).collect::<Vec<_>>());
    assert_eq!(
        regions(html.find_regions_utf16(state).unwrap()),
        expected["htmlRegions"],
        "{name} HTML regions"
    );
    assert_eq!(
        regions(php.find_regions_utf16(state).unwrap()),
        expected["phpRegions"],
        "{name} PHP regions"
    );
    for probe in expected["probes"].as_array().unwrap() {
        let at = probe[0].as_u64().unwrap() as usize;
        let found = [Assoc::Before, Assoc::After].map(|side| {
            let word_chars: Vec<_> = state
                .language_data_at::<Vec<u16>>("wordChars", at, side)
                .unwrap()
                .iter()
                .map(|units| String::from_utf16(units).unwrap())
                .collect();
            json!([
                html.is_active_at_utf16(state, at, side).unwrap(),
                php.is_active_at_utf16(state, at, side).unwrap(),
                state.language_data_at::<&str>("probe", at, side).unwrap(),
                word_chars,
            ])
        });
        assert_eq!(json!(found), probe[1], "{name} metadata at {at}");
    }
    let mut folds = Vec::new();
    let mut indents = Vec::new();
    let context = IndentContext::new(state, IndentOptions::default()).unwrap();
    for n in 1..=state.text().line_count() {
        let range = state.text().line(n).unwrap().range;
        indents.push(get_indentation(&context, range.start).unwrap());
        folds.push(foldable(state, range).map(span));
    }
    assert_eq!(json!(folds), expected["folds"], "{name} folds");
    assert_eq!(json!(indents), expected["indents"], "{name} indentation");
    for query in expected["brackets"].as_array().unwrap() {
        let at = query[0].as_u64().unwrap() as usize;
        let side = if query[1] == 1 {
            Assoc::After
        } else {
            Assoc::Before
        };
        let found = match_brackets(state, at, side, BracketConfig::default())
            .unwrap()
            .map(|found| json!([span(found.start), found.end.map(span), found.matched]));
        assert_eq!(json!(found), query[2], "{name} {side:?} bracket at {at}");
    }
    for query in expected["parents"].as_array().unwrap() {
        let at = query[0].as_u64().unwrap() as usize;
        let selected = state
            .update(
                &ChangeSet::of(state.text().len(), []).unwrap(),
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
        assert_eq!(json!(actual), query[1], "{name} parent at {at}");
    }
    let highlight = unit_highlight_snapshot(state).unwrap().unwrap();
    let mut highlights: Vec<(usize, usize, String)> = Vec::new();
    for item in highlight.highlights(0..state.text().len()).unwrap() {
        let range = item.range;
        let tags = item
            .tags
            .iter()
            .map(|tag| tag.name())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(last) = highlights
            .last_mut()
            .filter(|last| last.1 == range.start && last.2 == tags)
        {
            last.1 = range.end;
        } else {
            highlights.push((range.start, range.end, tags));
        }
    }
    assert_eq!(
        json!(highlights),
        expected["highlights"],
        "{name} highlights"
    );
    for range in ranges {
        assert_eq!(
            highlight.highlight_context(range.clone()),
            overlay.unwrap().tree().highlight_context()
        );
    }
    for pair in ranges.windows(2) {
        let gap = pair[0].end..pair[1].start;
        // The end of the left overlay does not take ownership of this gap.
        assert_eq!(
            highlight.highlight_context(gap),
            syntax.tree().highlight_context()
        );
        assert_eq!(
            highlight.highlight_context(pair[0].start..pair[1].end),
            None
        );
    }
}

#[test]
fn stock_states_match_the_offline_runtime() {
    for row in records("state") {
        let name = row["name"].as_str().unwrap();
        let bare = php_language();
        let stock = bare.with_stock_html_overlay();
        let language = match row["mode"].as_str().unwrap() {
            "stock" => stock,
            "bare" => bare.clone(),
            "program" => stock.configure(Some(PhpTop::Program), None),
            "strict" => stock.configure(None, Some(true)),
            mode => panic!("unknown mode {mode}"),
        };
        let doc = lines(&row["lines"]);
        let state = state_for(&doc, &language).unwrap();
        let previous = php_syntax_utf16(&state).unwrap().unwrap();
        let raw = language.parse_utf16(&doc.to_units()).unwrap();
        assert_eq!(
            nodes(raw.root()),
            nodes(previous.tree().root()),
            "{name} direct parse"
        );
        check(&state, &row["before"], name);
        let selection_only = state
            .update(
                &ChangeSet::of(doc.len(), []).unwrap(),
                Some(EditorSelection::single(doc.len(), doc.len())),
            )
            .unwrap()
            .state;
        assert!(Arc::ptr_eq(
            &previous,
            &php_syntax_utf16(&selection_only).unwrap().unwrap()
        ));
        let update = &row["update"];
        if !update.is_null() {
            let offset = |key: &str| update[key].as_u64().unwrap() as usize;
            let units: Vec<u16> = serde_json::from_value(update["insert"].clone()).unwrap();
            let insert = Text::from_lines(&[&units]).unwrap();
            let change = ChangeSet::of(
                doc.len(),
                [Change::new(offset("from")..offset("to"), insert)],
            )
            .unwrap();
            let applied = state.update(&change, None).unwrap();
            let next = php_syntax_utf16(&applied.state).unwrap().unwrap();
            assert!(!Arc::ptr_eq(&previous, &next));
            assert_eq!(applied.state.text(), &lines(&update["lines"]));
            check(&applied.state, &update["result"], name);
            let restored = applied.state.update(&applied.inverse, None).unwrap().state;
            assert_eq!(restored.text(), &doc);
            check(&restored, &row["before"], name);
        }
        assert_eq!(state.text(), &doc);
        assert!(Arc::ptr_eq(
            &previous,
            &php_syntax_utf16(&state).unwrap().unwrap()
        ));
        check(&state, &row["before"], name);
    }
}

fn strict_offset(error: EditError) -> usize {
    match error {
        EditError::Configuration(ConfigurationError::StrictSyntax(
            ParseError::UnexpectedToken { offset, .. },
        )) => offset,
        _ => panic!("expected strict PHP rejection: {error:?}"),
    }
}

#[test]
fn strict_rejection_keeps_the_previous_overlay() {
    let row = records("strict").next().unwrap();
    let valid = lines(&row["start"]);
    let invalid = lines(&row["invalid"]);
    let strict = php_language()
        .with_stock_html_overlay()
        .configure(None, Some(true));
    assert_eq!(
        json!(strict_offset(state_for(&invalid, &strict).unwrap_err())),
        row["initial"]
    );
    let state = state_for(&valid, &strict).unwrap();
    let previous = php_syntax_utf16(&state).unwrap().unwrap();
    let change = ChangeSet::of(valid.len(), [Change::new(0..valid.len(), invalid)]).unwrap();
    assert_eq!(
        json!(strict_offset(state.update(&change, None).unwrap_err())),
        row["update"]
    );
    assert_eq!(state.text(), &valid);
    assert!(Arc::ptr_eq(
        &previous,
        &php_syntax_utf16(&state).unwrap().unwrap()
    ));
    check(&state, &row["before"], "retained strict state");
}
