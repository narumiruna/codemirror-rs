use codemirror_languages::{
    language::{
        cpp::{CppUnitViewport, cpp_syntax_utf16},
        go::{GoUnitViewport, go_syntax_utf16},
        json::{JsonUnitViewport, json_syntax_utf16},
        lezer::{LANGUAGE_DATA, LanguageFacet, NodePropSource},
        lezer_grammar::{LezerUnitViewport, lezer_syntax_utf16},
        rust::{RustUnitViewport, rust_syntax_utf16},
        utf16::{BracketConfig, match_brackets},
        wast::{
            UNIT_SUBLANGUAGES, WastSublanguageMode, WastUnitSublanguage, WastUnitViewport,
            wast_syntax_utf16,
        },
        xml::{XmlUnitViewport, xml_syntax_utf16},
        yaml::{YamlUnitViewport, yaml_syntax_utf16},
    },
    language_data::{
        cpp_language, go_language, json_language, lezer_language, rust_language, wast_language,
        xml_language, yaml_language,
    },
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{
        Change, ChangeSet, EditorSelection, EditorState, Extension, StateConfig, Text, TextInput,
        TransactionPlan,
    },
};
use serde_json::{Value, json};

fn fixtures(name: &str) -> impl Iterator<Item = Value> {
    include_str!("fixtures/unit_viewport_root_data.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(move |row| row["name"] == name)
}

fn props(name: &str, custom: bool) -> Vec<NodePropSource> {
    let mut props = Vec::new();
    if custom {
        let facet = LanguageFacet::new(Some(LanguageData::default().with("probe", "alternate")));
        props.push(LANGUAGE_DATA.add(move |row| row.is_top().then(|| Some(facet.clone()))));
    }
    if name == "wast" {
        let mode = if custom {
            WastSublanguageMode::Replace
        } else {
            WastSublanguageMode::Extend
        };
        let sub = WastUnitSublanguage::new(
            mode,
            LanguageFacet::new(Some(LanguageData::default().with("probe", "string"))),
            |node, _| node.name() == "String",
        );
        props.push(UNIT_SUBLANGUAGES.add(move |row| row.is_top().then(|| vec![sub.clone()])));
    }
    props
}

fn editor(doc: &Text, extension: Extension) -> EditorState {
    EditorState::new_with_extensions(
        TextInput::Text(doc),
        EditorSelection::single(0, 0),
        Extension::group([
            StateConfig::default().with_line_separator(&[58, 58]).into(),
            extension,
        ]),
    )
    .unwrap()
}

macro_rules! check_language {
    ($name:ident, $stock:ident, $worker:ident, $syntax:ident) => {
        #[test]
        fn $name() {
            let name = stringify!($name);
            let mut count = 0;
            for row in fixtures(name) {
                count += 1;
                let stock = $stock();
                let custom = row["custom"].as_bool().unwrap();
                let props = props(name, custom);
                let handle = if props.is_empty() {
                    stock.clone()
                } else {
                    stock.with_node_props(&props)
                };
                let lines: Vec<Vec<u16>> = serde_json::from_value(row["lines"].clone()).unwrap();
                let doc =
                    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
                let split: usize = serde_json::from_value(row["split"].clone()).unwrap();
                let probe: usize = serde_json::from_value(row["probe"].clone()).unwrap();
                let brackets = &row["brackets"];
                let probes: [(usize, i8); 2] =
                    serde_json::from_value(brackets["probes"].clone()).unwrap();
                let check_brackets = |state, phase| {
                    let actual = probes.map(|(pos, dir)| {
                        let side = if dir == 1 { Assoc::After } else { Assoc::Before };
                        match_brackets(state, pos, side, BracketConfig::default())
                            .unwrap()
                            .map(|hit| {
                                ([hit.start.start, hit.start.end],
                                 hit.end.map(|end| [end.start, end.end]), hit.matched)
                            })
                    });
                    assert_eq!(json!(actual), brackets[phase], "{name} custom={custom} {phase}");
                };
                let install = |ext| {
                    Extension::group([
                        ext,
                        stock.utf16_data(LanguageData::default().with("probe", "stock")),
                    ])
                };
                let check = |state: &EditorState, stage| {
                    let len = state.text().len();
                    let points: &[usize] = if len == 0 { &[0] } else { &[0, probe, len] };
                    let at = points
                        .iter()
                        .flat_map(|&pos| {
                            [Assoc::Before, Assoc::After].map(|side| {
                                json!([
                                    stock.is_active_at_utf16(state, pos, side).unwrap(),
                                    state.language_data_at::<&str>("probe", pos, side).unwrap(),
                                ])
                            })
                        })
                        .collect::<Vec<_>>();
                    let regions = stock
                        .find_regions_utf16(state)
                        .unwrap()
                        .into_iter()
                        .map(|r| [r.start, r.end])
                        .collect::<Vec<_>>();
                    assert_eq!(
                        json!({"regions": regions, "at": at}),
                        row[stage],
                        "{name} custom={custom} {stage}"
                    );
                };
                let sync = editor(&doc, install(handle.utf16_extension()));
                check(&sync, "full");
                check_brackets(&sync, "full");
                let initial = editor(&doc, install(handle.viewport_extension_utf16()));
                check(&initial, "before");
                check_brackets(&initial, "plain");
                let mut worker = $worker::default();
                let staged = (0..100)
                    .find_map(|_| {
                        let (rounds, stage) = worker.ensure(&initial, split, 1).unwrap();
                        assert!(rounds <= 1);
                        stage
                    })
                    .expect("partial parse within the round budget");
                assert_eq!(staged.parsed_to(), split);
                assert!(!staged.complete());
                assert!(staged.tree().root().range().end < probes[0].0);
                assert!($syntax(&initial).unwrap().is_none());
                check(&initial, "privateStage");
                check_brackets(&initial, "plain");
                let ticket = worker.publication_plan(&initial).unwrap().unwrap();
                let partial = ticket.clone().apply(&initial).unwrap().state;
                check(&partial, "partial");
                check_brackets(&partial, "plain");
                let full = worker.force(&partial, doc.len(), 100).unwrap().unwrap().state;
                assert!($syntax(&full).unwrap().unwrap().complete());
                check(&full, "full");
                check_brackets(&full, "full");

                let (from, to, insert): (usize, usize, Vec<u16>) =
                    serde_json::from_value(row["edit"].clone()).unwrap();
                let changes = ChangeSet::of(
                    doc.len(),
                    [Change::new(from..to, Text::from_lines(&[&insert]).unwrap())],
                )
                .unwrap();
                check(&sync.update(&changes, None).unwrap().state, "editedFull");
                let edited = full.update(&changes, None).unwrap().state;
                assert!($syntax(&edited).unwrap().is_none());
                check(&edited, "cleared");
                let mut stale = TransactionPlan::new(ChangeSet::of(edited.text().len(), []).unwrap());
                stale.effects = ticket.effects;
                check(&stale.apply(&edited).unwrap().state, "cleared");
                let edited_full = worker
                    .force(&edited, edited.text().len(), 100)
                    .unwrap()
                    .unwrap()
                    .state;
                check(&edited_full, "editedFull");
                check(&initial, "before");
                check(&partial, "partial");

                let empty = Text::default();
                check(&editor(&empty, install(handle.utf16_extension())), "empty");
                let empty = editor(&empty, install(handle.viewport_extension_utf16()));
                check(&empty, "emptyBefore");
                let empty_full = $worker::default().force(&empty, 0, 100).unwrap().unwrap().state;
                check(&empty_full, "empty");
            }
            assert_eq!(count, 2);
        }
    };
}

check_language!(json, json_language, JsonUnitViewport, json_syntax_utf16);
check_language!(go, go_language, GoUnitViewport, go_syntax_utf16);
check_language!(rust, rust_language, RustUnitViewport, rust_syntax_utf16);
check_language!(lezer, lezer_language, LezerUnitViewport, lezer_syntax_utf16);
check_language!(cpp, cpp_language, CppUnitViewport, cpp_syntax_utf16);
check_language!(xml, xml_language, XmlUnitViewport, xml_syntax_utf16);
check_language!(yaml, yaml_language, YamlUnitViewport, yaml_syntax_utf16);
check_language!(wast, wast_language, WastUnitViewport, wast_syntax_utf16);
