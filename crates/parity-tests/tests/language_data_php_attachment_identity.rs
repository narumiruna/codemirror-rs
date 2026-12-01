use std::{collections::HashMap, sync::Arc};

use codemirror_rs::{
    Assoc, Change, ChangeSet, Compartment, EditorState, Extension, Transaction,
    language_data::{
        CatalogLanguageExt, LANGUAGES, LanguageDescription, NativeSyntax, PhpBase,
        PhpSupportConfig, ScriptCompletionSource, attached_language_snapshot, php_configured,
        php_language_extension,
    },
};
use futures_util::FutureExt;
use serde_json::{Value, json};

#[test]
fn catalog_php_reuses_only_the_same_active_parser() {
    let by_name = LanguageDescription::match_name(LANGUAGES, "php", false).unwrap();
    let by_file = LanguageDescription::match_filename(LANGUAGES, "example.phtml").unwrap();
    let pending = by_name.catalog_support_load().unwrap().load();
    let waiter = by_file.catalog_support_load().unwrap().load();
    assert!(waiter.same_attempt(&pending));
    let loaded = pending.now_or_never().unwrap().unwrap();
    let waited = waiter.now_or_never().unwrap().unwrap();
    assert!(Arc::ptr_eq(&loaded, &waited));
    let no_base = || {
        php_configured(PhpSupportConfig {
            plain: false,
            base: PhpBase::None,
        })
    };
    let bundles = HashMap::from([
        ("stock", loaded.extension().unwrap()),
        ("default-a", php_configured(PhpSupportConfig::default())),
        ("default-b", php_configured(PhpSupportConfig::default())),
        ("bare", php_language_extension()),
        ("no-base-a", no_base()),
        ("no-base-b", no_base()),
    ]);
    let expected: Vec<Value> = include_str!("fixtures/language_data_php_attachment_identity.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let source = expected[0]["doc"].as_str().unwrap();
    let slot = Compartment::new();
    let mut state = EditorState::with_extensions(source, slot.of(Extension::default())).unwrap();
    let mut retained = None;
    let mut differences = Vec::new();
    for row in expected {
        let before = attached_language_snapshot(&state);
        let ids = row["ids"].as_array().unwrap();
        let extension =
            Extension::group(ids.iter().map(|id| bundles[id.as_str().unwrap()].clone()));
        let mut tr = Transaction::default();
        if let Some(edit) = row.get("edit") {
            let (from, to, insert): (usize, usize, String) =
                serde_json::from_value(edit.clone()).unwrap();
            tr = Transaction::new(ChangeSet::single(Change::new(from..to, insert)).unwrap());
        }
        state
            .update(tr.with_effects([slot.reconfigure(extension)]))
            .unwrap();
        let after = attached_language_snapshot(&state);
        let reused = matches!((&before, &after), (Some(a), Some(b)) if Arc::ptr_eq(a, b));
        let root = after.as_ref().map(|snapshot| {
            let NativeSyntax::Php(doc) = snapshot.syntax() else {
                panic!("expected PHP")
            };
            assert_eq!(snapshot.text(), state.text());
            doc.root().name()
        });
        let doc = state.text().as_str();
        let at_html = doc.find("<main").unwrap() + 3;
        let words = state.language_data_at::<&str>("wordChars", 8, Assoc::Before);
        let html_sources = state.language_data_at::<ScriptCompletionSource>(
            "autocomplete",
            at_html,
            Assoc::Before,
        );
        let actual = json!({"doc": doc, "reused": reused, "root": root, "words": words, "htmlSources": html_sources.len()});
        for (key, value) in actual.as_object().unwrap() {
            if *value != row[key] {
                differences.push(format!(
                    "{} / {key}: native {value}, pin {}",
                    row["step"], row[key]
                ));
            }
        }
        if retained.is_none() {
            retained = after;
        }
    }
    assert_eq!(
        retained.unwrap().text().as_str(),
        "<?php echo $x; ?><main>ok</main>"
    );
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
