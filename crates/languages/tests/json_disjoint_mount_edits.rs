use codemirror_languages::language::markdown::{
    MarkdownConfig, MarkdownJsonFence, MarkdownUnitSyntax, markdown_syntax_utf16,
    markdown_utf16_with_json_fence,
};
use codemirror_languages::language_data::json_language;
use codemirror_state::utf16::{Change, ChangeSet, EditorSelection, EditorState, Text, TextInput};
use serde_json::{Value, json};

fn mounts(syntax: &MarkdownUnitSyntax, old: Option<&MarkdownUnitSyntax>) -> Value {
    let mut found = Vec::new();
    for mount in syntax.json_overlays() {
        let mut rows = Vec::new();
        let mut todo = vec![(0, mount.root_in_source())];
        while let Some((d, n)) = todo.pop() {
            let r = n.range();
            rows.push([d, usize::from(n.term()), r.start, r.end]);
            todo.extend(n.children().rev().map(|child| (d + 1, child)));
        }
        let ranges: Vec<_> = mount
            .included_ranges()
            .iter()
            .map(|r| [r.start, r.end])
            .collect();
        let shared = old.is_some_and(|old| {
            old.json_overlays()
                .iter()
                .any(|m| std::ptr::eq(m.tree(), mount.tree()))
        });
        found.push(json!({"ranges":ranges,"rows":rows,"shared":shared}));
    }
    json!(found)
}

#[test]
fn markdown_edit_maps_complete_json_mounts_and_reparses_a_changed_segment() {
    let pin: Value =
        serde_json::from_str(include_str!("fixtures/json_disjoint_mount_edits.json")).unwrap();
    let mut state = EditorState::new_with_extensions(
        TextInput::Units(
            &pin["doc"]
                .as_str()
                .unwrap()
                .encode_utf16()
                .collect::<Vec<_>>(),
        ),
        EditorSelection::single(0, 0),
        markdown_utf16_with_json_fence(
            MarkdownConfig::default(),
            MarkdownJsonFence::new("json", json_language().clone()),
        ),
    )
    .unwrap();
    let first = markdown_syntax_utf16(&state).unwrap().unwrap();
    let mut prev = first.clone();
    assert_eq!(mounts(&first, None), pin["initial"]);
    for (edit, expected) in pin["edits"]
        .as_array()
        .unwrap()
        .iter()
        .zip(pin["steps"].as_array().unwrap())
    {
        let (a, b, insert): (usize, usize, String) = serde_json::from_value(edit.clone()).unwrap();
        let change = ChangeSet::of(
            state.text().len(),
            [Change::new(
                a..b,
                Text::from_units(&insert.encode_utf16().collect::<Vec<_>>()).unwrap(),
            )],
        )
        .unwrap();
        state = state.update(&change, None).unwrap().state;
        let next = markdown_syntax_utf16(&state).unwrap().unwrap();
        assert_eq!(&mounts(&next, Some(&prev)), expected);
        prev = next;
    }
    assert_eq!(mounts(&first, None), pin["initial"]);
}
