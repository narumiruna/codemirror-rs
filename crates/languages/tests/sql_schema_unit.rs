use std::{collections::HashMap, sync::Arc, time::Duration};

use codemirror_autocomplete::autocomplete::{
    SectionRank,
    session::CompletionItem,
    utf16::{
        Completion, CompletionSourceResult, CompletionSourceSession, PickedCompletion,
        completion_sources_at, picked_completion,
    },
};
use codemirror_languages::{
    language::{
        sql::{
            SqlDialect, SqlDialectSpec, SqlLanguage, SqlNamespace, SqlSchemaConfig,
            SqlSchemaOption, SqlUnitSchemaConfig, keyword_completion_support_utf16,
            schema_completion_source_utf16, schema_completion_support_utf16, sql_syntax_utf16,
        },
        yaml::frontmatter_language::utf16::YamlUnitFrontmatterLanguage,
    },
    language_data::{java_language, json_language},
};
use codemirror_state::utf16::{
    Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, StateConfig, Text,
    TextInput, TransactionChanges, TransactionSpec,
};
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/sql_schema_unit.jsonl");

struct Replay {
    configs: HashMap<String, Value>,
    languages: HashMap<&'static str, (SqlLanguage, SqlDialectSpec<'static>)>,
    options: Vec<Value>,
    spans: Vec<Vec<u16>>,
    rows: Vec<Value>,
}

impl Replay {
    fn new() -> Self {
        let mut replay = Self {
            configs: HashMap::new(),
            languages: [
                ("custom", "«", true),
                ("bracket", "[", false),
                ("astral", "😀", false),
                ("insensitive", "\"", true),
            ]
            .into_iter()
            .map(|(name, identifier_quotes, case_insensitive_identifiers)| {
                let spec = SqlDialectSpec {
                    identifier_quotes,
                    case_insensitive_identifiers,
                    ..Default::default()
                };
                (name, (SqlLanguage::define(spec), spec))
            })
            .collect(),
            options: Vec::new(),
            spans: Vec::new(),
            rows: Vec::new(),
        };
        for line in FIXTURE.lines() {
            let row: Value = serde_json::from_str(line).unwrap();
            match str(&row["kind"]) {
                "config" => {
                    replay.configs.insert(str(&row["name"]).to_owned(), row);
                }
                "options" => replay.options.push(row["options"].clone()),
                "spans" => replay.spans = serde_json::from_value(row["spans"].clone()).unwrap(),
                _ => replay.rows.push(row),
            }
        }
        replay
    }

    fn language(&self, name: &str) -> (&SqlLanguage, SqlDialectSpec<'static>) {
        if let Some(dialect) = SqlDialect::from_export(name) {
            (dialect.language(), dialect.spec())
        } else {
            let (lang, spec) = &self.languages[name];
            (lang, *spec)
        }
    }

    fn with_config<T>(
        &self,
        key: &str,
        dialect: SqlDialectSpec<'_>,
        build: impl FnOnce(SqlSchemaConfig<'_>) -> T,
    ) -> T {
        let config = &self.configs[key];
        let schema = config
            .get("schema")
            .map(|value| namespace(value, |v| str(v).to_owned(), item));
        let extras = |key| {
            config[key]
                .as_array()
                .into_iter()
                .flatten()
                .map(item)
                .collect::<Vec<_>>()
        };
        build(SqlSchemaConfig {
            dialect,
            schema: schema.as_ref(),
            default_schema: config["defaultSchema"].as_str(),
            default_table: config["defaultTable"].as_str(),
            tables: &extras("tables"),
            schemas: &extras("schemas"),
        })
    }

    fn assert_result(
        &self,
        state: &EditorState,
        row: &Value,
        result: Option<CompletionSourceResult>,
    ) {
        let expected = &row["result"];
        let label = &row["label"];
        let Some(result) = result else {
            assert!(expected.is_null(), "missing result: {label}, {row}");
            return;
        };
        assert!(!expected.is_null(), "unexpected result: {label}, {row}");
        let actual = json!([
            result.from,
            result.to,
            result.filter,
            self.spans
                .iter()
                .map(|text| { result.valid_for.as_ref().unwrap()(text, 0..text.len(), state) })
                .collect::<Vec<_>>(),
        ]);
        assert_eq!(
            actual,
            json!([
                expected["from"],
                expected["to"],
                expected["filter"],
                expected["valid"]
            ]),
            "{label}"
        );
        assert_eq!(
            Value::Array(result.options.iter().map(|item| encode(item)).collect()),
            self.options[index(&expected["options"])],
            "{label}: options"
        );
    }
}

fn str(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn index(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn item(value: &Value) -> CompletionItem {
    let text = |key| value[key].as_str().map(str::to_owned);
    CompletionItem {
        display_label: text("displayLabel"),
        sort_text: text("sortText"),
        detail: text("detail"),
        kind: text("type"),
        info: text("info"),
        insert: text("apply"),
        boost: value["boost"].as_i64().map_or(0, |n| n as i32),
        section: value.get("section").map(|section| {
            (
                str(&section["name"]).to_owned(),
                SectionRank::Fixed(section["rank"].as_i64().unwrap() as i32),
            )
        }),
        ..CompletionItem::new(str(&value["label"]))
    }
}

fn namespace<T, K>(
    value: &Value,
    name: fn(&Value) -> K,
    item: fn(&Value) -> T,
) -> SqlNamespace<T, K> {
    if let Some(options) = value.as_array() {
        SqlNamespace::Completions(
            options
                .iter()
                .map(|value| {
                    if value.is_string() || value.get("units").is_some() {
                        SqlSchemaOption::Name(name(value))
                    } else {
                        SqlSchemaOption::Item(Box::new(item(value)))
                    }
                })
                .collect(),
        )
    } else if let Some(own) = value.get("self") {
        SqlNamespace::WithSelf {
            completion: Box::new(item(own)),
            children: Box::new(namespace(&value["children"], name, item)),
        }
    } else {
        SqlNamespace::Namespaces(
            value["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| (name(&entry[0]), namespace(&entry[1], name, item)))
                .collect(),
        )
    }
}

fn encode(item: &PickedCompletion) -> Value {
    let section = item.section.as_ref().map(|(name, rank)| match rank {
        SectionRank::Fixed(rank) => json!([name, rank]),
        _ => unreachable!(),
    });
    json!([
        item.label,
        item.kind,
        item.insert,
        item.display_label,
        item.sort_text,
        item.detail,
        item.info,
        item.boost.unwrap_or(0),
        section
    ])
}

fn editor(text: &Text, pos: usize, extension: Extension, row: &Value) -> EditorState {
    let separator = row.get("separator").map_or_else(
        || vec![13, 10],
        |value| serde_json::from_value(value.clone()).unwrap(),
    );
    EditorState::new_with_extensions(
        TextInput::Text(text),
        EditorSelection::single(pos, pos),
        Extension::group([
            extension,
            StateConfig::default()
                .with_line_separator(&separator)
                .into(),
        ]),
    )
    .unwrap()
}

fn text(lines: &Value) -> Text {
    let lines: Vec<Vec<u16>> = serde_json::from_value(lines.clone()).unwrap();
    Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
}

fn assert_pick(state: &EditorState, expected: &Value) {
    let mut session =
        CompletionSourceSession::new(state, Default::default(), |a, b| a.label.cmp(b.label))
            .unwrap();
    assert!(session.start_completion(Duration::ZERO));
    assert!(session.poll(Duration::from_millis(50)).unwrap());
    let ready = session.ready().unwrap();
    let row = ready
        .rows()
        .iter()
        .find(|row| encode(&row.item) == expected["option"])
        .unwrap_or_else(|| panic!("pick not available: {expected}"));
    let original = sql_syntax_utf16(state).unwrap().unwrap();
    let edit = ready.accept(state, row).unwrap().unwrap().apply().unwrap();
    assert_eq!(
        encode(edit.annotation(picked_completion()).unwrap()),
        expected["option"]
    );
    assert_eq!(
        edit.is_user_event("input.complete"),
        expected["event"].as_bool().unwrap()
    );
    assert_eq!(edit.state.text(), &text(&expected["lines"]));
    assert_eq!(
        edit.state.selection().main().head(),
        index(&expected["caret"])
    );
    assert_eq!(
        edit.inverse.apply(edit.state.text()).unwrap(),
        *state.text()
    );
    let next = sql_syntax_utf16(&edit.state).unwrap().unwrap();
    assert!(!Arc::ptr_eq(&original, &next));
    assert_eq!(next.text(), edit.state.text());
    assert_eq!(original.text(), state.text());
    assert!(ready.accept(&edit.state, row).unwrap().is_none());
}

#[test]
fn direct_and_registered_queries_and_string_picks_match_the_offline_pin() {
    let replay = Replay::new();
    for row in replay
        .rows
        .iter()
        .filter(|row| row["kind"] == "query" && row["key"] != "units")
    {
        let key = str(&row["key"]);
        let (lang, spec) = replay.language(str(&row["dialect"]));
        let source = replay.with_config(key, spec, schema_completion_source_utf16);
        // Registration uses the installed language, not this config's quote spec.
        let support = replay.with_config(key, Default::default(), |config| {
            schema_completion_support_utf16(lang, config)
        });
        let pos = index(&row["at"]);
        let explicit = row["explicit"].as_bool().unwrap();
        let text = text(&row["lines"]);
        let host = row["host"].as_str().unwrap_or("SQL");
        let grammar = match host {
            "SQL" => lang.utf16_extension(false),
            "JSON" => json_language().utf16_extension(),
            "Java" => java_language().utf16_extension(),
            "JavaBody" => {
                YamlUnitFrontmatterLanguage::new(|units| java_language().parse_utf16(units))
                    .extension()
            }
            "bare" => Extension::default(),
            _ => panic!("unknown fixture host: {host}"),
        };
        let state = editor(&text, pos, Extension::group([grammar, support]), row);
        replay.assert_result(&state, row, source(&state, pos, explicit).unwrap());
        assert!(source(&state, text.len() + 1, true).unwrap().is_none());
        let sources = completion_sources_at(&state, pos).unwrap();
        assert_eq!(sources.len(), usize::from(host == "SQL" && key != "none"));
        if let [registered] = sources.as_slice() {
            replay.assert_result(&state, row, registered(&state, pos, explicit).unwrap());
        }
        if let Some(expected) = row.get("pick") {
            assert_pick(&state, expected);
        }
    }
}

fn name_units(v: &Value) -> Vec<u16> {
    if let Some(s) = v.as_str() {
        s.encode_utf16().collect()
    } else {
        serde_json::from_value(v["units"].clone()).unwrap()
    }
}

fn exact_item(v: &Value) -> Arc<PickedCompletion> {
    Arc::new(PickedCompletion {
        kind: v.get("type").map(name_units),
        insert: v.get("apply").map(name_units),
        detail: v.get("detail").map(name_units),
        ..PickedCompletion::from(&Completion::new(&name_units(&v["label"])))
    })
}

#[test]
fn exact_schema_direct_queries_and_installed_picks_match_the_pin() {
    let replay = Replay::new();
    let cfg = &replay.configs["units"];
    let schema = namespace(&cfg["schema"], name_units, exact_item);
    let extras = |k: &str| {
        cfg[k]
            .as_array()
            .unwrap()
            .iter()
            .map(exact_item)
            .collect::<Vec<_>>()
    };
    let config = SqlUnitSchemaConfig {
        schema: Some(&schema),
        default_schema: Some(&name_units(&cfg["defaultSchema"])),
        default_table: Some(&name_units(&cfg["defaultTable"])),
        tables: &extras("tables"),
        schemas: &extras("schemas"),
        ..Default::default()
    };
    for row in replay.rows.iter().filter(|row| row["key"] == "units") {
        let (lang, dialect) = replay.language(str(&row["dialect"]));
        let direct = SqlUnitSchemaConfig { dialect, ..config }.completion_source();
        let at = index(&row["at"]);
        let explicit = row["explicit"].as_bool().unwrap();
        let state = editor(
            &text(&row["lines"]),
            at,
            lang.utf16_support_units(false, config, false),
            row,
        );
        let sources = completion_sources_at(&state, at).unwrap();
        assert_eq!(sources.len(), 2);
        for source in [&direct, &sources[0]] {
            let result = source(&state, at, explicit).unwrap();
            let shared: Vec<_> = config
                .tables
                .iter()
                .chain(config.schemas)
                .map(|item| {
                    result
                        .as_ref()
                        .and_then(|r| r.options.iter().position(|o| Arc::ptr_eq(o, item)))
                        .map_or(-1, |index| index as i32)
                })
                .collect();
            assert_eq!(json!(shared), row["shared"], "{}", row["label"]);
            replay.assert_result(&state, row, result);
        }
        if let Some(expected) = row.get("pick") {
            assert_pick(&state, expected);
        }
    }
}

#[test]
fn stock_bundle_installs_the_schema_before_uppercase_keywords() {
    let replay = Replay::new();
    let (lang, spec) = replay.language("StandardSQL");
    let check = |key, count| {
        let state = editor(
            &Text::default(),
            0,
            replay.with_config(key, spec, |config| lang.utf16_support(false, config, true)),
            &Value::Null,
        );
        let sources = completion_sources_at(&state, 0).unwrap();
        assert_eq!(sources.len(), count);
        let keywords = sources.last().unwrap()(&state, 0, true).unwrap().unwrap();
        assert_eq!(
            String::from_utf16(&keywords.options[0].label).unwrap(),
            "FALSE"
        );
        if let [schema, _] = sources.as_slice() {
            let result = schema(&state, 0, true).unwrap().unwrap();
            let expected =
                replay.with_config(key, spec, schema_completion_source_utf16)(&state, 0, true)
                    .unwrap()
                    .unwrap();
            assert_eq!(result.options, expected.options);
        }
    };
    check("first", 2);
    check("none", 1);
}

#[test]
fn the_same_source_uses_current_and_retained_statement_trees_after_edits() {
    let replay = Replay::new();
    let mut rows = replay.rows.iter().filter(|row| row["kind"] == "edit");
    let first = rows.next().unwrap();
    let (lang, spec) = replay.language("StandardSQL");
    let support = replay.with_config("main", spec, |config| {
        schema_completion_support_utf16(lang, config)
    });
    let at = index(&first["at"]);
    let mut state = editor(
        &text(&first["lines"]),
        at,
        Extension::group([lang.utf16_extension(false), support]),
        first,
    );
    let source = completion_sources_at(&state, at).unwrap().pop().unwrap();
    let retained = state.clone();
    for row in std::iter::once(first).chain(rows) {
        if let Some(change) = row.get("change") {
            let insert: Vec<_> = str(&change["insert"]).encode_utf16().collect();
            let change = ChangeSet::of(
                state.text().len(),
                [Change::new(
                    index(&change["from"])..index(&change["to"]),
                    Text::from_units(&insert).unwrap(),
                )],
            )
            .unwrap();
            state = state
                .prepare_transaction(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&change)),
                    ..Default::default()
                }])
                .unwrap()
                .apply()
                .unwrap()
                .state;
        }
        assert_eq!(state.text(), &text(&row["lines"]));
        assert!(Arc::ptr_eq(
            &source,
            &completion_sources_at(&state, at).unwrap()[0]
        ));
        replay.assert_result(&state, row, source(&state, at, false).unwrap());
    }
    replay.assert_result(&retained, first, source(&retained, at, false).unwrap());
}

fn seen(state: &EditorState) -> Value {
    let at = state.selection().main().head();
    Value::Array(
        completion_sources_at(state, at)
            .unwrap()
            .iter()
            .map(|source| {
                let result = source(state, at, true).unwrap().unwrap();
                json!([
                    result.options.len(),
                    result.options.first().map(|item| &item.label)
                ])
            })
            .collect(),
    )
}

#[test]
fn data_sources_follow_active_sql_and_extension_order_without_changing_old_states() {
    let replay = Replay::new();
    let parser = Compartment::new();
    let support = Compartment::new();
    let mut state = editor(
        &Text::default(),
        0,
        Extension::group([
            parser.of(Extension::default()),
            support.of(Extension::default()),
        ]),
        &Value::Null,
    );
    let mut retained = Vec::new();
    for row in &replay.rows {
        match str(&row["kind"]) {
            "route" => {
                let active = Extension::group(row["active"].as_array().unwrap().iter().map(
                    |name| match str(name) {
                        "JSON" => json_language().utf16_extension(),
                        name => replay.language(name).0.utf16_extension(false),
                    },
                ));
                let sources =
                    Extension::group(row["sources"].as_array().unwrap().iter().map(|pair| {
                        let (lang, spec) = replay.language(str(&pair[0]));
                        let key = str(&pair[1]);
                        if key == "keyword" {
                            keyword_completion_support_utf16(lang, false)
                        } else {
                            replay.with_config(key, spec, |config| {
                                schema_completion_support_utf16(lang, config)
                            })
                        }
                    }));
                state = state
                    .prepare_transaction(&[TransactionSpec {
                        effects: &[parser.reconfigure(active), support.reconfigure(sources)],
                        ..Default::default()
                    }])
                    .unwrap()
                    .apply()
                    .unwrap()
                    .state;
                assert_eq!(seen(&state), row["seen"], "{row}");
                if let Some(upstream) = row.get("direct") {
                    assert!(sql_syntax_utf16(&state).unwrap().is_none());
                    let source = replay.with_config(
                        "first",
                        SqlDialect::StandardSql.spec(),
                        schema_completion_source_utf16,
                    );
                    replay.assert_result(
                        &state,
                        &json!({"label": "inactive SQL", "result": upstream}),
                        source(&state, 0, true).unwrap(),
                    );
                }
                retained.push(state.clone());
            }
            "retained" => assert_eq!(
                Value::Array(retained.iter().map(seen).collect()),
                row["seen"]
            ),
            _ => (),
        }
    }
}
