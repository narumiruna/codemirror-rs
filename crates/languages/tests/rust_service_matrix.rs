use codemirror_languages::{
    language::utf16::{IndentContext, IndentOptions, foldable, get_indentation},
    language_data::rust_language,
};
use codemirror_state::utf16::{EditorSelection, EditorState, TextInput};

#[test]
fn stock_rust_service_rows_follow_the_recovering_tree() {
    let input: Vec<_> = include_str!("fixtures/rust_recovery_matrix.jsonl")
        .lines()
        .collect();
    let mut mismatches = Vec::new();
    for row in include_str!("fixtures/rust_service_matrix.tsv").lines() {
        let (index, hash) = row.split_once('\t').unwrap();
        let (units, _, _, _, _): (Vec<u16>, Option<usize>, usize, u32, u32) =
            serde_json::from_str(input[index.parse::<usize>().unwrap()]).unwrap();
        let state = EditorState::new_with_extensions(
            TextInput::Units(&units),
            EditorSelection::single(0, 0),
            rust_language().timed_viewport_extension_utf16(|| 0),
        )
        .unwrap();
        let mut h = 2166136261u32;
        let mut add =
            |n: Option<usize>| h = (h ^ n.map_or(u32::MAX, |v| v as u32)).wrapping_mul(16777619);
        for at in 0..=units.len() {
            for mode in 0..3 {
                let opts = if mode == 0 {
                    IndentOptions::default()
                } else {
                    IndentOptions {
                        simulate_break: Some(at),
                        simulate_double_break: mode == 2,
                        override_indentation: Some(&|p| (p % 3 == 1).then_some(5)),
                    }
                };
                let cx = IndentContext::new(&state, opts).unwrap();
                add(get_indentation(&cx, at).unwrap());
            }
            let line = state.text().line_at(at).unwrap();
            if line.range.start == at {
                let f = foldable(&state, line.range);
                add(f.as_ref().map(|r| r.start));
                add(f.map(|r| r.end));
            }
        }
        if h != hash.parse::<u32>().unwrap() {
            mismatches.push(format!("{index}:{h}/{hash}"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} differences: {mismatches:?}",
        mismatches.len()
    );
}
