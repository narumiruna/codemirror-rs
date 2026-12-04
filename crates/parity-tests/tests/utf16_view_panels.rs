use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    Precedence,
    utf16::{
        Change, ChangeSet, Compartment, EditorSelection, EditorState, Extension, Text, TextInput,
        TransactionChanges, TransactionSpec,
        view::{
            EditorView, ViewUpdate,
            panels::{Panel, PanelFactory, PanelPlacement, SHOW_PANEL, get_panel, panel_groups},
        },
    },
};
use serde_json::{Value, json};

struct Recorded {
    name: &'static str,
    serial: usize,
    events: Arc<Mutex<Vec<String>>>,
}

impl Recorded {
    fn record(&self, action: &str) {
        self.events
            .lock()
            .unwrap()
            .push(format!("{action}:{}", self.name));
    }
}

impl Panel for Recorded {
    fn mount(&mut self) {
        self.record("mount");
    }
    fn update(&mut self, update: &ViewUpdate) {
        self.events.lock().unwrap().push(format!(
            "update:{}:{}",
            self.name,
            update.state().text().len()
        ));
    }
    fn destroy(&mut self) {
        self.record("destroy");
    }
}

#[test]
fn panels_match_pinned_order_lifecycle_and_identity() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let serial = Arc::new(AtomicUsize::new(0));
    let make = |name, placement| {
        let events = events.clone();
        let serial = serial.clone();
        PanelFactory::new(placement, move |_| {
            let panel = Recorded {
                name,
                serial: serial.fetch_add(1, Ordering::Relaxed),
                events: events.clone(),
            };
            panel.record("create");
            panel
        })
    };
    let [a, b, c, d] = [
        make("a", PanelPlacement::Top),
        make("b", PanelPlacement::Bottom),
        make("c", PanelPlacement::Top),
        make("d", PanelPlacement::Bottom),
    ];
    let names = [(&a, "a"), (&b, "b"), (&c, "c"), (&d, "d")];
    let name_of = |id| {
        names
            .iter()
            .find_map(|(factory, name)| (factory.id() == id).then_some(*name))
            .unwrap()
    };
    let add = |factory: &PanelFactory| SHOW_PANEL.of(Some(factory.clone()));
    let slot = Compartment::new();
    let doc = Text::from_lines(&[&[0xd83d, 0xde00], &[0xd800]]).unwrap();
    let state = EditorState::new_with_extensions(
        TextInput::Text(&doc),
        EditorSelection::single(0, 0),
        slot.of(Extension::group([
            add(&a),
            add(&b).with_precedence(Precedence::High),
            add(&c),
            SHOW_PANEL.of(None),
        ])),
    )
    .unwrap();
    let mut view = EditorView::new(state);
    let first = get_panel::<Recorded>(&view, &a).unwrap().serial;
    for line in include_str!("fixtures/utf16_view_panels.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let name = expected["name"].as_str().unwrap();
        if name == "destroy" {
            drop(view);
            assert_eq!(
                json!({"name": name, "events": std::mem::take(&mut *events.lock().unwrap()),
                "top": [], "bottom": [], "a": null}),
                expected
            );
            return;
        }
        let reconfigure = match name {
            "initial" => None,
            "edit" => {
                let insert = Text::from_lines(&[&[120]]).unwrap();
                let changes = ChangeSet::of(doc.len(), [Change::new(1..1, insert)]).unwrap();
                view.dispatch(&[TransactionSpec {
                    changes: Some(TransactionChanges::Prepared(&changes)),
                    ..Default::default()
                }])
                .unwrap();
                None
            }
            "reconfigure" => Some(Extension::group([add(&a), add(&c), add(&d)])),
            "clear" => Some(Extension::default()),
            "restore" => Some(Extension::group([add(&b), add(&a)])),
            _ => panic!("unknown step {name}"),
        };
        if let Some(extension) = reconfigure {
            view.dispatch(&[TransactionSpec {
                effects: &[slot.reconfigure(extension)],
                ..Default::default()
            }])
            .unwrap();
        }
        let groups = panel_groups(&view);
        let instance = get_panel::<Recorded>(&view, &a).map(|panel| {
            if panel.serial == first {
                "retained"
            } else {
                "new"
            }
        });
        assert_eq!(
            json!({"name": name, "events": std::mem::take(&mut *events.lock().unwrap()),
            "top": groups.top.into_iter().map(name_of).collect::<Vec<_>>(),
            "bottom": groups.bottom.into_iter().map(name_of).collect::<Vec<_>>(), "a": instance}),
            expected
        );
    }
    panic!("fixture did not destroy the view");
}
