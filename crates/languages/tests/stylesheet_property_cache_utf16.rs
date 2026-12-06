use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use codemirror_autocomplete::autocomplete::utf16::{CompletionSourceResult, completion_sources_at};
use codemirror_languages::language::{
    css::{
        css_language,
        utf16::{
            CssPropertySnapshot, css_completion_support, css_extension,
            css_property_cache_extension, define_css_completion_source,
        },
    },
    html::html_language,
    less::utf16::less_extension,
    sass::{SassDialect, utf16::sass_extension},
};
use codemirror_state::{
    LanguageData,
    utf16::{
        ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionPlan,
    },
};
use serde_json::{Value, json};

fn units(value: &Value) -> Vec<Vec<u16>> {
    serde_json::from_value(value.clone()).unwrap()
}

fn support(language: &str) -> Extension {
    match language {
        "css" => css_extension(),
        "less" => less_extension(),
        "scss" => sass_extension(SassDialect::Scss),
        "sass" => sass_extension(SassDialect::Indented),
        "html" => Extension::group([
            html_language().with_css_mounts().utf16_extension(),
            css_completion_support(),
        ]),
        "custom" => Extension::group([
            css_language().utf16_extension(),
            css_language().utf16_data(
                LanguageData::default()
                    .with("autocomplete", define_css_completion_source(|_| false)),
            ),
        ]),
        _ => panic!("unknown language: {language}"),
    }
}

fn state(lines: &[Vec<u16>], extension: Extension) -> EditorState {
    let text = Text::from_lines(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap();
    EditorState::new_with_extensions(
        TextInput::Text(&text),
        EditorSelection::single(0, 0),
        extension,
    )
    .unwrap()
}

fn query(state: &EditorState, pos: usize, explicit: bool) -> Option<CompletionSourceResult> {
    let sources = completion_sources_at(state, pos).unwrap();
    let [source] = sources.as_slice() else {
        panic!("expected one stylesheet source at {pos}");
    };
    source(state, pos, explicit).unwrap()
}

fn options(result: &CompletionSourceResult) -> Value {
    json!(
        result
            .options
            .iter()
            .map(|option| {
                let kind = String::from_utf16(option.kind.as_ref().unwrap()).unwrap();
                (&option.label, kind, &option.insert)
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn late_capture_and_array_identity_match_the_pinned_module() {
    let mut rows = include_str!("fixtures/stylesheet_property_cache_utf16.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = rows.next().unwrap();
    let samples = units(&meta["samples"]);
    let cases = meta["cases"].as_object().unwrap();
    for row in rows {
        let host = Arc::new(Mutex::new(None));
        let checked = Arc::new(AtomicBool::new(false));
        let cache = css_property_cache_extension({
            let host = host.clone();
            let checked = checked.clone();
            move || {
                checked.store(true, Relaxed);
                host.lock().unwrap().clone()
            }
        });
        let states: Vec<_> = cases
            .iter()
            .map(|(key, case)| {
                let extension = support(case["language"].as_str().unwrap());
                (
                    key,
                    state(
                        &units(&case["lines"]),
                        Extension::group([extension, cache.clone()]),
                    ),
                )
            })
            .collect();
        assert!(
            !checked.load(Relaxed),
            "building states must not capture styles"
        );
        let mut seen = Vec::new();
        for step in row["steps"].as_array().unwrap() {
            let name = step["key"].as_str().unwrap();
            let case = &cases[name];
            let pos = serde_json::from_value(case["pos"].clone()).unwrap();
            let state = &states.iter().find(|(key, _)| *key == name).unwrap().1;
            let keys = &meta["keys"][step["host"].as_str().unwrap()];
            *host.lock().unwrap() = keys
                .is_array()
                .then(|| CssPropertySnapshot::from_style_keys(units(keys)));
            checked.store(false, Relaxed);
            let actual = query(state, pos, step["explicit"].as_bool().unwrap());
            let expected = &step["result"];
            let info = format!("{}: {step}", row["name"]);
            if let Some(expected) = step["checked"].as_bool() {
                assert_eq!(checked.load(Relaxed), expected, "host read: {info}");
            }
            let Some(result) = actual else {
                assert!(expected.is_null(), "missing result: {info}");
                continue;
            };
            let set: usize = serde_json::from_value(expected["set"].clone()).unwrap();
            assert_eq!(options(&result), row["sets"][set], "{info}");
            let identity = seen
                .iter()
                .position(|options| Arc::ptr_eq(options, &result.options))
                .unwrap_or_else(|| {
                    seen.push(result.options.clone());
                    seen.len() - 1
                });
            assert_eq!(identity, set, "result identity: {info}");
            assert_eq!(json!(result.from), expected["from"], "{info}");
            assert_eq!(result.to, None, "{info}");
            assert!(
                result.filter && result.commit_characters.is_empty(),
                "{info}"
            );
            let valid_for = result.valid_for.unwrap();
            let validity: Vec<_> = samples
                .iter()
                .map(|s| valid_for(s, 0..s.len(), state))
                .collect();
            assert_eq!(json!(validity), expected["valid"], "{info}");
        }
    }
}

#[test]
fn explicit_snapshot_overrides_without_reading_or_replacing_host_cache() {
    let checked = Arc::new(AtomicBool::new(false));
    let cache = css_property_cache_extension({
        let checked = checked.clone();
        move || {
            assert!(!checked.swap(true, Relaxed), "host is captured only once");
            Some(CssPropertySnapshot::from_style_keys([[u16::from(b'x')]]))
        }
    });
    let slot = Compartment::new();
    let empty = CssPropertySnapshot::from_style_keys([] as [&[u16]; 0]).extension();
    let initial = state(
        &["a { color: red; }".encode_utf16().collect()],
        Extension::group([css_extension(), cache, slot.of(empty.clone())]),
    );
    let run = |state| query(state, 6, false).unwrap().options;
    let explicit_empty = run(&initial);
    assert!(explicit_empty.is_empty());
    assert!(!checked.load(Relaxed));
    let configure = |state: &EditorState, extension| {
        let mut txn = TransactionPlan::new(ChangeSet::of(state.text().len(), []).unwrap());
        txn.effects.push(slot.reconfigure(extension));
        txn.apply(state).unwrap().state
    };
    let fallback = configure(&initial, Extension::default());
    let cached = run(&fallback);
    assert_eq!(&*cached[0].label, &[u16::from(b'x')]);
    assert!(checked.load(Relaxed));
    let overridden = configure(&fallback, empty);
    assert!(Arc::ptr_eq(&run(&overridden), &explicit_empty));
    let restored = configure(&overridden, Extension::default());
    assert!(Arc::ptr_eq(&run(&restored), &cached));
    assert!(Arc::ptr_eq(&run(&initial), &explicit_empty));
}
