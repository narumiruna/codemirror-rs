//! Pinned browser wire replay for the push-diagnostics debounce. The host
//! clock and all client messages are in memory.

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use codemirror_rs::{
    Change, ChangeSet, EditorSelection, EditorState, Transaction,
    lsp::{DiagnosticsSyncTimer, LspClient},
    view::{EditorView, PluginId},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Clock {
    now: u64,
    scheduled: Vec<u64>,
    pending: VecDeque<PendingTimer>,
}

struct PendingTimer {
    due: u64,
    timer: DiagnosticsSyncTimer,
}

impl Clock {
    fn fire_due(&mut self) -> u64 {
        let mut count = 0;
        while self
            .pending
            .front()
            .is_some_and(|timer| timer.due <= self.now)
        {
            if self.pending.pop_front().unwrap().timer.fire() {
                count += 1;
            }
        }
        count
    }
}

fn attach(
    client: &mut LspClient,
    view: &mut EditorView<()>,
    uri: &str,
    clock: Rc<RefCell<Clock>>,
) -> PluginId {
    client
        .attach_with_diagnostics_sync(view, uri, "rust", move |timer| {
            let mut clock = clock.borrow_mut();
            let delay = u64::try_from(timer.delay().as_millis()).unwrap();
            let due = clock.now + delay;
            clock.scheduled.push(delay);
            clock.pending.push_back(PendingTimer { due, timer });
        })
        .unwrap()
}

fn index(value: &Value) -> usize {
    value.as_u64().unwrap().try_into().unwrap()
}

#[test]
fn matches_browser_diagnostics_sync_timer_lifecycle() {
    let mut fixture = include_str!("fixtures/lsp_diagnostics_sync.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let metadata = fixture.next().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../docs/codemirror-upstream.json")).unwrap();
    let pin = manifest["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "@codemirror/lsp-client")
        .unwrap();
    assert_eq!(
        metadata["package"],
        format!(
            "@codemirror/lsp-client@{}",
            pin["version"].as_str().unwrap()
        )
    );
    assert_eq!(metadata["integrity"], pin["integrity"]);

    let mut client = LspClient::default();
    client.connected(&metadata["capabilities"]).unwrap();
    let clock = Rc::new(RefCell::new(Clock::default()));
    let (mut views, attachments): (Vec<_>, Vec<_>) = metadata["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let mut view = EditorView::new(EditorState::new(item[1].as_str().unwrap()));
            let attachment = attach(
                &mut client,
                &mut view,
                item[0].as_str().unwrap(),
                clock.clone(),
            );
            (Some(view), attachment)
        })
        .unzip();
    let mut syncs = 0;
    for step in fixture {
        let name = step["name"].as_str().unwrap();
        clock.borrow_mut().now = step["time"].as_u64().unwrap();
        if let Some(edit) = step["edit"].as_array() {
            let changes = ChangeSet::single(Change::new(0..0, edit[1].as_str().unwrap())).unwrap();
            views[index(&edit[0])]
                .as_mut()
                .unwrap()
                .update(Transaction::new(changes), (), |_| (None, ()))
                .unwrap();
        }
        if step["select"].is_u64() {
            views[index(&step["select"])]
                .as_mut()
                .unwrap()
                .set_selection(EditorSelection::single(1, 1))
                .unwrap();
        }
        if step["detach"].is_u64() {
            let i = index(&step["detach"]);
            assert!(views[i].as_mut().unwrap().remove_plugin(attachments[i]));
        }
        if step["drop"].is_u64() {
            drop(views[index(&step["drop"])].take().unwrap());
        }

        let mut messages = Vec::new();
        if step["manualSync"] == true {
            syncs += 1;
            messages.extend(client.flush().unwrap());
        }
        for _ in 0..clock.borrow_mut().fire_due() {
            syncs += 1;
            messages.extend(client.flush().unwrap());
        }
        if matches!(name, "open-two" | "detach" | "drop") {
            messages.extend(client.flush().unwrap());
        }
        assert_eq!(
            json!(std::mem::take(&mut clock.borrow_mut().scheduled)),
            step["scheduled"],
            "{name}"
        );
        assert_eq!(json!(syncs), step["syncs"], "{name}");
        assert_eq!(json!(messages), step["messages"], "{name}");
    }
}
