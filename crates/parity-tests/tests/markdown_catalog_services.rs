use std::sync::Arc;

use codemirror_rs::{
    Assoc, Compartment, EditorState, Extension, Transaction,
    language::{
        fold::{foldable_in_state, syntax_fold_in_state},
        get_indentation,
    },
    language_data::{CatalogLanguageExt, LANGUAGES, NativeLanguage, attached_language_snapshot},
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn inspect(state: &EditorState, probes: &Value) -> Value {
    let snapshot = attached_language_snapshot(state);
    let rows: Vec<_> = probes
        .as_array()
        .unwrap()
        .iter()
        .map(|probe| {
            let number = probe["line"].as_u64().unwrap() as usize;
            let line = state.text().line(number).unwrap().range;
            let fold = foldable_in_state(state, line.start, line.end).map(|r| [r.start, r.end]);
            let html = snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.language_at(line.start, Assoc::After) == Some(NativeLanguage::Html)
            });
            let mut row = json!({"line": number, "fold": fold, "html": html});
            if probe.get("indent").is_some() {
                row["indent"] =
                    json!(get_indentation(state, line.start, Default::default(), None).unwrap());
            }
            row
        })
        .collect();
    json!(rows)
}

#[test]
fn stock_markdown_keeps_mounted_syntax_when_heading_support_is_removed() {
    let mut rows = include_str!("fixtures/markdown_catalog_services.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let fixture = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let packages = fixture["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 2);
    for (pin, name) in packages
        .iter()
        .zip(["@codemirror/language-data", "@codemirror/lang-markdown"])
    {
        let want = manifest["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|want| want["name"] == name)
            .unwrap();
        assert_eq!(pin["name"], name);
        for key in ["version", "tarball", "integrity", "commit"] {
            assert_eq!(pin[key], want[key], "{name}: {key}");
        }
    }
    let [parser_only, support_only, full] = ["parserOnly", "supportOnly", "full"].map(|mode| {
        let row = rows.next().unwrap();
        assert_eq!(row["mode"], mode);
        row["probes"].clone()
    });
    assert!(rows.next().is_none());

    let bundle = LANGUAGES
        .iter()
        .find(|entry| entry.name == "Markdown")
        .unwrap()
        .catalog_support_load()
        .unwrap()
        .load()
        .now_or_never()
        .unwrap()
        .unwrap();
    let source = fixture["source"].as_str().unwrap();
    let create = |extensions| EditorState::with_extensions(source, extensions).unwrap();
    let slot = Compartment::new();
    let mut state = create(Extension::group([
        bundle.language_extension().unwrap(),
        slot.of(Extension::default()),
    ]));
    let original = attached_language_snapshot(&state).unwrap();
    assert_eq!(inspect(&state, &parser_only), parser_only, "parser only");

    let support = bundle.support_extension().unwrap();
    let without_parser = create(support.clone());
    assert!(attached_language_snapshot(&without_parser).is_none());
    assert_eq!(
        inspect(&without_parser, &support_only),
        support_only,
        "support only"
    );
    let stock = create(bundle.extension().unwrap());
    assert_eq!(inspect(&stock, &full), full, "stock bundle");

    for (extension, expected) in [(support, &full), (Extension::default(), &parser_only)] {
        state
            .update(Transaction::default().with_effects([slot.reconfigure(extension)]))
            .unwrap();
        assert!(Arc::ptr_eq(
            &original,
            &attached_language_snapshot(&state).unwrap()
        ));
        assert_eq!(
            inspect(&state, expected),
            *expected,
            "after support reconfiguration"
        );
        // Even the full bundle gets its heading folds from the service, not syntax.
        for probe in parser_only.as_array().unwrap() {
            let line = state
                .text()
                .line(probe["line"].as_u64().unwrap() as usize)
                .unwrap()
                .range;
            let syntax_fold =
                syntax_fold_in_state(&state, line.start, line.end).map(|r| [r.start, r.end]);
            assert_eq!(
                json!(syntax_fold),
                probe["fold"],
                "syntax fold on line {}",
                probe["line"]
            );
        }
    }
}
