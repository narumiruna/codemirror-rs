//! Scan-size cutoffs from SHA-512-verified @codemirror/merge 6.13.0.

use codemirror_merge::{Chunk, DiffChange, DiffConfig, MergeView, MergeViewConfig, Side};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use serde_json::{Value, json};

#[test]
fn myers_size_limit_with_lf() {
    check("myers", "LF");
}

#[test]
fn myers_size_limit_with_crlf() {
    check("myers", "CRLF");
}

#[test]
fn replacement_size_limit_with_lf() {
    check("replacement", "LF");
}

#[test]
fn replacement_size_limit_with_crlf() {
    check("replacement", "CRLF");
}

fn check(gate: &str, ending: &str) {
    let mut checked = 0;
    for line in include_str!("fixtures/merge_chunk_scan_size.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let name = row["name"].as_str().unwrap();
        if !name.starts_with(gate) || name.split_whitespace().last() != Some(ending) {
            continue;
        }
        checked += 1;
        let (a, b) = (text(&row["a"]), text(&row["b"]));
        let config = DiffConfig {
            scan_limit: number(&row["scanLimit"]),
        };
        assert_eq!(
            ranges(config.presentable_diff(a.as_str(), b.as_str()).changes),
            row["raw"],
            "{name}: raw strings still count both CRLF units"
        );
        let mut expected = row["chunks"].clone();
        if name.starts_with("replacement above") {
            // Native precision also records the direct replacement fallback.
            expected[0]["precise"] = json!(false);
        }
        let chunks = Chunk::build_with_config(&a, &b, config);
        assert_eq!(geometry(&chunks), expected, "{name}: build");

        let edit = &row["edit"];
        let changes = ChangeSet::single(Change::new(
            number(&edit[0])..number(&edit[1]),
            edit[2].as_str().unwrap(),
        ))
        .unwrap();
        let desc = changes.desc(a.len()).unwrap();
        assert_eq!(
            geometry(&Chunk::update(&[], &a, &b, Side::B, &desc, config)),
            expected,
            "{name}: update B"
        );
        let mut view = MergeView::new(
            EditorState::new(a.as_str()),
            EditorState::new(a.as_str()),
            MergeViewConfig::default(),
        )
        .unwrap();
        view.reconfigure(MergeViewConfig {
            diff_config: config,
            ..view.config()
        });
        assert!(view.chunks().is_empty(), "{name}: reconfigure");
        view.dispatch(Side::B, Transaction::new(changes)).unwrap();
        assert_eq!(view.state(Side::B).text(), &b, "{name}: editor bytes");
        assert_eq!(
            geometry(view.chunks()),
            expected,
            "{name}: reconfigured edit"
        );
    }
    assert_eq!(checked, 2, "{gate} {ending}: at and above the limit");
}

fn text(value: &Value) -> Text {
    Text::new(value.as_str().unwrap())
}

fn number(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn ranges(changes: impl IntoIterator<Item = DiffChange>) -> Value {
    json!(
        changes
            .into_iter()
            .map(|ch| [ch.a.start, ch.a.end, ch.b.start, ch.b.end])
            .collect::<Vec<_>>()
    )
}

fn geometry(chunks: &[Chunk]) -> Value {
    json!(
        chunks
            .iter()
            .map(|chunk| {
                let (a, b) = (chunk.range(Side::A), chunk.range(Side::B));
                json!({
                    "ranges": [a.start, a.end, b.start, b.end],
                    "changes": ranges(chunk.absolute_changes()),
                    "precise": chunk.precise(),
                })
            })
            .collect::<Vec<_>>()
    )
}
