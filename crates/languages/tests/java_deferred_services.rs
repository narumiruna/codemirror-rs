use codemirror_languages::{
    language::{
        java::JavaTop,
        markdown::{
            MarkdownUnitCodeChoice, MarkdownUnitCodeLoad, MarkdownUnitCodeParser,
            markdown_data_facet_utf16, markdown_utf16_with_deferred_code_languages,
            prepare_markdown_code_refresh_utf16,
        },
        utf16::{IndentContext, IndentOptions, foldable, get_indentation},
    },
    language_data::{LanguageDescription, LoadInvocation, LoadSource, java_language},
};
use codemirror_state::{
    Assoc, LanguageData,
    utf16::{ChangeSpec, EditorSelection, EditorState, Extension, TextInput},
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};
use std::sync::Arc;
fn sample(s: &EditorState) -> Value {
    let regions = java_language()
        .find_regions_utf16(s)
        .unwrap()
        .iter()
        .map(|r| [r.start, r.end])
        .collect::<Vec<_>>();
    let mut data = String::new();
    for at in 0..=s.text().len() {
        for side in [Assoc::Before, Assoc::After] {
            data.extend(s.language_data_at::<char>("role", at, side).unwrap());
        }
    }
    let mut folds = vec![];
    let mut indent = vec![];
    let ctx = IndentContext::new(s, IndentOptions::default()).unwrap();
    for i in 1..=s.text().line_count() {
        let line = s.text().line(i).unwrap().range;
        indent.push(get_indentation(&ctx, line.start).unwrap());
        folds.push(foldable(s, line).map(|r| [r.start, r.end]));
    }
    json!({"regions":regions,"data":data,"folds":folds,"indent":indent})
}
#[test]
fn deferred_java_activates_only_on_publication_and_not_in_quote_gaps() {
    let row: Value =
        serde_json::from_str(include_str!("fixtures/java_deferred_services.jsonl")).unwrap();
    let doc = row["doc"]
        .as_str()
        .unwrap()
        .encode_utf16()
        .collect::<Vec<_>>();
    let java = java_language().configure(Some(JavaTop::ClassContent), None, None);
    let desc = &LanguageDescription {
        name: "Java",
        aliases: &[],
        extensions: &["java"],
        filename: None,
        source: LoadSource {
            module: "@codemirror/lang-java",
            export: "java",
            invocation: LoadInvocation::Call,
        },
    };
    let load = Arc::new(MarkdownUnitCodeLoad::new(desc, move |_| {
        std::future::ready(Ok(MarkdownUnitCodeParser::Java(java.clone())))
    }));
    let parser = load.clone();
    let ext = markdown_utf16_with_deferred_code_languages(
        Default::default(),
        Arc::new(move |_| Some(MarkdownUnitCodeChoice::Load(parser.clone()))),
        None,
    );
    let state = EditorState::new_with_extensions(
        TextInput::Units(&doc),
        EditorSelection::single(0, 0),
        Extension::group([
            ext,
            markdown_data_facet_utf16().of_utf16(LanguageData::default().with("role", 'M')),
            java_language().utf16_data(LanguageData::default().with("role", 'J')),
        ]),
    )
    .unwrap();
    assert_eq!(sample(&state), row["before"]);
    let heading = "heading".encode_utf16().collect::<Vec<_>>();
    let pending = state
        .update_specs(
            &[ChangeSpec {
                range: 0..5,
                insert: TextInput::Units(&heading),
            }],
            None,
        )
        .unwrap()
        .state;
    assert_eq!(sample(&pending), row["pending"]);
    load.pending_load()
        .unwrap()
        .now_or_never()
        .unwrap()
        .unwrap();
    assert_eq!(sample(&pending), row["pending"]);
    let loaded = prepare_markdown_code_refresh_utf16(&pending)
        .unwrap()
        .unwrap()
        .apply()
        .unwrap()
        .state;
    assert_eq!(sample(&loaded), row["loaded"]);
    assert_eq!(sample(&state), row["before"]);
}
