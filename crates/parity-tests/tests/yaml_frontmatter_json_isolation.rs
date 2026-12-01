use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, RangeValue, Text, Transaction,
    language::{
        BidiIsolateOptions,
        lezer::{ISOLATE, Isolation},
        yaml::frontmatter_language::{YamlFrontmatterDocument, YamlFrontmatterLanguage},
    },
    language_data::json_language,
    view::{Viewport, bidi::Direction},
};
use serde_json::{Value, json};

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn check(doc: &YamlFrontmatterDocument, expected: &Value, options: BidiIsolateOptions, name: &str) {
    assert_eq!(doc.text().as_str(), expected["source"]);
    let visible: Vec<[usize; 2]> = serde_json::from_value(expected["visible"].clone()).unwrap();
    let viewport = Viewport::around(doc.text(), visible.into_iter().map(|[a, b]| a..b)).unwrap();
    let marks = doc.bidi_isolate_marks(&viewport, options).unwrap();
    let actual: Vec<_> = marks
        .iter(0)
        .map(|mark| {
            assert_eq!(mark.value.class(), "cm-iso");
            assert!(mark.value.start_side() < 0 && mark.value.end_side() > 0);
            let direction = match mark.value.bidi_direction() {
                None => "auto",
                Some(Direction::Ltr) => "ltr",
                Some(Direction::Rtl) => "rtl",
            };
            json!([mark.from, mark.to, direction])
        })
        .collect();
    assert_eq!(json!(actual), expected["ranges"], "{name}");
}

#[test]
fn yaml_and_json_isolates_follow_the_wrapper_viewport_and_edits() {
    for line in include_str!("fixtures/yaml_frontmatter_json_isolation.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        let mut language = json_language().clone();
        if row["configured"] == true {
            language = language.with_node_props(&[ISOLATE.add(|node| match node.name() {
                "String" => Some(Some(Isolation::Rtl)),
                "PropertyName" => Some(Some(Isolation::Ltr)),
                _ => None,
            })]);
        }
        let wrapper = YamlFrontmatterLanguage::with_json(language);
        let field = wrapper.state_field(Extension::default());
        let policy = if row["explicit"] == true {
            LINE_SEPARATOR.of("\n".into())
        } else {
            Extension::default()
        };
        let mut state = EditorState::with_extensions(
            row["before"]["source"].as_str().unwrap(),
            Extension::group([field.extension(), policy]),
        )
        .unwrap();
        let options = BidiIsolateOptions {
            always_isolate: row["always"] == true,
            text_direction: if row["direction"] == 0 {
                Direction::Ltr
            } else {
                Direction::Rtl
            },
            ..BidiIsolateOptions::default()
        };
        let before = state.context().field(&field).unwrap().unwrap();
        check(
            before.as_ref().as_ref().unwrap(),
            &row["before"],
            options,
            name,
        );
        let edit = &row["edit"];
        let tx = ChangeSet::single(Change::new(
            byte(&edit[0])..byte(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        if row["explicit"] == false {
            let mut direct = wrapper
                .parse(Text::new(row["before"]["source"].as_str().unwrap()))
                .unwrap();
            check(&direct, &row["before"], options, name);
            direct.apply_changes(&tx).unwrap();
            check(&direct, &row["after"], options, name);
        }
        state.update(Transaction::new(tx)).unwrap();
        let after = state.context().field(&field).unwrap().unwrap();
        check(
            after.as_ref().as_ref().unwrap(),
            &row["after"],
            options,
            name,
        );
        check(
            before.as_ref().as_ref().unwrap(),
            &row["before"],
            options,
            name,
        );
    }
}
