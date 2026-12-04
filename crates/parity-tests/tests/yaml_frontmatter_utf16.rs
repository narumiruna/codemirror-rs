use std::sync::Arc;

use codemirror_rs::{
    Assoc, ConfigurationError, EditError, Precedence,
    language::{
        LanguageData, TagModifier,
        java::JavaTop,
        lezer::{
            LanguageFacet, ParseError, SyntaxTree, select_lr_parent_syntax_utf16,
            unit_highlight_snapshot,
        },
        utf16::{
            BracketConfig, IndentContext, IndentOptions, foldable, get_indentation, match_brackets,
        },
        yaml::frontmatter_language::utf16::{
            YamlUnitFrontmatter, YamlUnitFrontmatterLanguage, yaml_frontmatter_syntax_utf16,
        },
    },
    language_data::{
        go_language, java_language, json_language, lezer_language, rust_language, wast_language,
        xml_language, yaml_language,
    },
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionPlan,
    },
};
use serde_json::{Value, json};

fn rows(tree: &SyntaxTree) -> Value {
    let mut rows = Vec::new();
    let mut pending = vec![(0, tree.root())];
    while let Some((depth, node)) = pending.pop() {
        let range = node.range();
        rows.push(json!([
            depth,
            node.term(),
            node.name(),
            range.start,
            range.end
        ]));
        pending.extend(node.children().rev().map(|child| (depth + 1, child)));
    }
    json!(rows)
}

fn parse_body(body: &str, source: &[u16]) -> Result<SyntaxTree, ParseError> {
    match body {
        "json" | "json-strict" => json_language()
            .configure(Some(body == "json-strict"), None)
            .parse_utf16(&Text::from_lines(&[source]).unwrap()),
        "xml" => xml_language().parse_utf16(source),
        "yaml" => yaml_language().parse_utf16(source),
        "go" => go_language().parse_utf16(source),
        "java" => java_language().parse_utf16(source),
        "java-members" => java_language()
            .configure(Some(JavaTop::ClassContent), None, None)
            .parse_utf16(source),
        "lezer" | "lezer-strict" => lezer_language()
            .configure(Some(body == "lezer-strict"), None)
            .parse_utf16(&Text::from_lines(&[source]).unwrap()),
        "rust" | "rust-strict" | "rust-strict-empty" => rust_language()
            .configure(Some(body != "rust"), None)
            .parse_utf16(source),
        "wast" => wast_language().parse_utf16(source),
        _ => panic!("unknown body parser: {body}"),
    }
}

fn body_facet(body: &str) -> &'static LanguageFacet {
    match body {
        "json" => json_language().data_facet(),
        "xml" => xml_language().data_facet(),
        "yaml" => yaml_language().data_facet(),
        "go" => go_language().data_facet(),
        "java" | "java-members" => java_language().data_facet(),
        "lezer" => lezer_language().data_facet(),
        "rust" | "rust-strict-empty" => rust_language().data_facet(),
        "wast" => wast_language().data_facet(),
        _ => panic!("unknown body facet: {body}"),
    }
}

#[test]
fn frontmatter_wrapper_and_direct_mounts_use_exact_units() {
    for line in include_str!("fixtures/yaml_frontmatter_utf16.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = &row["name"];
        let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
        let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        let body = row["body"].as_str().unwrap();
        let result = YamlUnitFrontmatter::parse(&doc, |source| parse_body(body, source));
        if let Some(expected) = row["offset"].as_u64() {
            assert!(
                matches!(result, Err(ParseError::UnexpectedToken { offset, .. }) if offset as u64 == expected),
                "{name}: {result:?}"
            );
            continue;
        }
        let result = result.unwrap();
        assert_eq!(rows(&result.wrapper), row["outer"], "{name}: wrapper");
        let mounts = [
            ("FrontmatterContent", &result.header),
            ("Body", &result.body),
        ]
        .into_iter()
        .filter_map(|(kind, mount)| {
            mount
                .as_ref()
                .map(|m| json!([kind, m.range.start, m.range.end, rows(&m.tree)]))
        })
        .collect::<Vec<_>>();
        assert_eq!(json!(mounts), row["mounts"], "{name}: mounts");
        let mut dash = Vec::new();
        let mut stack = vec![result.wrapper.root()];
        while let Some(node) = stack.pop() {
            if node
                .style_tags(&[])
                .is_some_and(|rule| rule.tags.iter().any(|tag| tag.name() == "meta"))
            {
                let range = node.range();
                dash.push([range.start, range.end]);
            }
            stack.extend(node.children().rev());
        }
        assert_eq!(json!(dash), row["dash"], "{name}: tagged dash lines");
        let body_facet = body_facet(body);
        let probe = (0..=doc.len())
            .map(|position| {
                [Assoc::Before, Assoc::After].map(|side| {
                    let mount = result.mount_at(position, side);
                    let facet = mount.and_then(|m| m.data_facet());
                    json!([
                        mount.map(|m| [m.range.start, m.range.end]),
                        facet == Some(yaml_language().data_facet()),
                        facet == Some(body_facet)
                    ])
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(
            json!(probe),
            row["probe"],
            "{name}: mount side and data facet"
        );
        assert!(result.mount_at(doc.len() + 1, Assoc::Before).is_none());
        if row["runtime"].is_object() {
            let parser = body.to_owned();
            let attachment =
                YamlUnitFrontmatterLanguage::new(move |source| parse_body(&parser, source));
            macro_rules! body_query {
                ($method:ident($($arg:expr),*)) => {
                    match body {
                        "go" => go_language().$method($($arg),*),
                        "java" | "java-members" => java_language().$method($($arg),*),
                        "lezer" => lezer_language().$method($($arg),*),
                        "rust" | "rust-strict-empty" => rust_language().$method($($arg),*),
                        "wast" => wast_language().$method($($arg),*),
                        _ => panic!("unknown runtime body: {body}"),
                    }
                };
            }
            let state = EditorState::new_with_extensions(
                TextInput::Text(&doc),
                EditorSelection::single(0, 0),
                Extension::group([
                    attachment.extension(),
                    body_facet.of_utf16(LanguageData::default().with("mountProbe", "body")),
                    yaml_language()
                        .utf16_data(LanguageData::default().with("mountProbe", "header")),
                ]),
            )
            .unwrap();
            let context = IndentContext::new(&state, IndentOptions::default()).unwrap();
            for at in 0..=doc.len() {
                let data = [Assoc::Before, Assoc::After].map(|side| {
                    state
                        .language_data_at::<&str>("mountProbe", at, side)
                        .unwrap()
                });
                assert_eq!(
                    json!(data),
                    row["runtime"]["data"][at],
                    "{name}: data at {at}"
                );
                for (i, side) in [Assoc::Before, Assoc::After].into_iter().enumerate() {
                    assert_eq!(
                        json!(
                            yaml_language()
                                .is_active_at_utf16(&state, at, side)
                                .unwrap()
                        ),
                        row["probe"][at][i][1],
                        "{name}: header presence at {at} {side:?}",
                    );
                    assert_eq!(
                        json!(body_query!(is_active_at_utf16(&state, at, side)).unwrap()),
                        row["probe"][at][i][2],
                        "{name}: body presence at {at} {side:?}",
                    );
                }
                assert_eq!(
                    json!(get_indentation(&context, at).unwrap()),
                    row["runtime"]["indents"][at],
                    "{name}: indent at {at}"
                );
                let brackets = [4, 10_000].map(|max_scan_distance| {
                    let config = BracketConfig {
                        max_scan_distance,
                        ..Default::default()
                    };
                    [Assoc::Before, Assoc::After].map(|side| {
                        match_brackets(&state, at, side, config)
                            .unwrap()
                            .map(|hit| {
                                let span = |range: std::ops::Range<usize>| [range.start, range.end];
                                (span(hit.start), hit.end.map(span), hit.matched)
                            })
                    })
                });
                assert_eq!(
                    json!(brackets),
                    row["runtime"]["brackets"][at],
                    "{name}: brackets at {at}"
                );
            }
            let folds: Vec<_> = (1..=doc.line_count())
                .map(|line| {
                    foldable(&state, doc.line(line).unwrap().range)
                        .map(|range| [range.start, range.end])
                })
                .collect();
            assert_eq!(json!(folds), row["runtime"]["folds"], "{name}: folds");
            let regions: Vec<_> = body_query!(find_regions_utf16(&state))
                .unwrap()
                .into_iter()
                .map(|range| [range.start, range.end])
                .collect();
            assert_eq!(
                json!(regions),
                row["runtime"]["regions"],
                "{name}: body regions"
            );
            let before = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
            let original = before.body.as_ref().map(|mount| mount.range.clone());
            let shift: Vec<u16> = serde_json::from_value(row["runtime"]["shift"].clone()).unwrap();
            let at = doc.line(2).unwrap().range.end;
            let edit = ChangeSet::of(
                doc.len(),
                [Change::new(at..at, state.to_text(&shift).unwrap())],
            )
            .unwrap();
            let current = state.update(&edit, None).unwrap().state;
            let after = yaml_frontmatter_syntax_utf16(&current).unwrap().unwrap();
            let body = after
                .body
                .as_ref()
                .map(|mount| json!([mount.range.start, mount.range.end, rows(&mount.tree)]));
            assert_eq!(
                json!(body),
                row["runtime"]["editedBody"],
                "{name}: mount after a header edit"
            );
            assert_eq!(
                before.body.as_ref().map(|mount| mount.range.clone()),
                original
            );
            assert_eq!(state.text(), &doc);
        }
    }
}

fn wrapper(body: &str) -> Extension {
    match body {
        "xml" => YamlUnitFrontmatterLanguage::new(|source| xml_language().parse_utf16(source)),
        "json" | "strict" => {
            let handle = json_language().configure(Some(body == "strict"), None);
            YamlUnitFrontmatterLanguage::new(move |source| {
                handle.parse_utf16(&Text::from_lines(&[source]).unwrap())
            })
        }
        _ => panic!("unknown parser {body}"),
    }
    .extension()
}

#[test]
fn mounted_state_data_follows_exact_boundaries_and_parser_changes() {
    let mut records = include_str!("fixtures/yaml_frontmatter_utf16_state.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .peekable();
    let lines: Vec<Vec<u16>> =
        serde_json::from_value(records.peek().unwrap()["lines"].clone()).unwrap();
    let doc = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    let slot = Compartment::new();
    let higher = Compartment::new();
    let probe = |name| LanguageData::default().with("mountProbe", name);
    let initial = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            slot.of(wrapper("json")),
            higher
                .of(Extension::default())
                .with_precedence(Precedence::High),
            yaml_language().utf16_data(probe("yaml")),
            json_language().utf16_data(probe("json")),
            xml_language().utf16_data(probe("xml")),
        ]),
    )
    .unwrap();
    let mut state = initial.clone();
    let retained = yaml_frontmatter_syntax_utf16(&initial).unwrap().unwrap();
    let number = |v: &Value| v.as_u64().unwrap().try_into().unwrap();
    for row in records {
        let name = &row["name"];
        let values = &row["values"];
        let operation = row["operation"].as_str();
        let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        let replace = || {
            let units: Vec<_> = values[2].as_str().unwrap().encode_utf16().collect();
            ChangeSet::of(
                state.text().len(),
                [Change::new(
                    number(&values[0])..number(&values[1]),
                    state.to_text(&units).unwrap(),
                )],
            )
            .unwrap()
        };
        match operation {
            None => (),
            Some("select") => {
                plan.selection = Some(EditorSelection::single(number(values), number(values)));
                state = plan.apply(&state).unwrap().state;
                let syntax = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
                assert!(Arc::ptr_eq(&retained, &syntax));
            }
            Some("replace") => state = state.update(&replace(), None).unwrap().state,
            Some("wrapper") => {
                plan.effects
                    .push(slot.reconfigure(wrapper(values.as_str().unwrap())));
                state = plan.apply(&state).unwrap().state;
            }
            Some("override") => {
                let extension = if values.as_bool().unwrap() {
                    xml_language().utf16_extension()
                } else {
                    Extension::default()
                };
                plan.effects.push(higher.reconfigure(extension));
                state = plan.apply(&state).unwrap().state;
            }
            Some("reject") => {
                let result = state.update(&replace(), None);
                assert!(
                    matches!(result, Err(EditError::Configuration(ConfigurationError::StrictSyntax(ParseError::UnexpectedToken { offset, .. }))) if offset == number(&values[3]))
                );
            }
            Some("retained") => {
                state = initial.clone();
                let syntax = yaml_frontmatter_syntax_utf16(&state).unwrap().unwrap();
                assert!(Arc::ptr_eq(&retained, &syntax));
            }
            _ => panic!("unknown operation {operation:?}"),
        }
        let mounts =
            yaml_frontmatter_syntax_utf16(&state)
                .unwrap()
                .map_or_else(Vec::new, |parts| {
                    [("FrontmatterContent", &parts.header), ("Body", &parts.body)]
                        .into_iter()
                        .filter_map(|(name, mount)| {
                            mount
                                .as_ref()
                                .map(|m| json!([name, m.range.start, m.range.end]))
                        })
                        .collect()
                });
        assert_eq!(json!(state.text().to_lines()), row["lines"], "{name}: text");
        assert_eq!(json!(mounts), row["mounts"], "{name}: mount ranges");
        let metadata = (0..=state.text().len())
            .map(|position| {
                [Assoc::Before, Assoc::After].map(|side| {
                    state
                        .language_data_at::<&str>("mountProbe", position, side)
                        .unwrap()
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(
            json!(metadata),
            row["metadata"],
            "{name}: positional language data"
        );
        let paint = unit_highlight_snapshot(&state).unwrap().unwrap();
        let mut runs: Vec<(usize, usize, String)> = Vec::new();
        for span in paint.highlights(0..state.text().len()).unwrap() {
            let tags = span
                .tags
                .iter()
                .map(|tag| match (tag.name(), tag.modifiers()) {
                    (name, []) => name,
                    ("propertyName", [TagModifier::Definition]) => "definition(propertyName)",
                    ("string", [TagModifier::Special]) => "special(string)",
                    _ => panic!("unrecorded tag {tag:?}"),
                })
                .collect::<Vec<_>>()
                .join(" ");
            if let Some((_, end, previous)) = runs.last_mut()
                && *end == span.range.start
                && *previous == tags
            {
                *end = span.range.end;
            } else {
                runs.push((span.range.start, span.range.end, tags));
            }
        }
        assert_eq!(json!(runs), row["highlights"], "{name}: mounted paint");
        for (position, expected) in row["parents"].as_array().unwrap().iter().enumerate() {
            let parents = [position, (position + 1).min(state.text().len())].map(|anchor| {
                let mut plan = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
                plan.selection = Some(EditorSelection::single(anchor, position));
                let at = plan.apply(&state).unwrap().state;
                select_lr_parent_syntax_utf16(&at).unwrap().map(|plan| {
                    assert!(!plan.doc_changed());
                    let main = plan.selection.as_ref().unwrap().main();
                    [main.anchor(), main.head()]
                })
            });
            assert_eq!(
                json!(parents),
                *expected,
                "{name}: parent selection at {position}"
            );
        }
        if let Some(parts) = yaml_frontmatter_syntax_utf16(&state).unwrap() {
            if let (Some(header), Some(body)) = (&parts.header, &parts.body) {
                assert!(
                    paint
                        .highlight_context(header.range.start..body.range.end)
                        .is_none()
                );
            }
            for mount in [&parts.header, &parts.body].into_iter().flatten() {
                assert_eq!(
                    paint
                        .highlight_context(mount.range.clone())
                        .map(|c| c.language()),
                    mount.tree.highlight_context().map(|c| c.language()),
                    "{name}: paint scope"
                );
            }
        }
    }
}
