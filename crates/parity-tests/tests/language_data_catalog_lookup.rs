use std::{ptr, sync::Arc};

use codemirror_rs::language_data::{CatalogLanguageExt, LANGUAGES, LanguageDescription};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

fn stock(name: &str) -> &'static LanguageDescription {
    LANGUAGES.iter().find(|entry| entry.name == name).unwrap()
}

#[test]
fn borrowed_catalog_lookups_keep_stock_identity() {
    for line in include_str!("fixtures/language_data_catalog_lookup.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        match row["case"].as_str().unwrap() {
            "filename" | "name" => check_lookup(&row),
            "load" => assert_eq!(load_trace(&row), row["trace"], "{row}"),
            "loadedParser" => assert_eq!(loaded_parser_trace(), row),
            other => panic!("unexpected lookup case: {other}"),
        }
    }
}

fn ordered_stock(row: &Value) -> Vec<&'static LanguageDescription> {
    match row["order"].as_array() {
        Some(order) => order
            .iter()
            .map(|name| stock(name.as_str().unwrap()))
            .collect(),
        None => LANGUAGES.iter().collect(),
    }
}

fn check_lookup(row: &Value) {
    let query = row["query"].as_str().unwrap();
    let found = {
        let catalog = ordered_stock(row);
        match row["fuzzy"].as_bool() {
            Some(fuzzy) => LanguageDescription::match_name_refs(&catalog, query, fuzzy),
            None => LanguageDescription::match_filename_refs(&catalog, query),
        }
    };
    let expected = row["match"].as_str().map(stock);
    // A borrowed lookup outlives the temporary list and returns the original entry.
    assert_eq!(
        found.map(ptr::from_ref),
        expected.map(ptr::from_ref),
        "{row}"
    );
}

fn load_trace(row: &Value) -> Value {
    let catalog = ordered_stock(row);
    let &[expected, unselected] = catalog.as_slice() else {
        panic!("expected two entries: {row}");
    };
    let query = row["query"].as_str().unwrap();
    let alias = row["alias"].as_str().unwrap();
    let winner = LanguageDescription::match_filename_refs(&catalog, query).unwrap();
    let by_alias = LanguageDescription::match_name_refs(&catalog, alias, false).unwrap();
    assert!(ptr::eq(winner, expected));
    assert!(ptr::eq(by_alias, expected));
    let handle = winner.catalog_support_load().unwrap();
    let alias_handle = by_alias.catalog_support_load().unwrap();
    let other = unselected.catalog_support_load().unwrap();
    assert!(ptr::eq(handle, alias_handle));
    assert!(ptr::eq(handle.description(), expected));
    assert!(!ptr::eq(handle, other));
    let cold_after_lookup = [handle, other]
        .iter()
        .all(|handle| handle.pending_load().is_none() && handle.support().is_none());

    let first = handle.load();
    let mut joined = alias_handle.load();
    let same_attempt = first.same_attempt(&joined);
    drop(first);
    let pending_after_drop = handle
        .pending_load()
        .is_some_and(|pending| pending.same_attempt(&joined))
        && handle.support().is_none();
    let loaded = (&mut joined).now_or_never().unwrap().unwrap();
    let cached = handle.load();
    let same_cached_attempt = cached.same_attempt(&joined);
    let same_cached_support = Arc::ptr_eq(&loaded, &cached.now_or_never().unwrap().unwrap())
        && Arc::ptr_eq(&loaded, &alias_handle.support().unwrap());
    assert!(handle.pending_load().is_none());
    let other_cold = other.pending_load().is_none() && other.support().is_none();
    json!({
        "coldAfterLookup": cold_after_lookup,
        "sameAttempt": same_attempt,
        "pendingAfterDrop": pending_after_drop,
        "sameCachedAttempt": same_cached_attempt,
        "sameCachedSupport": same_cached_support,
        "otherCold": other_cold,
    })
}

fn loaded_parser_trace() -> Value {
    let wasm = stock("WebAssembly");
    let loaded = wasm
        .catalog_support_load()
        .unwrap()
        .load()
        .now_or_never()
        .unwrap()
        .unwrap();
    let parser_name = loaded.catalog_language_info().unwrap().name;
    let filename = format!("example.{parser_name}");
    let found = LanguageDescription::match_filename_refs(&[wasm], &filename).unwrap();
    assert!(ptr::eq(found, wasm));
    let catalog: Vec<_> = LANGUAGES.iter().collect();
    let matched = |fuzzy| {
        LanguageDescription::match_name_refs(&catalog, parser_name, fuzzy).map(|entry| entry.name)
    };
    json!({"case": "loadedParser", "parserName": parser_name,
        "exact": matched(false), "fuzzy": matched(true)})
}
