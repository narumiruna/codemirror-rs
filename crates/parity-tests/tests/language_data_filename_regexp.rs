use std::sync::{LazyLock, Mutex};

use codemirror_rs::{
    language_data::{FilenamePattern, LANGUAGES, LanguageDescription},
    stream_parser::utf16::RegExp,
};
use serde_json::{Value, json};

macro_rules! pattern {
    ($source:literal, $flags:literal) => {{
        static REGEXP: LazyLock<Mutex<RegExp>> =
            LazyLock::new(|| Mutex::new(RegExp::new($source, $flags).unwrap()));
        (
            FilenamePattern::from_ecmascript($source, $flags, &REGEXP),
            &REGEXP,
        )
    }};
}

#[test]
fn filename_lookup_uses_the_current_regexp_state_before_extension_fallback() {
    let patterns = [
        pattern!(r"^🦀-cfg\.json$", "g"),
        pattern!(r"^🦀-cfg\.json$", "g"),
        pattern!(r"cfg(?=\.json$)", "y"),
        pattern!(r"^(?=🦀)", "gu"),
        pattern!(r"^🦀-cfg\.json$", "i"),
    ];
    let stock = *LanguageDescription::match_name(LANGUAGES, "JSON", false).unwrap();
    let custom = |name, index: usize| LanguageDescription {
        name,
        aliases: &[],
        extensions: &[],
        filename: Some(patterns[index].0),
        ..stock
    };
    let descriptions = [
        stock,
        custom("Primary", 0),
        custom("Shadow", 0),
        custom("Independent", 1),
        custom("Sticky", 2),
        custom("Empty", 3),
        custom("Plain", 4),
    ];
    let mut indexes = Vec::new();
    for (step, line) in include_str!("fixtures/language_data_filename_regexp.jsonl")
        .lines()
        .enumerate()
    {
        let row: Value = serde_json::from_str(line).unwrap();
        if let Some(set) = row["set"].as_array() {
            let index = set[0].as_u64().unwrap() as usize;
            patterns[index].1.lock().unwrap().last_index = set[1].as_i64().unwrap() as isize;
        }
        let catalog: Vec<_> = row["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| descriptions[id.as_u64().unwrap() as usize])
            .collect();
        let found = LanguageDescription::match_filename(&catalog, row["file"].as_str().unwrap());
        assert_eq!(json!(found.map(|d| d.name)), row["match"], "step {step}");
        indexes.push((
            json!(patterns.map(|(_, regexp)| regexp.lock().unwrap().last_index)),
            row["lastIndex"].clone(),
        ));
    }
    for (step, (actual, expected)) in indexes.into_iter().enumerate() {
        assert_eq!(actual, expected, "lastIndex after step {step}");
    }
}
