use std::ops::Range;

use codemirror_rs::{
    ALLOW_MULTIPLE_SELECTIONS, Change, ChangeSet, EditorSelection, EditorState, Extension, Text,
    Transaction,
    autocomplete::{Snippet, next_snippet_field, snippet_state_extension, start_snippet},
    lsp::{
        DocumentWorkspace, LspError, SyncKind,
        features::{
            CompletionEditMode, CompletionSnippetPlan, CompletionTrigger, FeatureError,
            completion_request,
        },
    },
};
use serde_json::{Value, json};

const REPLAY: &str = include_str!("fixtures/lsp_completion_snippet.jsonl");

fn byte(offset: &Value) -> usize {
    usize::try_from(offset.as_u64().unwrap()).unwrap()
}

fn open(uri: &str, doc: &str) -> DocumentWorkspace {
    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(uri, "plaintext", Text::new(doc))
        .unwrap();
    workspace
}

fn edit(workspace: &mut DocumentWorkspace, uri: &str, range: Range<usize>, text: &str) {
    let changes = ChangeSet::single(Change::new(range, text)).unwrap();
    workspace.record_change(uri, &changes).unwrap();
}

fn assert_snippet_pins(meta: &Value) {
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pins = meta["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 2);
    for (pin, name) in pins
        .iter()
        .zip(["@codemirror/lsp-client", "@codemirror/autocomplete"])
    {
        let expected = manifest["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|pin| pin["name"] == name)
            .unwrap();
        assert_eq!(pin["name"], name);
        assert_eq!(pin["version"], expected["version"]);
        assert_eq!(pin["integrity"], expected["integrity"]);
    }
}

fn assert_expansion(
    editor: &mut EditorState,
    plan: CompletionSnippetPlan,
    indent: &str,
    accepted: &Value,
    name: &str,
) {
    let (mut transaction, session) = Snippet::parse(&plan.template)
        .insert(editor, plan.range, indent)
        .unwrap();
    if let Some(session) = session {
        transaction = transaction.with_effects([start_snippet(session)]);
    }
    editor.update(transaction).unwrap();
    assert_eq!(
        editor.text().as_str(),
        accepted["text"].as_str().unwrap(),
        "{name}"
    );
    let mut selections = Vec::new();
    loop {
        selections.push(
            editor
                .selection()
                .ranges()
                .iter()
                .map(|range| {
                    let range = range.range();
                    [range.start, range.end]
                })
                .collect::<Vec<_>>(),
        );
        let Some(next) = next_snippet_field(editor) else {
            break;
        };
        editor.update(next).unwrap();
    }
    assert_eq!(json!(selections), accepted["selections"], "{name}");
}

#[test]
fn pinned_lsp_snippet_expansion_matches_text_and_tab_order() {
    let mut rows = REPLAY
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = rows.next().unwrap();
    assert_snippet_pins(&meta);
    let uri = meta["uri"].as_str().unwrap();
    let doc = meta["doc"].as_str().unwrap();
    let caret = byte(&meta["caret"]);
    let indent = meta["indent"].as_str().unwrap();
    assert_eq!(rows.clone().count(), 9);
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let workspace = open(uri, doc);
        let request =
            completion_request(&workspace, uri, caret, CompletionTrigger::Invoked).unwrap();
        assert_eq!(request.params(), &row["params"], "{name}");
        let list = request
            .resolve(&workspace, &row["response"])
            .unwrap()
            .unwrap();
        let mode = CompletionEditMode::Insert;
        let accepted = &row["accepted"];
        if accepted.is_null() {
            assert_eq!(list.plan_snippet(&workspace, 0, mode), Ok(None), "{name}");
            assert_eq!(list.plan_reused_snippet(&workspace, 0), Ok(None), "{name}");
            let mut text = Text::new(doc);
            list.plan(&workspace, 0, mode)
                .unwrap()
                .changes
                .apply_to(&mut text)
                .unwrap();
            assert_eq!(text.as_str(), "😀\n  $1!");
            continue;
        }
        let plan = list
            .plan_snippet(&workspace, 0, mode)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .unwrap();
        assert_eq!(
            plan.range,
            byte(&row["range"][0])..byte(&row["range"][1]),
            "{name}"
        );
        assert_eq!(
            list.plan(&workspace, 0, mode),
            Err(FeatureError::Unsupported("completion snippet expansion")),
            "{name}"
        );
        let mut editor = EditorState::with_extensions(
            doc,
            Extension::group([
                snippet_state_extension(),
                ALLOW_MULTIPLE_SELECTIONS.of(true),
            ]),
        )
        .unwrap();
        editor
            .update(Transaction::default().with_selection(EditorSelection::single(caret, caret)))
            .unwrap();
        assert_expansion(&mut editor, plan, indent, accepted, name);
        assert_eq!(workspace.file(uri).unwrap().draft().as_str(), doc, "{name}");
    }
}

#[test]
fn pinned_lsp_snippet_reuses_updated_filter_range_and_tab_stops() {
    let mut rows = include_str!("fixtures/lsp_completion_snippet_reuse.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let meta = rows.next().unwrap();
    assert_snippet_pins(&meta);
    let uri = meta["uri"].as_str().unwrap();
    let doc = meta["doc"].as_str().unwrap();
    let caret = byte(&meta["caret"]);
    assert_eq!(rows.clone().count(), 4);
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let mut workspace = open(uri, doc);
        let request =
            completion_request(&workspace, uri, caret, CompletionTrigger::Invoked).unwrap();
        assert_eq!(request.params(), &row["params"], "{name}");
        let list = request
            .resolve(&workspace, &row["response"])
            .unwrap()
            .unwrap();
        let patch = &row["edit"];
        let from = byte(&patch["from"]);
        let to = byte(&patch["to"]);
        let insert = patch["insert"].as_str().unwrap();
        edit(&mut workspace, uri, from..to, insert);
        assert!(matches!(
            list.plan_snippet(&workspace, 0, CompletionEditMode::Insert),
            Err(FeatureError::StaleResponse { .. })
        ));
        let plan = list.plan_reused_snippet(&workspace, 0);
        let accepted = &row["accepted"];
        if accepted.is_null() {
            assert!(
                matches!(plan, Err(FeatureError::StaleResponse { .. })),
                "{name}"
            );
        } else {
            let plan = plan
                .unwrap_or_else(|error| panic!("{name}: {error}"))
                .unwrap();
            let draft = workspace.file(uri).unwrap().draft().as_str();
            let mut editor =
                EditorState::with_extensions(draft, snippet_state_extension()).unwrap();
            let head = from + insert.len();
            editor
                .update(Transaction::default().with_selection(EditorSelection::single(head, head)))
                .unwrap();
            assert_expansion(&mut editor, plan, "    ", accepted, name);
        }
    }
}

#[test]
fn snippet_plan_maps_untouched_ranges_and_rejects_stale_or_foreign_drafts() {
    let uri = "file:///fixture.txt";
    let doc = "hdr\nabcdef";
    let mut workspace = open(uri, doc);
    let other = open(uri, doc);
    let request = completion_request(&workspace, uri, 7, CompletionTrigger::Invoked).unwrap();
    let range = |end| json!({"start":{"line":1,"character":1},"end":{"line":1,"character":end}});
    let list = request
        .resolve(
            &workspace,
            &json!([{
                "label": "insert",
                "insertTextFormat": 2,
                "textEdit": {"newText": "${1:α}$0", "insert": range(3), "replace": range(5)}
            }]),
        )
        .unwrap()
        .unwrap();
    let insert = CompletionEditMode::Insert;
    let replace = CompletionEditMode::Replace;
    assert_eq!(
        list.plan_snippet(&workspace, 1, insert),
        Err(LspError::InvalidFormat("completion item index").into())
    );
    assert!(matches!(
        list.plan_snippet(&other, 0, insert),
        Err(FeatureError::StaleResponse { .. })
    ));
    edit(&mut workspace, uri, 0..0, "😀");
    workspace.sync(SyncKind::Full).unwrap();
    assert_eq!(
        list.plan_snippet(&workspace, 0, insert)
            .unwrap()
            .unwrap()
            .range,
        9..11
    );
    assert_eq!(
        list.plan_snippet(&workspace, 0, replace)
            .unwrap()
            .unwrap()
            .range,
        9..13
    );
    edit(&mut workspace, uri, 12..12, "!");
    assert_eq!(
        list.plan_snippet(&workspace, 0, insert)
            .unwrap()
            .unwrap()
            .range,
        9..11
    );
    assert!(matches!(
        list.plan_snippet(&workspace, 0, replace),
        Err(FeatureError::StaleResponse { .. })
    ));
    edit(&mut workspace, uri, 10..10, "!");
    assert!(matches!(
        list.plan_snippet(&workspace, 0, insert),
        Err(FeatureError::StaleResponse { .. })
    ));
    workspace.close_file(uri).unwrap();
    workspace
        .open_file(uri, "plaintext", Text::new(doc))
        .unwrap();
    assert!(matches!(
        list.plan_snippet(&workspace, 0, insert),
        Err(FeatureError::StaleResponse { .. })
    ));
}
