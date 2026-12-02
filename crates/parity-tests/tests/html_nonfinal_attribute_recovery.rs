use codemirror_rs::{
    Assoc, Change, ChangeSet, EditorState, Transaction,
    language::{
        fold::foldable_in_state,
        html::{HtmlBase, HtmlEmbeddedDocument, HtmlNode, HtmlOptions},
    },
    language_data::{
        NativeSyntax, ScriptCompletionSource, attached_language_snapshot, html_with_base,
    },
};
use serde_json::{Value, json};

fn observe(state: &EditorState, probe: Option<usize>) -> Value {
    fn visit(node: HtmlNode<'_>, depth: usize, rows: &mut Vec<Value>) {
        let range = node.range();
        rows.push(json!([depth, node.kind().name(), range.start, range.end]));
        for child in node.children() {
            visit(child, depth + 1, rows);
        }
    }
    let snapshot = attached_language_snapshot(state).unwrap();
    let NativeSyntax::Html(doc) = snapshot.syntax() else {
        panic!("expected an attached HTML document")
    };
    assert_eq!(doc.text().as_str(), state.text().as_str());
    let mut rows = Vec::new();
    visit(doc.root(), 0, &mut rows);
    let mounts: Vec<_> = doc
        .mounts()
        .iter()
        .map(|mount| {
            let (root, text) = match mount.document() {
                HtmlEmbeddedDocument::Css(css) => (css.root().kind().name(), css.text()),
                HtmlEmbeddedDocument::Javascript(js) => (js.root().kind().name(), js.text()),
                _ => panic!("unexpected mount {mount:?}"),
            };
            let range = mount.range();
            assert_eq!(state.text().slice(range.clone()), Some(text.as_str()));
            json!([root, range.start, range.end])
        })
        .collect();
    let folds: Vec<_> = (1..=state.text().line_count())
        .map(|number| {
            let line = state.text().line(number).unwrap().range;
            foldable_in_state(state, line.start, line.end).map(|range| [range.start, range.end])
        })
        .collect();
    let completion = probe.and_then(|at| {
        let sources =
            state.language_data_at::<ScriptCompletionSource>("autocomplete", at, Assoc::Before);
        assert_eq!(sources.len(), 1);
        sources[0](state, at, false).map(|result| {
            let options: Vec<_> = result
                .options
                .iter()
                .map(|item| json!([item.label, item.kind, item.insert]))
                .collect();
            json!([result.from, result.to.unwrap_or(at), options])
        })
    });
    json!({"rows": rows, "mounts": mounts, "folds": folds, "completion": completion})
}

#[test]
fn a_stray_attribute_value_prefix_keeps_later_attributes_and_mounts() {
    let mut mismatches = Vec::new();
    for line in include_str!("fixtures/html_nonfinal_attribute_recovery.jsonl").lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let options = HtmlOptions {
            match_closing_tags: row["matchClosingTags"].as_bool().unwrap(),
            self_closing_tags: row["selfClosingTags"].as_bool().unwrap(),
        };
        let insert = row["insert"].as_str().unwrap();
        let label = format!("{} {insert:?} {options:?}", row["name"]);
        let source = row["source"].as_str().unwrap();
        let at: usize = serde_json::from_value(row["at"].clone()).unwrap();
        let probe: Option<usize> = serde_json::from_value(row["probe"].clone()).unwrap();
        let create = |source| {
            let mut base = HtmlBase::default();
            base.options = options;
            EditorState::with_extensions(source, html_with_base(base)).unwrap()
        };
        let mut state = create(source);
        let retained = state.clone();
        assert_eq!(observe(&state, probe), row["before"], "before {label}");

        let edit = |end, insert| {
            Transaction::new(ChangeSet::single(Change::new(at..end, insert)).unwrap())
        };
        state.update(edit(at, insert)).unwrap();
        let mut broken = source.to_owned();
        broken.insert_str(at, insert);
        assert_eq!(state.text().as_str(), broken);
        let broken_probe = probe.map(|pos| pos + insert.len());
        let found = observe(&state, broken_probe);
        assert_eq!(
            found,
            observe(&create(&broken), broken_probe),
            "cold {label}"
        );
        let differences: Vec<_> = ["rows", "mounts", "folds", "completion"]
            .into_iter()
            .filter(|&key| found[key] != row["after"][key])
            .collect();
        if !differences.is_empty() {
            mismatches.push(format!("{label}: {}", differences.join(", ")));
        }

        state.update(edit(at + insert.len(), "")).unwrap();
        assert_eq!(state.text().as_str(), source);
        assert_eq!(observe(&state, probe), row["before"], "repair {label}");
        assert_eq!(observe(&retained, probe), row["before"], "retained {label}");
    }
    assert!(
        mismatches.is_empty(),
        "{} cases differed:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
