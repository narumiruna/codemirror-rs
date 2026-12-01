use codemirror_rs::{Change, ChangeSet, Text, language::html::HtmlDocument};
use serde_json::{Value, json};

fn folds(doc: &HtmlDocument) -> Value {
    let folds: Vec<_> = (1..=doc.text().line_count())
        .map(|number| {
            let line = doc.text().line(number).unwrap().range;
            doc.foldable(line.start, line.end)
                .map(|range| [range.start, range.end])
        })
        .collect();
    json!(folds)
}

#[test]
fn prefers_the_outermost_opening_tag_that_starts_on_the_fold_line() {
    let row: Value = serde_json::from_str(
        include_str!("fixtures/html_fold_open_tag.jsonl")
            .lines()
            .nth(1)
            .unwrap(),
    )
    .unwrap();
    let source = row["source"].as_str().unwrap();
    let edit = &row["edit"];
    let from = usize::try_from(edit["from"].as_u64().unwrap()).unwrap();
    let to = usize::try_from(edit["to"].as_u64().unwrap()).unwrap();
    let insert = edit["insert"].as_str().unwrap();
    let original = HtmlDocument::parse(Text::new(source));
    assert_eq!(folds(&original), row["before"]);

    let change = ChangeSet::single(Change::new(from..to, insert)).unwrap();
    let joined = original.reparse(&change).unwrap();
    let mut edited = source.to_owned();
    edited.replace_range(from..to, insert);
    assert_eq!(joined.text().as_str(), edited);
    assert_eq!(folds(&joined), edit["after"], "join lines");
    assert_eq!(
        folds(&HtmlDocument::parse(Text::new(edited))),
        edit["after"],
        "fresh parse of joined lines"
    );

    let reverse =
        ChangeSet::single(Change::new(from..from + insert.len(), &source[from..to])).unwrap();
    let restored = joined.reparse(&reverse).unwrap();
    assert_eq!(restored.text().as_str(), source);
    assert_eq!(folds(&restored), row["before"], "restore line break");
    assert_eq!(original.text().as_str(), source);
    assert_eq!(folds(&original), row["before"], "original snapshot");
}
