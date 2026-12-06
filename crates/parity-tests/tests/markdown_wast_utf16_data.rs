use std::sync::{Arc, Mutex};

use codemirror_rs::{
    Assoc, LanguageData,
    language::{
        lezer::SyntaxNode,
        markdown::{
            MarkdownConfig, MarkdownUnitCodeConfig, MarkdownUnitCodeParser::Wast,
            markdown_data_facet_utf16, markdown_syntax_utf16, markdown_utf16_with_code_languages,
        },
        wast::{
            LANGUAGE_DATA, UNIT_SUBLANGUAGES, WastDataFacet,
            WastSublanguageMode::{Extend, Replace},
            WastUnitSublanguage, wast_syntax_utf16,
        },
    },
    language_data::{WastLanguage, wast_language},
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Precedence,
        StateConfig, StateContext, Text, TextInput, TransactionPlan,
    },
};
use serde_json::{Value, json};

fn scope(value: &'static str) -> LanguageData {
    LanguageData::default().with("scope", value)
}

fn record(
    rule: &str,
    node: SyntaxNode<'_>,
    state: &StateContext<'_>,
    trace: &Mutex<Vec<Value>>,
) -> Vec<u16> {
    let name = node.name();
    let range = node.range();
    let text = if matches!(name, "Keyword" | "String" | "BlockComment") {
        state.text().slice_units(range.clone(), &[10]).unwrap()
    } else {
        Vec::new()
    };
    trace
        .lock()
        .unwrap()
        .push(json!([rule, name, range.start, range.end, text]));
    text
}

fn install(language: &WastLanguage, fallback: bool) -> Extension {
    let parser = Wast(language.clone());
    markdown_utf16_with_code_languages(
        MarkdownConfig::default(),
        MarkdownUnitCodeConfig {
            code_languages: Arc::new([("wat".encode_utf16().collect(), parser.clone())]),
            default_code_language: fallback.then_some(parser),
        },
    )
}

#[test]
fn markdown_wast_data_matches_pinned_host_coordinates_and_rule_order() {
    let mut rows = include_str!("fixtures/markdown_wast_utf16_data.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = header["packages"].as_array().unwrap();
    for name in [
        "@codemirror/lang-markdown",
        "@codemirror/lang-wast",
        "@codemirror/language",
        "@codemirror/state",
        "@lezer/common",
        "@lezer/lr",
        "@lezer/markdown",
    ] {
        assert!(packages.iter().any(|package| package["name"] == name));
    }
    for package in packages {
        let pin = ["packages", "referenceDependencies", "runtimeDependencies"]
            .into_iter()
            .flat_map(|table| manifest[table].as_array().unwrap())
            .find(|pin| pin["name"] == package["name"])
            .unwrap();
        for key in ["version", "integrity", "commit"] {
            assert_eq!(package[key], pin[key]);
        }
    }

    let stock = wast_language().configure(Some(true), None);
    let root = WastDataFacet::new(Some(scope("root-default")));
    let extend = WastDataFacet::new(Some(scope("extend-default")));
    let replace = WastDataFacet::new(None);
    let trace = Arc::new(Mutex::new(Vec::new()));
    let rules = vec![
        WastUnitSublanguage::new(Extend, extend.clone(), {
            let trace = trace.clone();
            move |node, state| {
                let text = record("extend", node, state, &trace);
                match node.name() {
                    "Keyword" => {
                        text.iter().copied().eq("module".encode_utf16())
                            && state.selection().main().head() == 0
                    }
                    "String" => text.windows(2).any(|pair| pair == [0xd83e, 0xdd80]),
                    "BlockComment" => text.windows(3).any(|units| units == [10, 62, 32]),
                    _ => false,
                }
            }
        }),
        WastUnitSublanguage::new(Replace, replace.clone(), {
            let trace = trace.clone();
            move |node, state| {
                record("replace", node, state, &trace);
                node.name() == "Keyword"
            }
        }),
    ];
    let non_root =
        WastUnitSublanguage::new(Replace, replace.clone(), |_, _| panic!("non-root rule ran"));
    let root_prop = |facet: Option<WastDataFacet>| {
        LANGUAGE_DATA.add(move |row| row.is_top().then(|| facet.clone()))
    };
    let named = stock.with_node_props(&[
        root_prop(Some(root.clone())),
        UNIT_SUBLANGUAGES.add(move |row| match row.name() {
            "Module" => Some(rules.clone()),
            "App" => Some(vec![non_root.clone()]),
            _ => None,
        }),
    ]);
    let empty = named.with_node_props(&[root_prop(Some(WastDataFacet::new(None)))]);
    let absent = named.with_node_props(&[root_prop(None)]);
    let parser = Compartment::new();
    let extras = Compartment::new();
    let create = |lines: &Value, fallback| {
        let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
        let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
        EditorState::new_with_extensions(
            TextInput::Text(&text),
            EditorSelection::single(0, 0),
            Extension::group([
                StateConfig::default().with_line_separator(&[58, 58]).into(),
                parser.of(install(&named, fallback)),
                extras.of(Extension::default()),
                markdown_data_facet_utf16().of_utf16(scope("markdown")),
                stock.utf16_data(scope("stock")),
                root.of_utf16(scope("root-low")),
                root.of_utf16(scope("root-high"))
                    .with_precedence(Precedence::High),
                extend.of_utf16(scope("extend-input")),
            ]),
        )
        .unwrap()
    };

    let initial = rows.next().unwrap();
    let retained = create(&initial["lines"], false);
    let mut state = retained.clone();
    for row in std::iter::once(initial).chain(rows) {
        let step = row["step"].as_str().unwrap();
        if row["retained"] == true {
            state = retained.clone();
        } else if row["fallback"] == true {
            state = create(&row["lines"], true);
        } else if row["lines"].is_null() {
            let mut effects = Vec::new();
            if let Some(handle) = row["handle"].as_str() {
                let language = match handle {
                    "named" => &named,
                    "empty" => &empty,
                    "absent" => &absent,
                    "stock" => &stock,
                    _ => panic!("unknown WAST handle {handle}"),
                };
                effects.push(parser.reconfigure(install(language, false)));
            }
            if row["replacement"] == true {
                effects.push(extras.reconfigure(replace.of_utf16(scope("replace-input"))));
            }
            let change = row["insert"].as_array().map(|_| {
                let insert: Vec<u16> = serde_json::from_value(row["insert"].clone()).unwrap();
                Change::new(0..0, Text::from_units(&insert).unwrap())
            });
            let head: Option<usize> = serde_json::from_value(row["head"].clone()).unwrap();
            let plan = TransactionPlan {
                effects,
                selection: head.map(|head| EditorSelection::single(head, head)),
                ..TransactionPlan::new(ChangeSet::of(state.text().len(), change).unwrap())
            };
            state = plan.apply(&state).unwrap().state;
        }
        assert!(trace.lock().unwrap().is_empty(), "{step}: rules are lazy");
        assert!(wast_syntax_utf16(&state).unwrap().is_none());
        let syntax = markdown_syntax_utf16(&state).unwrap().unwrap();
        let [overlay] = syntax.code_overlays() else {
            panic!("{step}: expected one overlay")
        };
        let ranges: Vec<_> = overlay
            .included_ranges()
            .iter()
            .map(|range| [range.start, range.end])
            .collect();
        assert_eq!(json!(ranges), row["ranges"], "{step}");
        let outcomes = row["outcomes"].as_array().unwrap();
        let probes: Vec<(usize, i8, usize)> =
            serde_json::from_value(row["probes"].clone()).unwrap();
        for (pos, side, id) in probes {
            let read = |assoc| {
                match assoc {
                    -1.0 => state.language_data_at::<&str>("scope", pos, Assoc::Before),
                    1.0 => state.language_data_at::<&str>("scope", pos, Assoc::After),
                    _ => state.language_data_at_with_side::<&str>("scope", pos, assoc),
                }
                .unwrap()
            };
            let check = |assoc| {
                let data = read(assoc);
                let observed = std::mem::take(&mut *trace.lock().unwrap());
                assert_eq!(
                    json!([data, observed]),
                    outcomes[id],
                    "{step} at {pos} {assoc:?}"
                );
            };
            check(f64::from(side));
            if side == 0 {
                check(-0.0);
            }
        }
    }
}
