use codemirror_autocomplete::autocomplete::{
    session::CompletionItem,
    utf16::{Completion, CompletionSourceResult, PickedCompletion, completion_sources_at},
};
use codemirror_languages::{
    language::sql::{
        SqlDialect, SqlDialectSpec, SqlLanguage, SqlNamespace, SqlSchemaConfig,
        sql_parse_clock_utf16,
    },
    language_data::SqlCompletionSource,
};
use codemirror_state::{Assoc, EditorState, utf16 as unit};
use serde_json::{Value, json};
use std::sync::Arc;

fn dialect_spec(pin: &Value) -> SqlDialectSpec<'_> {
    let spec = &pin["spec"];
    SqlDialectSpec {
        keywords: spec["keywords"].as_str().unwrap(),
        types: spec["types"].as_str().unwrap(),
        builtin: spec["builtin"].as_str().unwrap(),
        identifier_quotes: spec["identifierQuotes"].as_str().unwrap(),
        case_insensitive_identifiers: spec["caseInsensitiveIdentifiers"].as_bool().unwrap(),
        ..Default::default()
    }
}

fn parsed_state(doc: &[u16], pos: usize, support: unit::Extension) -> unit::EditorState {
    // These completion queries need the whole tree, independent of the 20 ms parse budget.
    unit::EditorState::new_with_extensions(
        unit::TextInput::Units(doc),
        unit::EditorSelection::single(pos, pos),
        unit::Extension::group([support, sql_parse_clock_utf16(|| 0)]),
    )
    .unwrap()
}

fn encoded(result: &CompletionSourceResult) -> Value {
    let s = |units: &Vec<u16>| String::from_utf16(units).unwrap();
    json!(
        result
            .options
            .iter()
            .map(|o| (
                s(&o.label),
                o.kind.as_ref().map(s),
                o.insert.as_ref().map(s)
            ))
            .collect::<Vec<_>>()
    )
}

#[test]
fn original_lone_table_key_returns_columns_from_the_installed_source() {
    use codemirror_languages::language::sql::SqlUnitSchemaConfig;
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/sql_dialect_support.json")).unwrap();
    let row = &pin["loneKey"];
    let key: Vec<u16> = serde_json::from_value(row[0].clone()).unwrap();
    let doc: Vec<u16> = serde_json::from_value(row[1].clone()).unwrap();
    let schema = SqlNamespace::Namespaces(vec![(
        key,
        SqlNamespace::Completions(vec![vec![105, 100].into()]),
    )]);
    let state = parsed_state(
        &doc,
        doc.len(),
        SqlDialect::StandardSql.language().utf16_support_units(
            false,
            SqlUnitSchemaConfig {
                schema: Some(&schema),
                ..Default::default()
            },
            false,
        ),
    );
    let sources = completion_sources_at(&state, doc.len()).unwrap();
    let result = sources[0](&state, doc.len(), true).unwrap().unwrap();
    assert_eq!(
        json!(
            result
                .options
                .iter()
                .map(|o| String::from_utf16(&o.label).unwrap())
                .collect::<Vec<_>>()
        ),
        row[2]
    );
}

#[test]
fn function_valued_schema_item_keeps_identity_until_quoted() {
    use codemirror_autocomplete::autocomplete::utf16::{
        CompletionApply, apply_shared_completion, insert_completion_text,
    };
    use codemirror_languages::language::sql::{
        SqlSchemaOption, schema_completion_source_items_utf16,
    };
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/sql_dialect_support.json")).unwrap();
    let dialect = SqlLanguage::define(dialect_spec(&pin)).configure_language(&[], Some("reports"));
    let item = Arc::new_cyclic(|weak: &std::sync::Weak<PickedCompletion>| {
        let weak = weak.clone();
        PickedCompletion {
            kind: Some("property".encode_utf16().collect()),
            apply: Some(CompletionApply::new(move |state, option, range| {
                assert!(std::ptr::eq(weak.as_ptr(), option));
                let plan = insert_completion_text(
                    state,
                    range,
                    &"chosen".encode_utf16().collect::<Vec<_>>(),
                )?;
                state.prepare_transaction(&[plan.as_spec()]).map(Some)
            })),
            ..PickedCompletion::from(&Completion::new(&[73, 68, 0xd800]))
        }
    });
    let schema = SqlNamespace::Namespaces(vec![(
        "stock".into(),
        SqlNamespace::Completions(vec![SqlSchemaOption::Item(Box::new(item.clone()))]),
    )]);
    let config = SqlSchemaConfig {
        dialect: dialect.spec(),
        schema: Some(&schema),
        ..Default::default()
    };
    let source = schema_completion_source_items_utf16(config);
    for row in pin["picks"].as_array().unwrap() {
        let doc = row[0].as_str().unwrap();
        let pos = row[1].as_u64().unwrap() as usize;
        let state = parsed_state(
            &doc.encode_utf16().collect::<Vec<_>>(),
            pos,
            dialect.utf16_support_items(false, config, false),
        );
        let sources = completion_sources_at(&state, pos).unwrap();
        assert_eq!(sources.len(), 2);
        let result = sources[0](&state, pos, true).unwrap().unwrap();
        assert_eq!(
            result.options,
            source(&state, pos, true).unwrap().unwrap().options
        );
        let option = &result.options[0];
        let tr = apply_shared_completion(&state, result.from..result.to.unwrap_or(pos), option)
            .unwrap()
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            json!([
                doc,
                pos,
                Arc::ptr_eq(option, &item),
                option.apply.is_some(),
                option.label,
                tr.state.text().to_units()
            ]),
            *row
        );
    }
}

#[test]
fn definitions_keep_original_options_and_configured_providers_keep_option_identity() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/sql_dialect_support.json")).unwrap();
    for (name, expected) in pin["table"].as_object().unwrap() {
        let spec = SqlDialect::from_export(name).unwrap().language().spec();
        let hash = |s: &str| {
            s.encode_utf16().fold(2166136261u32, |h, c| {
                (h ^ u32::from(c)).wrapping_mul(16777619)
            })
        };
        assert_eq!(
            json!([spec.keywords, spec.types, spec.builtin].map(hash)),
            *expected,
            "{name}"
        );
    }
    let spec = dialect_spec(&pin);
    let language = SqlLanguage::define(spec);
    let renamed = language.configure_language(&[], Some("reports"));
    let unnamed = renamed.configure_language(&[], Some(""));
    assert_eq!(
        json!([language.name(), renamed.name(), unnamed.name()]),
        pin["names"]
    );
    assert_eq!(renamed.spec(), spec);
    assert_eq!(renamed.words(), language.words());
    assert!(renamed.utf16_data_facet() == language.utf16_data_facet());
    let schema = SqlNamespace::Namespaces(vec![(
        "app.stock".into(),
        SqlNamespace::Completions(vec!["ID".into(), "two words".into()]),
    )]);
    let config = SqlSchemaConfig {
        schema: Some(&schema),
        default_schema: Some("app"),
        default_table: Some("stock"),
        ..Default::default()
    };
    let doc = "sql app.stock.ID";
    let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    let ext = renamed.utf16_support_with(false, config, true, |label, kind| {
        PickedCompletion::from(&Completion {
            kind: Some(&units(kind)),
            ..Completion::new(&units(&format!("@{label}")))
        })
    });
    let state = parsed_state(&units(doc), 0, ext);
    let sources = completion_sources_at(&state, 0).unwrap();
    let [schema, keywords] = &sources[..] else {
        panic!("expected two sources")
    };
    let root = schema(&state, 0, true).unwrap().unwrap();
    let child = schema(&state, doc.len(), false).unwrap().unwrap();
    assert_eq!(encoded(&root), pin["root"]);
    assert_eq!(encoded(&child), pin["child"]);
    assert_eq!(
        encoded(&keywords(&state, 0, true).unwrap().unwrap()),
        pin["kw"]
    );
    let shared = child
        .options
        .iter()
        .map(|c| root.options.iter().any(|r| Arc::ptr_eq(r, c)))
        .collect::<Vec<_>>();
    assert_eq!(json!(shared), pin["shared"]);
    // The byte bundle quotes schema options with the parser's dialect.
    let ext =
        SqlDialect::MySql.support_with(config, true, |s, _| CompletionItem::new(format!("@{s}")));
    let state = EditorState::with_extensions(doc, ext).unwrap();
    let sources: Vec<SqlCompletionSource> =
        state.language_data_at("autocomplete", doc.len(), Assoc::Before);
    let [schema, keywords] = sources.as_slice() else {
        panic!("expected byte schema and keywords")
    };
    assert_eq!(
        schema(&state, doc.len(), false).unwrap().options[0]
            .insert
            .as_deref(),
        Some("`ID`")
    );
    assert!(
        keywords(&state, 0, true)
            .unwrap()
            .options
            .iter()
            .any(|w| w.label == "@SELECT")
    );
}
