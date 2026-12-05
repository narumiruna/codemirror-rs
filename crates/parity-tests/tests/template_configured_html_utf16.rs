use std::ops::Range;

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, LanguageData,
    autocomplete::utf16::completion_sources_at,
    language::{
        html::{
            HtmlLanguage, HtmlOptions, HtmlUnitAttributes, html_language,
            utf16::{html_completion_source, html_completion_support},
        },
        javascript::{JavascriptOptions, javascript_language},
        jinja::{jinja_syntax_utf16, jinja_utf16_extension, jinja_utf16_with_html_base},
        lezer::{LANGUAGE_DATA, LanguageFacet, NodeProp, ParseError, SyntaxNode},
        liquid::{liquid_syntax_utf16, liquid_utf16_extension, liquid_utf16_with_html_base},
        php::{php_language, php_syntax_utf16, php_utf16_extension},
    },
    language_data::json_language,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
        TextInput, TransactionSpec,
    },
};
use serde_json::{Value, json};

fn attr_eq(attrs: &HtmlUnitAttributes<'_>, name: &str, value: &[u16]) -> bool {
    let name: Vec<_> = name.encode_utf16().collect();
    attrs.get(name.as_slice()).is_some_and(|&raw| raw == value)
}

fn typed(attrs: &HtmlUnitAttributes<'_>) -> bool {
    let mime: Vec<_> = "application/json".encode_utf16().collect();
    let mode: Vec<_> = "typed".encode_utf16().collect();
    attr_eq(attrs, "type", &mime) && attr_eq(attrs, "data-mode", &mode)
}

fn span(range: Range<usize>) -> [usize; 2] {
    [range.start, range.end]
}

fn spans(parts: impl IntoIterator<Item = Range<usize>>) -> Vec<[usize; 2]> {
    parts.into_iter().map(span).collect()
}

fn rows(node: SyntaxNode<'_>) -> Vec<Value> {
    let mut nodes = Vec::new();
    let mut pending = vec![(node, 0)];
    while let Some((node, depth)) = pending.pop() {
        let range = node.range();
        nodes.push(json!([depth, node.name(), range.start, range.end]));
        pending.extend(node.children().rev().map(|child| (child, depth + 1)));
    }
    nodes
}

fn probe(name: char) -> LanguageData {
    LanguageData::default().with("probe", name)
}

fn check_rejection(state: &EditorState, step: &Value, label: &str) {
    let rejected = step["reject"].as_array().unwrap();
    let from = rejected[0].as_u64().unwrap() as usize;
    let to = rejected[1].as_u64().unwrap() as usize;
    let units: Vec<u16> = serde_json::from_value(rejected[2].clone()).unwrap();
    let expected = step["fail"].as_u64().unwrap() as usize;
    let change = ChangeSet::of(
        state.text().len(),
        [Change::new(from..to, Text::from_units(&units).unwrap())],
    )
    .unwrap();
    let before = state.clone();
    let Err(EditError::Configuration(ConfigurationError::StrictSyntax(
        ParseError::UnexpectedToken { offset, .. },
    ))) = state.update(&change, None)
    else {
        panic!("{label}: expected strict mounted parse failure at {expected}");
    };
    assert_eq!(offset, expected, "{label} strict offset");
    assert!(state.same_snapshot(&before), "{label} rollback");
}

#[test]
fn configured_html_base_and_routes_replay_on_three_template_hosts() {
    let marker = NodeProp::new();
    let alternate = LanguageFacet::new(Some(probe('A')));
    let custom = LanguageFacet::new(Some(probe('C')));
    let json = json_language();
    let js = javascript_language(JavascriptOptions::default());
    let html = html_language();
    let strict = json.configure(Some(true), None).with_node_props(&[
        marker.add(|node| (node.name() == "JsonText").then_some("strict JSON"))
    ]);
    let second = json.with_node_props(&[
        marker.add(|node| (node.name() == "JsonText").then_some("alternate JSON")),
        LANGUAGE_DATA.add({
            let alternate = alternate.clone();
            move |node| (node.name() == "JsonText").then(|| Some(alternate.clone()))
        }),
    ]);
    let base = html
        .configure(
            Some(HtmlOptions {
                self_closing_tags: true,
                ..HtmlOptions::default()
            }),
            None,
        )
        .with_stock_mounts()
        .with_json_script_mount(
            |attrs| {
                let key = [38, 97, 109, 112, 59, 0xd800];
                typed(attrs) && attr_eq(attrs, "data-key", &key)
            },
            strict,
        )
        .with_json_script_mount(typed, second);
    let configured = base
        .with_node_props(&[marker.add(|row| (row.name() == "Document").then_some("custom HTML"))]);
    let strict_base = configured.configure(None, Some(true));
    let alternate = base.with_node_props(&[
        marker.add(|row| (row.name() == "Document").then_some("alternate HTML")),
        LANGUAGE_DATA.add(move |row| (row.name() == "Document").then(|| Some(custom.clone()))),
    ]);
    for line in include_str!("fixtures/template_configured_html_utf16.jsonl").lines() {
        let witness: Value = serde_json::from_str(line).unwrap();
        let grammar = witness["grammar"].as_str().unwrap();
        let attach = |base: Option<&HtmlLanguage>| {
            let base_support = || html_completion_support(html_completion_source().clone());
            match (grammar, base) {
                ("jinja", None) => jinja_utf16_extension(),
                ("liquid", None) => liquid_utf16_extension(),
                ("php", None) => php_utf16_extension(),
                ("jinja", Some(base)) => {
                    jinja_utf16_with_html_base(base, base_support(), Default::default())
                }
                ("liquid", Some(base)) => {
                    liquid_utf16_with_html_base(base, base_support(), Default::default())
                }
                ("php", Some(base)) => php_language().with_html_base(base).utf16_extension(),
                _ => unreachable!(),
            }
        };
        let lines: Vec<Vec<u16>> = serde_json::from_value(witness["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let slot = Compartment::new();
        let mut state = EditorState::new_with_extensions(
            TextInput::Text(&doc),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default().with_line_separator(&[58, 58]).into(),
                slot.of(attach(None)),
                html.utf16_data(probe('H')),
                js.utf16_data(probe('J')),
                json.utf16_data(probe('N')),
            ]),
        )
        .unwrap();
        let strict: Vec<Vec<u16>> =
            serde_json::from_value(witness["strictBase"]["lines"].clone()).unwrap();
        let strict_doc =
            Text::from_lines(&strict.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let strict_state = EditorState::new_with_extensions(
            TextInput::Text(&strict_doc),
            EditorSelection::single(0, 0),
            attach(Some(&strict_base)),
        )
        .unwrap();
        check_rejection(&strict_state, &witness["strictBase"], grammar);
        let mut retained = None;
        for (index, step) in witness["rows"].as_array().unwrap().iter().enumerate() {
            let label = format!("{grammar} step {index}");
            if let Some(config) = step["configure"].as_str() {
                let base = match config {
                    "stock" => None,
                    "configured" => Some(&configured),
                    "alternate" => Some(&alternate),
                    _ => unreachable!(),
                };
                if base.is_some() {
                    state = state
                        .prepare_transaction(&[TransactionSpec {
                            effects: &[slot.reconfigure(attach(base))],
                            ..TransactionSpec::default()
                        }])
                        .unwrap()
                        .apply()
                        .unwrap()
                        .state;
                }
                if config == "configured" {
                    retained = Some(state.clone());
                }
            }
            let change = |from, to, insert| {
                ChangeSet::of(state.text().len(), [Change::new(from..to, insert)]).unwrap()
            };
            if step["reject"].is_array() {
                check_rejection(&state, step, &label);
                continue;
            }
            if let Some(edit) = step["edit"].as_array() {
                let from = edit[0].as_u64().unwrap() as usize;
                let to = edit[1].as_u64().unwrap() as usize;
                let units: Vec<u16> = serde_json::from_value(edit[2].clone()).unwrap();
                state = state
                    .update(&change(from, to, Text::from_units(&units).unwrap()), None)
                    .unwrap()
                    .state;
            }
            let current = if step["retained"] == true {
                retained.as_ref().unwrap()
            } else {
                &state
            };
            let template = jinja_syntax_utf16(current)
                .unwrap()
                .or(liquid_syntax_utf16(current).unwrap());
            let php = php_syntax_utf16(current).unwrap();
            let (root, ranges, mounts) = if let Some(php) = php.as_deref() {
                let child = php.html().unwrap();
                (child.root(), child.ranges(), child.mounts())
            } else {
                let child = template.as_deref().unwrap().html_overlay().unwrap();
                (
                    child.root_in_source(),
                    child.included_ranges(),
                    child.mounts(),
                )
            };
            assert_eq!(
                json!(spans(ranges.iter().cloned())),
                step["regions"],
                "{label} ranges"
            );
            assert_eq!(
                json!(root.prop(&marker)),
                step["marker"],
                "{label} base marker"
            );
            assert_eq!(json!(rows(root)), step["tree"], "{label} base tree");
            let mounted = mounts
                .iter()
                .map(|child| {
                    let root = child.tree().root_at(child.range().start).unwrap();
                    json!({"tree": rows(root), "marker": root.prop(&marker)})
                })
                .collect::<Vec<_>>();
            assert_eq!(json!(mounted), step["mounts"], "{label} nested mounts");
            let mut captured = String::new();
            for at in 0..=current.text().len() {
                for side in [Assoc::Before, Assoc::After] {
                    let data = current.language_data_at::<char>("probe", at, side).unwrap();
                    captured.push(data.first().copied().unwrap_or('-'));
                }
            }
            assert_eq!(captured, step["data"].as_str().unwrap(), "{label} data");
            assert_eq!(
                json!([
                    spans(html.find_regions_utf16(current).unwrap()),
                    spans(js.find_regions_utf16(current).unwrap()),
                    spans(json.find_regions_utf16(current).unwrap()),
                ]),
                step["scopeRegions"],
                "{label} scope regions"
            );
            let live: Vec<_> = "live".encode_utf16().collect();
            let at = current
                .text()
                .to_units()
                .windows(live.len())
                .position(|units| units == live)
                .unwrap();
            assert_eq!(
                json!(html.is_active_at_utf16(current, at, Assoc::Before).unwrap()),
                step["activeHtml"],
                "{label} active HTML"
            );
            assert_eq!(
                json!(completion_sources_at(current, at).unwrap().len()),
                step["completions"],
                "{label} sources"
            );
        }
    }
}
