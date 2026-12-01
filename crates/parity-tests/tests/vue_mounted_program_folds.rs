use codemirror_rs::{
    Change, ChangeSet, Text,
    language::{
        html::{HtmlNestedLanguage, HtmlNestedParser, HtmlOptions},
        json::JsonDocument,
        vue::VueDocument,
    },
};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/vue_mounted_program_folds.jsonl")
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(line).unwrap())
}

fn folds(doc: &VueDocument) -> Value {
    json!(
        (1..=doc.text().line_count())
            .map(|number| {
                let line = doc.text().line(number).unwrap().range;
                doc.foldable(line.start, line.end).map(|range| {
                    assert!(doc.text().is_valid_range(range.clone()));
                    assert!((line.start..=line.end).contains(&range.start));
                    assert!(line.end < range.end);
                    [range.start, range.end]
                })
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn matches_pinned_vue_mounted_program_fold_precedence() {
    let parser = HtmlNestedParser {
        name: "json",
        parse: &|text| Box::new(JsonDocument::parse(text)),
    };
    let routes = [
        HtmlNestedLanguage {
            tag: "script",
            attrs: Some(&|attrs| attrs.get("type") == Some(&"application/json")),
            parser,
        },
        HtmlNestedLanguage {
            tag: "data",
            attrs: Some(&|attrs| attrs.get("lang") == Some(&"json")),
            parser,
        },
    ];
    let mut failures = Vec::new();
    for row in cases() {
        let text = Text::new(row["source"].as_str().unwrap());
        let doc = if row["configured"] == true {
            VueDocument::parse_with_nested_languages(text, HtmlOptions::default(), &routes)
        } else {
            VueDocument::parse(text)
        };
        let actual = folds(&doc);
        let expected = &row["before"];
        if actual != *expected {
            failures.push(format!("{}: {actual}, expected {expected}", row["name"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn joining_and_splitting_a_script_opener_changes_mounted_fold_precedence() {
    let row = cases().find(|row| row.get("edit").is_some()).unwrap();
    let text = Text::new(row["source"].as_str().unwrap());
    let doc = VueDocument::parse(text.clone());
    let edit = &row["edit"];
    let from = usize::try_from(edit["from"].as_u64().unwrap()).unwrap();
    let to = usize::try_from(edit["to"].as_u64().unwrap()).unwrap();
    let insert = edit["insert"].as_str().unwrap();
    let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
    let joined = doc.reparse(&changes).unwrap();
    let updated = text.replace(from..to, insert).unwrap();
    assert_eq!(joined.text(), &updated);
    assert_eq!(folds(&joined), edit["after"], "joined opener");
    assert_eq!(
        folds(&VueDocument::parse(updated)),
        edit["after"],
        "fresh parse"
    );

    let removed = text.slice(from..to).unwrap();
    let reverse = ChangeSet::single(Change::new(from..from + insert.len(), removed)).unwrap();
    let restored = joined.reparse(&reverse).unwrap();
    assert_eq!(restored.text(), &text);
    assert_eq!(folds(&restored), row["before"], "restored opener");
    assert_eq!(folds(&doc), row["before"], "original snapshot");
}
