use codemirror_rs::{
    Assoc, EditorState, Extension, LanguageData,
    commands::CommentTokens,
    language::markdown::{MarkdownConfig, MarkdownParserConfig, markdown_with_parser},
    language_data::{
        CatalogLanguageExt, LANGUAGES, ScriptCompletionSource, deferred_catalog_code_languages,
    },
};
use futures_util::FutureExt as _;
use serde_json::{Value, json};

#[test]
fn catalog_fence_data_follows_the_effective_language() {
    let names = [
        "PHP",
        "HTML",
        "CSS",
        "JavaScript",
        "TypeScript",
        "SQL",
        "PostgreSQL",
    ];
    let markers = Extension::group(names.map(|name| {
        let bundle = LANGUAGES
            .iter()
            .find(|entry| entry.name == name)
            .unwrap()
            .catalog_support_load()
            .unwrap()
            .load()
            .now_or_never()
            .unwrap()
            .unwrap();
        bundle
            .catalog_data_facet()
            .unwrap()
            .of(LanguageData::default().with("fenceProbe", name))
    }));
    let host = markdown_with_parser(
        MarkdownConfig {
            complete_html_tags: false,
            ..Default::default()
        },
        MarkdownParserConfig {
            code_languages: Some(deferred_catalog_code_languages(None)),
            ..Default::default()
        },
    );
    for line in include_str!("fixtures/markdown_catalog_markup_data.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let source = row["source"].as_str().unwrap();
        let state =
            EditorState::with_extensions(source, Extension::group([host.clone(), markers.clone()]))
                .unwrap();
        for probe in row["probes"].as_array().unwrap() {
            let at = probe[0].as_u64().unwrap() as usize;
            for (side, want) in [(Assoc::Before, &probe[1]), (Assoc::After, &probe[2])] {
                let markers = state.language_data_at::<&str>("fenceProbe", at, side);
                let comments: Vec<_> = state
                    .language_data_at::<CommentTokens>("commentTokens", at, side)
                    .into_iter()
                    .map(|tokens| (tokens.line, tokens.block))
                    .collect();
                let completion = state
                    .language_data_at::<ScriptCompletionSource>("autocomplete", at, side)
                    .len();
                assert_eq!(
                    json!([markers, comments, completion]),
                    *want,
                    "{} at byte {at} {side:?}",
                    row["name"]
                );
            }
        }
    }
}
