use codemirror_rs::{Change, ChangeSet, Text, language::vue::VueDocument};
use serde_json::{Value, json};

fn cases() -> impl Iterator<Item = Value> {
    include_str!("fixtures/vue_expression_fold.jsonl")
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(line).unwrap())
}

fn folds(doc: &VueDocument) -> Value {
    json!(
        (1..=doc.text().line_count())
            .map(|number| {
                let line = doc.text().line(number).unwrap().range;
                doc.foldable(line.start, line.end)
                    .map(|range| [range.start, range.end])
            })
            .collect::<Vec<_>>()
    )
}

#[test]
fn matches_pinned_vue_expression_fold_precedence() {
    for row in cases() {
        let doc = VueDocument::parse(Text::new(row["source"].as_str().unwrap()));
        assert_eq!(folds(&doc), row["before"], "{}", row["name"]);
    }
}

#[test]
fn joining_and_splitting_an_html_opening_tag_changes_vue_fold_precedence() {
    let row = cases().find(|row| row.get("edit").is_some()).unwrap();
    let source = row["source"].as_str().unwrap();
    let doc = VueDocument::parse(Text::new(source));
    let edit = &row["edit"];
    let from = usize::try_from(edit["from"].as_u64().unwrap()).unwrap();
    let to = usize::try_from(edit["to"].as_u64().unwrap()).unwrap();
    let insert = edit["insert"].as_str().unwrap();
    let changes = ChangeSet::single(Change::new(from..to, insert)).unwrap();
    let joined = doc.reparse(&changes).unwrap();
    let mut edited = source.to_owned();
    edited.replace_range(from..to, insert);
    assert_eq!(joined.text().as_str(), edited);
    assert_eq!(folds(&joined), edit["after"], "joined opening tag");
    assert_eq!(
        folds(&VueDocument::parse(Text::new(edited))),
        edit["after"],
        "fresh parse of joined opening tag"
    );

    let reverse =
        ChangeSet::single(Change::new(from..from + insert.len(), &source[from..to])).unwrap();
    let restored = joined.reparse(&reverse).unwrap();
    assert_eq!(restored.text().as_str(), source);
    assert_eq!(folds(&restored), row["before"], "split opening tag");
    assert_eq!(doc.text().as_str(), source);
    assert_eq!(folds(&doc), row["before"], "original snapshot");
}
