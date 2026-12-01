use std::sync::{Arc, LazyLock, Mutex};

use codemirror_rs::{
    Assoc, Compartment, EditorState, Extension, Facet, Transaction,
    autocomplete::session::CompletionItem,
    language::html::{HtmlBase, HtmlCompletionConfig, HtmlTagSpec},
    language_data::{
        JinjaSupportConfig, LiquidSupportConfig, ScriptCompletionSource, TemplatePropertySource,
        jinja_configured, liquid_configured,
    },
};
use serde_json::{Value, json};

static PHASE: LazyLock<Facet<&'static str, &'static str>> =
    LazyLock::new(|| Facet::new(|items: &[&&'static str]| items.first().map_or("", |&item| *item)));

fn item(label: impl Into<String>, kind: &str) -> CompletionItem {
    let mut item = CompletionItem::new(label);
    item.kind = Some(kind.into());
    item
}

fn extension(mode: &str, phase: &'static str, calls: Arc<Mutex<Vec<Value>>>) -> Extension {
    let properties: TemplatePropertySource = Arc::new(move |path, state, at, explicit| {
        let phase = *state.context().facet(&PHASE).unwrap();
        calls
            .lock()
            .unwrap()
            .push(json!([path, phase, at, explicit]));
        if path.first() == Some(&"account") {
            vec![item(format!("{phase}:{}", path[1..].join(".")), "property")]
        } else {
            vec![]
        }
    });
    let base = HtmlBase::default().with_completion(HtmlCompletionConfig {
        extra_tags: &[HtmlTagSpec {
            children: Some(&["x-hint"]),
            ..HtmlTagSpec::new("aside")
        }],
        ..Default::default()
    });
    let mut custom_if = CompletionItem::new("if");
    custom_if.detail = Some(format!("custom {phase}"));
    let tags = [custom_if, CompletionItem::new(format!("xTag-{phase}"))];
    let variables = [item(format!("account-{phase}"), "variable")];
    let support = match mode {
        "jinja" => jinja_configured(JinjaSupportConfig {
            base,
            tags: &tags,
            variables: &variables,
            properties: Some(properties),
        }),
        "liquid" => liquid_configured(LiquidSupportConfig {
            base,
            tags: &tags,
            variables: &variables,
            filters: &[item(format!("trim-{phase}"), "function")],
            properties: Some(properties),
        }),
        _ => panic!("unknown template {mode}"),
    };
    Extension::group([PHASE.of(phase), support])
}

fn inspect(state: &EditorState, at: usize, explicit: bool, calls: &Mutex<Vec<Value>>) -> Value {
    calls.lock().unwrap().clear();
    let results =
        state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
    let values: Vec<_> = results
        .iter()
        .map(|query| {
            query(state, at, explicit).map(|result| {
                let items: Vec<_> = result
                    .options
                    .iter()
                    .map(|item| json!([item.label, item.kind, item.detail]))
                    .collect();
                json!({"from": result.from, "to": result.to, "items": items})
            })
        })
        .collect();
    json!({"results": values, "calls": &*calls.lock().unwrap()})
}

#[test]
fn configured_template_sources_match_the_pin_and_read_the_query_state() {
    for line in include_str!("fixtures/template_configured_completion.jsonl")
        .lines()
        .skip(1)
    {
        let row: Value = serde_json::from_str(line).unwrap();
        let mode = row["mode"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let at = serde_json::from_value(row["at"].clone()).unwrap();
        let explicit = row["explicit"].as_bool().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let slot = Compartment::new();
        let mut state = EditorState::with_extensions(
            row["doc"].as_str().unwrap(),
            slot.of(extension(mode, "initial", calls.clone())),
        )
        .unwrap();
        let retained = state.clone();
        state
            .update(
                Transaction::default().with_effects([slot.reconfigure(extension(
                    mode,
                    "current",
                    calls.clone(),
                ))]),
            )
            .unwrap();
        assert_eq!(
            inspect(&state, at, explicit, &calls),
            row["current"],
            "{mode}: {name}"
        );
        assert_eq!(
            inspect(&retained, at, explicit, &calls),
            row["retained"],
            "{mode}: {name}: retained"
        );
        if name == "member" {
            let sources =
                state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
            assert_eq!(sources.len(), 1);
            calls.lock().unwrap().clear();
            for bad_at in [1, 8, state.text().len() + 1] {
                assert!(
                    sources[0](&state, bad_at, true).is_none(),
                    "{mode}: invalid hit {bad_at}"
                );
            }
            assert!(calls.lock().unwrap().is_empty());
        }
    }
}
