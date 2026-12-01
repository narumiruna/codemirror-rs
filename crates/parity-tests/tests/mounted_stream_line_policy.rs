use codemirror_rs::{
    Change, ChangeSet, Compartment, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        HighlightSpan,
        markdown::{
            MarkdownCodeLanguages, MarkdownParserConfig, markdown_snapshot, markdown_with_parser,
        },
        yaml::frontmatter_language::YamlFrontmatterLanguage,
    },
    language_data::{LANGUAGES, NativeLanguage},
    legacy_modes::LegacyMode,
};
use serde_json::{Value, json};

fn replay(wrapper: &str) {
    let cases: Vec<Value> = include_str!("fixtures/mounted_stream_line_policy.jsonl")
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .filter(|row: &Value| row["wrapper"] == wrapper)
        .collect();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let separator = case["separator"].as_str();
        let policy = |value: Option<&str>| {
            value.map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()))
        };
        let initial = case["initial"].as_str().unwrap();
        let mode = match name {
            "diff" => LegacyMode::Diff,
            "C#" => LegacyMode::CSharp,
            _ => unreachable!(),
        };
        let yaml = (wrapper == "frontmatter").then(|| {
            YamlFrontmatterLanguage::new(NativeLanguage::Legacy(mode))
                .state_field(Extension::default())
        });
        let extension = if let Some(field) = &yaml {
            field.extension()
        } else {
            markdown_with_parser(
                Default::default(),
                MarkdownParserConfig {
                    code_languages: Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
                    ..Default::default()
                },
            )
        };
        let compartment = Compartment::new();
        let mut state = EditorState::with_extensions(
            initial,
            Extension::group([extension, compartment.of(policy(separator))]),
        )
        .unwrap();
        let start = serde_json::from_value(case["start"].clone()).unwrap();
        let end: usize = serde_json::from_value(case["end"].clone()).unwrap();
        let watched: Vec<String> = serde_json::from_value(case["watched"].clone()).unwrap();
        let observe = |state: &EditorState, end| {
            let paint = |spans: &mut dyn Iterator<Item = HighlightSpan<'_>>| {
                json!(
                    spans
                        .filter_map(|span| {
                            let tag = watched.iter().find(|tag| {
                                span.tags
                                    .iter()
                                    .any(|candidate| candidate.name() == tag.as_str())
                            })?;
                            Some(json!([span.range.start, span.range.end, tag]))
                        })
                        .collect::<Vec<_>>()
                )
            };
            if let Some(field) = &yaml {
                let snapshot = state.context().field(field).unwrap().unwrap();
                let doc = snapshot.as_ref().as_ref().unwrap();
                assert_eq!(doc.body_range(), start..end);
                paint(&mut doc.highlights(start..end).unwrap())
            } else {
                let doc = markdown_snapshot(state).unwrap();
                assert_eq!(doc.text(), state.text());
                paint(&mut doc.highlights(start..end).unwrap().into_iter())
            }
        };
        let retained = state.clone();
        let label = format!("{wrapper}, {name}, {separator:?}");
        assert_eq!(observe(&state, end), case["before"], "{label}: initial");
        let (at, insert): (usize, String) = serde_json::from_value(case["edit"].clone()).unwrap();
        state
            .update(Transaction::new(
                ChangeSet::single(Change::new(at..at, &insert)).unwrap(),
            ))
            .unwrap();
        assert_eq!(
            observe(&state, end + insert.len()),
            case["after"],
            "{label}: edit"
        );
        assert_eq!(observe(&retained, end), case["before"], "{label}: retained");

        state = retained.clone();
        let changed = if separator.is_none() {
            Some("||")
        } else {
            None
        };
        let expected = cases
            .iter()
            .find(|row| row["separator"].as_str() == changed && row["name"] == name)
            .unwrap();
        state
            .update(Transaction::default().with_effects([compartment.reconfigure(policy(changed))]))
            .unwrap();
        assert_eq!(state.text(), retained.text());
        assert_eq!(
            observe(&state, end),
            expected["before"],
            "{label}: reconfigured"
        );
    }
}

#[test]
fn contiguous_stream_fences_parse_using_the_markdown_hosts_lines() {
    replay("markdown");
}

#[test]
fn stream_frontmatter_bodies_parse_using_the_hosts_lines() {
    replay("frontmatter");
}
