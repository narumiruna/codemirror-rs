use codemirror_lsp_client::{DocumentWorkspace, LspClient, SyncKind, did_change};
use codemirror_state::{Change, ChangeSet, EditorState, Text, Transaction};
use codemirror_view::view::EditorView;
use serde_json::{Value, json};

const URI: &str = "file:///memory/sync.txt";

fn text_from_lines(lines: &Value) -> Text {
    let lines: Vec<_> = lines
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    Text::from_lines(&lines)
}

fn apply(view: &mut EditorView<()>, changes: ChangeSet) {
    view.update(Transaction::new(changes), (), |_| (None, ()))
        .unwrap();
}

fn did_change_message(events: Value, version: i32) -> Value {
    json!({"jsonrpc": "2.0", "method": "textDocument/didChange", "params": {
        "textDocument": {"uri": URI, "version": version}, "contentChanges": events
    }})
}

#[test]
fn attached_sync_matches_the_pinned_transport_trace() {
    let mut rows = include_str!("fixtures/lsp_sync_text_lines.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = rows.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(header["integrity"], pin["integrity"]);
    assert_eq!(
        header["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(header["uri"], URI);

    let mut view = EditorView::new(EditorState::from_text(text_from_lines(&header["lines"])));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    client.connected(&header["capabilities"]).unwrap();
    assert_eq!(client.flush().unwrap(), [header["didOpen"].clone()]);

    for (version, name) in [(1, "right-to-left"), (2, "at-limit"), (3, "below-limit")] {
        let row = rows.next().unwrap();
        assert_eq!(row["name"], name);
        let changes = row["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| {
                let byte = |key: &str| usize::try_from(edit[key].as_u64().unwrap()).unwrap();
                Change::from_text(byte("from")..byte("to"), text_from_lines(&edit["lines"]))
            })
            .collect();
        apply(&mut view, ChangeSet::new(changes).unwrap());
        assert_eq!(
            client.flush().unwrap(),
            [row["didChange"].clone()],
            "{name}"
        );
        let expected = text_from_lines(&row["syncedLines"]);
        assert_eq!(
            json!(expected.as_str().encode_utf16().count()),
            row["units"],
            "{name}"
        );
        client.with_workspace(|workspace| {
            let file = workspace.file(URI).unwrap();
            assert_eq!(file.version(), version, "{name}");
            assert_eq!(file.synced(), &expected, "{name}");
            assert_eq!(file.draft(), &expected, "{name}");
        });
        assert!(client.flush().unwrap().is_empty(), "{name}");
    }
    assert!(rows.next().is_none());
}

#[test]
fn attached_sync_counts_raw_breaks_in_a_mixed_snapshot() {
    let source = format!("a😀\r\n{}", "x".repeat(1017));
    let mut view = EditorView::new(EditorState::new(&source));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    client.connected(&json!({"textDocumentSync": 2})).unwrap();
    client.flush().unwrap();

    // The inserted CR and LF are both content. The original CRLF is still
    // one stored break, so the result has 1023 logical units, not 1024.
    let insert = Change::from_text(0..0, Text::from_lines(&["\r\n"]));
    apply(&mut view, ChangeSet::single(insert).unwrap());
    assert_eq!(
        client.flush().unwrap(),
        [did_change_message(
            json!([{"text": format!("\r\n{source}")}]),
            1
        )]
    );

    apply(
        &mut view,
        ChangeSet::single(Change::new(2..2, "é")).unwrap(),
    );
    assert_eq!(
        client.flush().unwrap(),
        [did_change_message(json!([incremental(0, 2, 2, "é")]), 2)]
    );
    client.with_workspace(|workspace| {
        let synced = workspace.file(URI).unwrap().synced();
        assert_eq!(synced.as_str(), format!("\r\né{source}"));
        assert_eq!(synced.line(1).unwrap().text, "\r\néa😀");
    });
}

fn incremental(line: u32, start: u32, end: u32, text: &str) -> Value {
    json!({"range": {
        "start": {"line": line, "character": start},
        "end": {"line": line, "character": end}
    }, "text": text})
}

fn assert_raw_paths(before: &Text, edit: Change, events: Value) {
    let changes = ChangeSet::single(edit).unwrap();
    let expected = did_change_message(events, 1);
    let kind = SyncKind::Incremental;
    assert_eq!(
        did_change(URI, 1, before, &changes, kind).unwrap().unwrap(),
        expected
    );

    let mut workspace = DocumentWorkspace::default();
    workspace
        .open_file(URI, "plaintext", before.clone())
        .unwrap();
    workspace.record_change(URI, &changes).unwrap();
    assert_eq!(
        workspace.sync(kind).unwrap(),
        std::slice::from_ref(&expected)
    );

    let mut view = EditorView::new(EditorState::new(before.as_str()));
    let mut client = LspClient::default();
    client.attach(&mut view, URI, "plaintext").unwrap();
    client.connected(&json!({"textDocumentSync": 2})).unwrap();
    client.flush().unwrap();
    apply(&mut view, changes);
    assert_eq!(client.flush().unwrap(), [expected]);
}

#[test]
fn raw_and_unattached_sync_keep_protocol_endings() {
    // Direct and unattached calls ignore the stored boundaries, even for a
    // structured Text with CR before stored LF and literal CR/LF content.
    const MIDDLE: &str = "é\rQ\r\n字😀b";
    for (padding, incremental_sync) in [(1010, false), (1011, true)] {
        let tail = "x".repeat(padding);
        let before = Text::from_lines(&["a😀\r", MIDDLE, &tail]);
        let at = before.as_str().find('b').unwrap();
        let events = if incremental_sync {
            json!([incremental(3, 3, 4, "ñ")])
        } else {
            json!([{"text": format!("a😀\r\n{}ñ\n{tail}", MIDDLE.trim_end_matches('b'))}])
        };
        assert_raw_paths(&before, Change::new(at..at + 1, "ñ"), events);
    }

    let tail = "x".repeat(1024);
    let before = Text::from_lines(&["a😀\r", MIDDLE, &tail]);
    // Byte 6 splits a protocol CRLF, so even a long result needs full text.
    assert_raw_paths(
        &before,
        Change::new(6..6, "!"),
        json!([{"text": format!("a😀\r!\n{MIDDLE}\n{tail}")}]),
    );
}
