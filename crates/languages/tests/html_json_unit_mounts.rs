use std::{ops::Range, sync::Arc};

use codemirror_languages::{
    language::{
        html::{HtmlLanguage, HtmlUnitAttributes, html_language, html_syntax_utf16},
        javascript::{JavascriptOptions, javascript_language},
        json::json_syntax_utf16,
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, SyntaxTree},
        utf16::{BracketConfig, foldable, match_brackets},
    },
    language_data::{JsonLanguage, json_language},
};
use codemirror_state::{
    Assoc, ConfigurationError, EditError, LanguageData,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn attr_eq(attrs: &HtmlUnitAttributes<'_>, name: &str, value: &[u16]) -> bool {
    let name: Vec<_> = name.encode_utf16().collect();
    attrs.get(name.as_slice()) == Some(&value)
}

fn typed(attrs: &HtmlUnitAttributes<'_>) -> bool {
    let mime: Vec<_> = "application/json".encode_utf16().collect();
    let mode: Vec<_> = "typed".encode_utf16().collect();
    attr_eq(attrs, "type", &mime) && attr_eq(attrs, "data-mode", &mode)
}

fn support(first: JsonLanguage, second: JsonLanguage) -> HtmlLanguage {
    html_language()
        .with_json_script_mount(
            |attrs| {
                let mut key: Vec<_> = "&amp;".encode_utf16().collect();
                key.push(0xD800);
                typed(attrs) && attr_eq(attrs, "flag", &[]) && attr_eq(attrs, "data-key", &key)
            },
            first,
        )
        .with_json_script_mount(typed, second)
        .with_stock_mounts()
}

fn data(probe: &'static str) -> LanguageData {
    LanguageData::default().with("probe", probe)
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn rows(tree: &SyntaxTree) -> Vec<(u16, &str, usize, usize)> {
    let mut rows = Vec::new();
    let mut pending = vec![tree.root()];
    while let Some(node) = pending.pop() {
        let range = node.range();
        rows.push((node.term(), node.name(), range.start, range.end));
        pending.extend(node.children().rev());
    }
    rows
}

fn check(state: &EditorState, row: &Value, marker: &NodeProp<&'static str>) {
    let step = &row["transition"];
    let syntax = html_syntax_utf16(state).unwrap().unwrap();
    assert!(json_syntax_utf16(state).unwrap().is_none());
    assert_eq!(json!(state.text().to_lines()), row["lines"], "{step}");
    assert_eq!(syntax.text(), state.text());
    let mounts = syntax
        .mounts()
        .iter()
        .map(|mount| {
            let range = mount.range();
            let root = mount.tree().root();
            assert_eq!(mount.included_ranges(), std::slice::from_ref(&range));
            assert_eq!(*mount.text(), state.text().slice(range.clone()).unwrap());
            assert_eq!(root.range(), 0..range.len());
            let child = if root.name() == "JsonText" {
                rows(mount.tree())
            } else {
                Vec::new()
            };
            (
                span(range),
                root.name(),
                root.range().len(),
                root.prop(marker),
                child,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(mounts), row["mounts"], "{step}");
    let json = json_language();
    let js = javascript_language(JavascriptOptions::default());
    for (regions, key) in [
        (json.find_regions_utf16(state), "json"),
        (js.find_regions_utf16(state), "js"),
    ] {
        assert_eq!(
            json!(regions.unwrap().into_iter().map(span).collect::<Vec<_>>()),
            row[key],
            "{step}: {key}"
        );
    }
    for probe in row["data"].as_array().unwrap() {
        let at: usize = serde_json::from_value(probe[0].clone()).unwrap();
        for (i, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
            let data = state.language_data_at::<&str>("probe", at, side).unwrap();
            let active = json.is_active_at_utf16(state, at, side).unwrap();
            assert_eq!(
                json!([data, active]),
                probe[i + 1],
                "{step}: data at {at}, {side:?}"
            );
        }
    }
    for query in row["brackets"].as_array().unwrap() {
        let at = serde_json::from_value(query[0].clone()).unwrap();
        let hit = match_brackets(state, at, Assoc::After, BracketConfig::default()).unwrap();
        assert_eq!(
            json!(hit.map(|hit| (span(hit.start), hit.end.map(span), hit.matched))),
            query[1],
            "{step}: bracket at {at}"
        );
    }
    for query in row["folds"].as_array().unwrap() {
        let [from, to]: [usize; 2] = serde_json::from_value(query[0].clone()).unwrap();
        assert_eq!(
            json!(foldable(state, from..to).map(span)),
            query[1],
            "{step}: fold at {from}"
        );
    }
}

#[test]
fn configured_json_mounts_match_node_and_chromium_capture() {
    let mut fixture = include_str!("fixtures/html_json_unit_mounts.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let initial = fixture.next().unwrap();
    let html = html_language();
    let stock = html.with_stock_mounts();
    let marker = NodeProp::new();
    let alt = LanguageFacet::with_utf16_default(None, Some(data("alt-default")));
    let first = json_language()
        .configure(Some(true), None)
        .with_node_props(&[marker.add(|row| row.is_top().then_some("first"))]);
    let second =
        json_language().with_node_props(&[marker.add(|row| row.is_top().then_some("second"))]);
    let alternate = first.with_node_props(&[
        marker.add(|row| row.is_top().then_some("alternate")),
        LANGUAGE_DATA.add({
            let alt = alt.clone();
            move |row| row.is_top().then(|| Some(alt.clone()))
        }),
    ]);
    let slot = Compartment::new();
    let lines: Vec<Vec<u16>> = serde_json::from_value(initial["lines"].clone()).unwrap();
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(stock.utf16_extension()),
            StateConfig::default().with_line_separator(&[13, 10]).into(),
            html.utf16_data(data("html")),
            javascript_language(JavascriptOptions::default()).utf16_data(data("js")),
            json_language().utf16_data(data("json")),
            alt.of_utf16(data("alt")),
        ]),
    )
    .unwrap();
    check(&state, &initial, &marker);
    let mut retained = None;
    for row in fixture {
        let transition = &row["transition"];
        if transition["retained"] == true {
            let (old, old_syntax) = retained.as_ref().unwrap();
            assert!(Arc::ptr_eq(
                old_syntax,
                &html_syntax_utf16(old).unwrap().unwrap()
            ));
            check(old, &row, &marker);
            continue;
        }
        let old_syntax = html_syntax_utf16(&state).unwrap().unwrap();
        if let Some(config) = transition["config"].as_str() {
            let language = match config {
                "first" => support(first.clone(), second.clone()),
                "alternate" => support(alternate.clone(), second.clone()),
                _ => panic!("unexpected configuration"),
            };
            let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
            plan.effects
                .push(slot.reconfigure(language.utf16_extension()));
            state = plan.apply(&state).unwrap().state;
            assert_eq!(
                rows(html_syntax_utf16(&state).unwrap().unwrap().tree()),
                rows(old_syntax.tree())
            );
            if config == "first" {
                retained = Some((state.clone(), html_syntax_utf16(&state).unwrap().unwrap()));
            }
        } else {
            let (from, to, insert): (usize, usize, Vec<u16>) =
                serde_json::from_value(transition["edit"].clone()).unwrap();
            let changes = ChangeSet::of(
                state.text().len(),
                [Change::new(from..to, state.to_text(&insert).unwrap())],
            )
            .unwrap();
            state = state.update(&changes, None).unwrap().state;
        }
        assert!(!Arc::ptr_eq(
            &old_syntax,
            &html_syntax_utf16(&state).unwrap().unwrap()
        ));
        check(&state, &row, &marker);
    }
}

#[test]
fn strict_script_mount_rejects_edits_and_reconfiguration_without_falling_through() {
    let strict = json_language().configure(Some(true), None);
    let language = html_language()
        .with_json_script_mount(typed, strict.clone())
        .with_json_script_mount(typed, json_language().clone());
    let source: Vec<_> =
        "😀\n<script type=application/json data-mode=typed>[]</script><style>p{}</style>"
            .encode_utf16()
            .collect();
    let body = source
        .iter()
        .position(|&unit| unit == u16::from(b'['))
        .unwrap();
    let slot = Compartment::new();
    let state = EditorState::new_with_extensions(
        TextInput::Units(&source),
        EditorSelection::single(0, 0),
        slot.of(language.utf16_extension()),
    )
    .unwrap();
    let original = html_syntax_utf16(&state).unwrap().unwrap();
    assert_eq!(
        original.mounts().len(),
        1,
        "custom-only does not enable stock mounts"
    );
    assert_eq!(source, state.text().to_units());
    let bad: Vec<_> = "undefined".encode_utf16().collect();
    let bad = state.to_text(&bad).unwrap();
    let expected = strict
        .parse_utf16(&bad)
        .unwrap_err()
        .map_offset(|at| body + at);
    let changes = ChangeSet::of(state.text().len(), [Change::new(body..body + 2, bad)]).unwrap();
    assert!(
        matches!(state.update(&changes, None), Err(EditError::Configuration(ConfigurationError::StrictSyntax(error))) if error == expected)
    );
    assert!(Arc::ptr_eq(
        &original,
        &html_syntax_utf16(&state).unwrap().unwrap()
    ));

    let bad_text = changes.apply(state.text()).unwrap();
    let bare = EditorState::new_with_extensions(
        TextInput::Text(&bad_text),
        EditorSelection::single(0, 0),
        slot.of(html_language().utf16_extension()),
    )
    .unwrap();
    let mut plan = TransactionPlan::new(ChangeSet::of(bad_text.len(), []).unwrap());
    plan.effects
        .push(slot.reconfigure(language.utf16_extension()));
    assert!(
        matches!(plan.apply(&bare), Err(EditError::Configuration(ConfigurationError::StrictSyntax(error))) if error == expected)
    );
    assert!(
        html_syntax_utf16(&bare)
            .unwrap()
            .unwrap()
            .mounts()
            .is_empty()
    );
    assert!(
        language.parse_utf16(&bad_text.to_units()).is_ok(),
        "direct parser remains host-only"
    );
}
