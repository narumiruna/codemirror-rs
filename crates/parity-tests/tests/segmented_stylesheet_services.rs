use codemirror_rs::{
    Change, ChangeSet, EditorState, Extension, LINE_SEPARATOR, Transaction,
    language::{
        IndentOptions,
        fold::foldable_in_state,
        get_indentation,
        markdown::{MarkdownCodeLanguages, MarkdownParserConfig, markdown_with_parser},
    },
    language_data::LANGUAGES,
};
use serde_json::Value;

fn cases() -> impl Iterator<Item = (Value, EditorState)> {
    let markdown = markdown_with_parser(
        Default::default(),
        MarkdownParserConfig {
            code_languages: Some(MarkdownCodeLanguages::Catalog(LANGUAGES.into())),
            ..Default::default()
        },
    );
    include_str!("fixtures/segmented_stylesheet_services.jsonl")
        .lines()
        .map(move |row| {
            let row: Value = serde_json::from_str(row).unwrap();
            let source = row["source"].as_str().unwrap();
            let policy = row["separator"]
                .as_str()
                .map_or_else(Extension::default, |value| LINE_SEPARATOR.of(value.into()));
            let state =
                EditorState::with_extensions(source, Extension::group([markdown.clone(), policy]))
                    .unwrap();
            (row, state)
        })
}

fn check_folds(state: &EditorState, row: &Value, shift: usize) {
    for line in row["folds"].as_array().unwrap() {
        let (from, to, expected): (usize, usize, Option<[usize; 2]>) =
            serde_json::from_value(line.clone()).unwrap();
        let expected = expected.map(|[start, end]| [start + shift, end + shift]);
        let fold =
            foldable_in_state(state, from + shift, to + shift).map(|fold| [fold.start, fold.end]);
        assert_eq!(
            fold, expected,
            "{} {} {} line {from}..{to}",
            row["language"], row["mount"], row["separator"]
        );
    }
}

#[test]
fn stylesheet_folds_in_segmented_fences_use_parent_line_ranges() {
    for (row, state) in cases() {
        check_folds(&state, &row, 0);
        assert_eq!(state.text().as_str(), row["source"]);
    }
}

#[test]
fn a_prefix_edit_moves_mapped_stylesheet_services_without_moving_retained_snapshot() {
    for (row, mut state) in cases() {
        let retained = state.clone();
        let at = state.text().as_str().find('説').unwrap();
        let inserted = "λ";
        let edit = ChangeSet::single(Change::new(at..at, inserted)).unwrap();
        state.update(Transaction::new(edit)).unwrap();
        check_folds(&state, &row, inserted.len());
        check_folds(&retained, &row, 0);
        assert_eq!(retained.text().as_str(), row["source"]);
        for probe in row["indents"].as_array().unwrap() {
            let (at, indent, _, _): (usize, Option<usize>, usize, Option<usize>) =
                serde_json::from_value(probe.clone()).unwrap();
            assert_eq!(
                get_indentation(&state, at + inserted.len(), IndentOptions::default(), None)
                    .unwrap(),
                indent
            );
        }
    }
}

#[test]
fn stylesheet_indent_inside_segments_uses_parent_columns_and_overrides() {
    for (row, state) in cases() {
        for probe in row["indents"].as_array().unwrap() {
            let (at, indent, top, overridden): (usize, Option<usize>, usize, Option<usize>) =
                serde_json::from_value(probe.clone()).unwrap();
            let override_indent = |pos| (pos == top).then_some(7);
            let options = IndentOptions {
                override_indentation: Some(&override_indent),
                ..Default::default()
            };
            let label = format!(
                "{} {} {} at {at}",
                row["language"], row["mount"], row["separator"]
            );
            assert_eq!(
                get_indentation(&state, at, IndentOptions::default(), None).unwrap(),
                indent,
                "{label}"
            );
            assert_eq!(
                get_indentation(&state, at, options, None).unwrap(),
                overridden,
                "{label}: override"
            );
        }
        assert_eq!(state.text().as_str(), row["source"]);
    }
}
