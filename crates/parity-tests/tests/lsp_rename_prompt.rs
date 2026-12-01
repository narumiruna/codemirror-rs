//! Compare the native rename prompt with the SHA-512-verified browser replay.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Extension, PHRASES, Text, Transaction,
    lsp::{
        DocumentWorkspace, LanguageServerCommand, LspClient, RenamePrompt, RenamePromptAction,
        features::FeatureError, language_server_extensions, rename_symbol,
    },
    view::{
        EditorView,
        panels::{
            DialogContent, DialogFocus, DialogInputKind, DialogOutcome, DialogSubmission,
            PanelEvent, PanelLifecycle, PanelPlacement, get_dialog,
        },
    },
    word_characters,
};
use serde_json::{Value, json};

type View = EditorView<()>;

fn run(view: &mut View, tx: Transaction) {
    view.update(tx, (), |_| (None, ())).unwrap();
}

fn caret(view: &mut View, anchor: usize, head: usize) {
    view.set_selection(EditorSelection::single(anchor, head))
        .unwrap();
}

fn byte(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap()).unwrap()
}

fn open_prompt(view: &mut View, action: RenamePromptAction) -> RenamePrompt {
    let RenamePromptAction::Open {
        prompt,
        transaction,
    } = action
    else {
        panic!("expected an open action");
    };
    run(view, transaction);
    prompt
}

fn submission(name: &str) -> DialogSubmission {
    DialogSubmission {
        form: None,
        fields: vec![("name".into(), name.into())],
    }
}

#[test]
fn rename_prompt_matches_pinned_browser() {
    let trace: Value =
        serde_json::from_str(include_str!("fixtures/lsp_rename_prompt.jsonl")).unwrap();
    let doc = trace["doc"].as_str().unwrap();
    let uri = trace["uri"].as_str().unwrap();
    let prefix = trace["prefix"].as_str().unwrap();
    let class = trace["className"].as_str().unwrap();
    let phrases = serde_json::from_value(trace["phrases"].clone()).unwrap();
    let (first, second) = (byte(&trace["first"]), byte(&trace["second"]));
    let caps = &trace["capabilities"];
    let bindings = language_server_extensions()
        .keymap()
        .into_iter()
        .filter(|binding| binding.run == Some(LanguageServerCommand::RenameSymbol))
        .map(|binding| (binding.key, binding.prevent_default))
        .collect::<Vec<_>>();
    assert_eq!(json!(bindings), trace["bindings"]);
    let state = EditorState::with_extensions(
        doc,
        Extension::group([
            PHRASES.of(Arc::new(phrases)),
            word_characters(|_, _| Some(Arc::from("$"))),
        ]),
    )
    .unwrap();
    let mut view = View::new(state);
    let mut client = LspClient::default();
    caret(&mut view, 0, first);
    let plan = |client: &LspClient, view: &View, caps: &Value| {
        client
            .with_workspace(|workspace| rename_symbol(view.state(), workspace, uri, Some(caps)))
            .unwrap()
    };
    assert_eq!(
        json!(plan(&client, &view, caps).is_some()),
        trace["withoutPlugin"]
    );
    client.attach(&mut view, uri, "text").unwrap();
    client.connected(caps).unwrap();
    client.flush().unwrap();
    assert_eq!(
        json!(plan(&client, &view, &json!({"renameProvider": false})).is_some()),
        trace["withoutCapability"]
    );
    let no_word = byte(&trace["noWord"]);
    caret(&mut view, no_word, no_word);
    assert_eq!(
        json!(plan(&client, &view, caps).is_some()),
        trace["withoutWord"]
    );
    caret(&mut view, 0, first);

    let events = Rc::new(RefCell::new(Vec::new()));
    let queue = events.clone();
    view.add_plugin(PanelLifecycle::new(view.state(), move |event| {
        if matches!(event, PanelEvent::DialogFinished(..)) {
            queue.borrow_mut().push(event);
        }
    }));
    let action = plan(&client, &view, caps);
    assert_eq!(json!(action.is_some()), trace["accepted"]);
    let prompt = open_prompt(&mut view, action.unwrap());
    let original = get_dialog(view.state(), class).unwrap();
    assert_eq!(original.id(), prompt.id());
    let config = original.config();
    let DialogContent::Prompt {
        label,
        input: Some(input),
        submit_label,
    } = &config.content
    else {
        panic!("expected a prompt with an input");
    };
    assert_eq!(input.kind, DialogInputKind::Text);
    assert_eq!(config.focus, DialogFocus::First);
    assert_eq!(
        json!({"value":input.value,"label":label,"submit":submit_label,
        "name":input.name,"top":config.placement == PanelPlacement::Top}),
        trace["opened"]
    );

    caret(&mut view, second, second);
    let action = plan(&client, &view, caps);
    assert_eq!(json!(action.is_some()), trace["refreshed"]);
    let Some(RenamePromptAction::Refresh { id, value }) = action else {
        panic!("expected a refresh of the current prompt");
    };
    assert_eq!(
        json!({"sameDialog":id == original.id(), "value":value,
        "selected":[0, value.encode_utf16().count()]}),
        trace["refresh"]
    );
    run(&mut view, Transaction::default().with_effects([id.close()]));
    let cancelled = events.borrow_mut().pop().unwrap();
    assert_eq!(
        json!(cancelled == PanelEvent::DialogFinished(id, DialogOutcome::Dismissed)),
        trace["cancel"]
    );
    assert!(
        client
            .with_workspace(|workspace| prompt.prepare_request(view.state(), workspace, &cancelled))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        json!({"closed":get_dialog(view.state(), class).is_none(), "wire":client.flush().unwrap()}),
        trace["afterCancel"]
    );

    let action = plan(&client, &view, caps).unwrap();
    let next = open_prompt(&mut view, action);
    assert_ne!(id, next.id());
    caret(&mut view, 0, first);
    run(
        &mut view,
        Transaction::new(ChangeSet::single(Change::new(0..0, prefix)).unwrap()),
    );
    run(
        &mut view,
        Transaction::default().with_effects([next
            .id()
            .submit(submission(trace["newName"].as_str().unwrap()))]),
    );
    let submitted = events.borrow_mut().pop().unwrap();
    let prepare =
        |workspace: &DocumentWorkspace| next.prepare_request(view.state(), workspace, &submitted);
    assert!(matches!(
        client.with_workspace(prepare),
        Err(FeatureError::UnsyncedDocument(_))
    ));
    let wire = client.flush().unwrap();
    let request = client.with_workspace(prepare).unwrap().unwrap();
    let order = wire
        .iter()
        .map(|msg| msg["method"].as_str().unwrap())
        .chain([request.method()])
        .collect::<Vec<_>>();
    assert!(
        client
            .with_workspace(|workspace| request.resolve(workspace, &Value::Null))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        json!({"closed":get_dialog(view.state(), class).is_none(), "order":order,
        "params":request.params(), "draft":view.state().text().as_str()}),
        trace["result"]
    );

    let changed = prefix.len() + first;
    run(
        &mut view,
        Transaction::new(ChangeSet::single(Change::new(changed..changed + 1, "x")).unwrap()),
    );
    // This touches the customized word after `$`, but not the default word `aa`.
    assert!(matches!(
        client.with_workspace(|workspace| request.resolve(workspace, &json!({"changes": {}}))),
        Err(FeatureError::StaleResponse { .. })
    ));
}

#[test]
fn rename_prompt_does_not_prepare_for_a_replaced_attachment_or_other_dialog() {
    let uri = "file:///workspace/rename.txt";
    let doc = "one ++ two";
    let mut workspace = DocumentWorkspace::default();
    workspace.open_file(uri, "text", Text::new(doc)).unwrap();
    let mut view = View::new(EditorState::new(doc));
    let action = rename_symbol(view.state(), &workspace, uri, None)
        .unwrap()
        .unwrap();
    let prompt = open_prompt(&mut view, action);
    let submitted =
        PanelEvent::DialogFinished(prompt.id(), DialogOutcome::Submitted(submission("new")));
    assert!(
        prompt
            .prepare_request(view.state(), &workspace, &submitted)
            .unwrap()
            .is_none(),
        "dialog is still open"
    );
    run(
        &mut view,
        Transaction::default().with_effects([prompt.id().submit(submission("new"))]),
    );
    caret(&mut view, 5, 5);
    assert!(
        prompt
            .prepare_request(view.state(), &workspace, &submitted)
            .unwrap()
            .is_none(),
        "caret no longer on a word"
    );
    caret(&mut view, 8, 8);
    let action = rename_symbol(view.state(), &workspace, uri, None)
        .unwrap()
        .unwrap();
    let next = open_prompt(&mut view, action);
    let newer =
        PanelEvent::DialogFinished(next.id(), DialogOutcome::Submitted(submission("other")));
    assert!(
        prompt
            .prepare_request(view.state(), &workspace, &newer)
            .unwrap()
            .is_none()
    );
    workspace.close_file(uri).unwrap();
    workspace.open_file(uri, "text", Text::new(doc)).unwrap();
    assert!(matches!(
        prompt.prepare_request(view.state(), &workspace, &submitted),
        Err(FeatureError::StaleResponse { .. })
    ));
}
