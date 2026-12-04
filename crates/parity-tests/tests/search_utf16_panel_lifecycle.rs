use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use codemirror_rs::{
    ConfigurationError, EditError, Precedence,
    utf16::{
        CandidateFilterResult, Compartment, EditorSelection, EditorState, Extension, StateConfig,
        StateEffect, TextInput, TransactionPlan, TransactionSpec,
        search::{
            SearchConfig, SearchOptions, SearchPanelInput, SearchQuery, StockSearchPanel,
            close_search_panel, extension, get_search_panel, get_search_query, open_search_panel,
            search_panel_factory, search_panel_id, search_panel_open, search_panel_placement,
            set_search_query,
        },
        view::{
            EditorView, ViewUpdate,
            panels::{Panel, PanelFactory, PanelPlacement, panel_groups},
        },
    },
};
use serde_json::{Value, json};

#[derive(Default)]
struct Trace {
    events: Mutex<Vec<Value>>,
    serial: AtomicUsize,
}

impl Trace {
    fn factory(self: &Arc<Self>, name: &'static str, side: PanelPlacement) -> PanelFactory {
        let trace = self.clone();
        PanelFactory::new(side, move |state| {
            assert!(search_panel_open(state));
            let serial = trace.serial.fetch_add(1, Ordering::Relaxed) + 1;
            let id = format!("{name}{serial}");
            trace.push(json!(["create", id, query_string(state)]));
            RecordedPanel {
                id,
                trace: trace.clone(),
            }
        })
    }

    fn push(&self, event: Value) {
        self.events.lock().unwrap().push(event);
    }

    fn take(&self) -> Value {
        json!(std::mem::take(&mut *self.events.lock().unwrap()))
    }
}

struct RecordedPanel {
    id: String,
    trace: Arc<Trace>,
}

impl Panel for RecordedPanel {
    fn mount(&mut self) {
        self.trace.push(json!(["mount", self.id]));
    }

    fn update(&mut self, update: &ViewUpdate) {
        self.trace
            .push(json!(["update", self.id, query_string(update.state())]));
    }

    fn destroy(&mut self) {
        self.trace.push(json!(["destroy", self.id]));
    }
}

fn query_string(state: &EditorState) -> String {
    String::from_utf16(get_search_query(state).search()).unwrap()
}

fn state(
    doc: &[u16],
    selection: EditorSelection,
    extensions: Extension,
) -> Result<EditorState, EditError> {
    EditorState::new_with_extensions(TextInput::Units(doc), selection, extensions)
}

fn open(view: &mut EditorView) {
    let plan = open_search_panel(view.state(), SearchPanelInput::Missing).unwrap();
    apply(view, plan);
}

fn close(view: &mut EditorView) {
    let plan = close_search_panel(view.state()).unwrap();
    apply(view, plan);
}

fn apply(view: &mut EditorView, plan: Option<TransactionPlan>) {
    if let Some(plan) = plan {
        view.dispatch(&[plan.as_spec()]).unwrap();
    }
}

fn dispatch(view: &mut EditorView, effect: StateEffect) -> Result<ViewUpdate, EditError> {
    view.dispatch(&[TransactionSpec {
        effects: &[effect],
        ..Default::default()
    }])
}

fn placement(view: &EditorView) -> Option<&'static str> {
    let groups = panel_groups(view);
    let id = search_panel_id();
    match (groups.top.contains(&id), groups.bottom.contains(&id)) {
        (true, false) => Some("top"),
        (false, true) => Some("bottom"),
        (false, false) => None,
        (true, true) => panic!("Search occurs in both groups"),
    }
}

fn rows(fixture: &str) -> impl Iterator<Item = Value> + '_ {
    fixture
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

const FACTORY: &str = include_str!("fixtures/search_panel_factory.jsonl");

#[test]
fn custom_factory_matches_pinned_lifecycle() {
    let trace = Arc::new(Trace::default());
    let a = trace.factory("a", PanelPlacement::Bottom);
    let b = trace.factory("b", PanelPlacement::Top);
    let slot = Compartment::new();
    let config = |factory: &PanelFactory, side| {
        Extension::group([
            search_panel_factory(factory.clone()),
            search_panel_placement(side),
        ])
    };
    let state = state(
        &"cat dog cat".encode_utf16().collect::<Vec<_>>(),
        EditorSelection::single(0, 0),
        Extension::group([
            extension(SearchConfig::default()),
            slot.of(config(&a, PanelPlacement::Bottom)),
        ]),
    )
    .unwrap();
    let mut view = Some(EditorView::new(state));
    for row in rows(FACTORY).filter(|row| row["step"] != "factory_config") {
        let step = row["step"].as_str().unwrap();
        if step == "destroy_view" {
            drop(view.take().unwrap());
        } else {
            let view = view.as_mut().unwrap();
            let configure = |factory, side| slot.reconfigure(config(factory, side));
            match step {
                "before" => {}
                "open_a" | "open_again" | "reopen_b" => open(view),
                "equivalent_a" => {
                    dispatch(view, configure(&a, PanelPlacement::Bottom)).unwrap();
                }
                "change_top" => {
                    dispatch(view, configure(&a, PanelPlacement::Top)).unwrap();
                }
                "change_factory" => {
                    dispatch(view, configure(&b, PanelPlacement::Top)).unwrap();
                }
                "set_query" => {
                    let query = SearchQuery::from_input(&[100, 111, 103], SearchOptions::default());
                    dispatch(view, set_search_query(query)).unwrap();
                }
                "close" => close(view),
                _ => panic!("unknown step {step}"),
            }
            assert_eq!(json!(placement(view)), row["placement"], "{step}");
            let expected = match step {
                "before" | "close" => None,
                "reopen_b" => Some("b2"),
                _ => Some("a1"),
            };
            assert_eq!(
                get_search_panel::<RecordedPanel>(view).map(|panel| panel.id.as_str()),
                expected,
                "{step}"
            );
            assert!(get_search_panel::<StockSearchPanel>(view).is_none());
        }
        assert_eq!(trace.take(), row["events"], "{step}");
    }
    assert!(view.is_none());
}

#[test]
fn lazy_stock_registration_matches_pinned_panel_regrouping() {
    let slot = Compartment::new();
    let text = "猫 kitten\n猫";
    let doc: Vec<_> = text.encode_utf16().collect();
    let mut view = EditorView::new(
        state(
            &doc,
            EditorSelection::single(0, 1),
            slot.of(Extension::default()),
        )
        .unwrap(),
    );
    for row in rows(include_str!("fixtures/search_panel_registration.jsonl")) {
        let step = row["step"].as_str().unwrap();
        match step {
            "before" => {}
            "open_default" | "open_top" | "reopen_bottom" => open(&mut view),
            "close_bottom" | "close_top" => close(&mut view),
            "configure_top_while_open" | "configure_bottom_while_open" => {
                let side = if step == "configure_top_while_open" {
                    PanelPlacement::Top
                } else {
                    PanelPlacement::Bottom
                };
                dispatch(&mut view, slot.reconfigure(search_panel_placement(side))).unwrap();
                // A new view has no retained instance and uses the accepted config.
                let fresh = EditorView::new(view.state().clone());
                assert_eq!(json!(placement(&fresh)), row["placement"], "fresh {step}");
            }
            _ => panic!("unknown step {step}"),
        }
        let state = view.state();
        assert_eq!(json!(search_panel_open(state)), row["open"], "{step}");
        assert_eq!(
            get_search_panel::<StockSearchPanel>(&view).is_some(),
            search_panel_open(state)
        );
        assert_eq!(json!(query_string(state)), row["query"], "{step}");
        assert_eq!(
            state.text().to_units(),
            row["doc"]
                .as_str()
                .unwrap()
                .encode_utf16()
                .collect::<Vec<_>>()
        );
        assert_eq!(state.selection().main().head(), 1);
        assert_eq!(json!(placement(&view)), row["renderedPlacement"], "{step}");
        assert!(!view.focused());
    }
}

#[test]
fn conflicts_do_not_disturb_live_panels_and_removing_search_destroys_them() {
    let expected = rows(FACTORY)
        .find(|row| row["step"] == "factory_config")
        .unwrap();
    let trace = Arc::new(Trace::default());
    let a = trace.factory("a", PanelPlacement::Bottom);
    let a1 = search_panel_factory(a.clone());
    let a2 = search_panel_factory(a);
    let b = search_panel_factory(trace.factory("b", PanelPlacement::Top));
    let top = search_panel_placement(PanelPlacement::Top);
    let bottom = search_panel_placement(PanelPlacement::Bottom);
    let duplicate = Extension::group([a1.clone(), a2.with_precedence(Precedence::High)]);
    let conflict = Extension::group([a1, b.with_precedence(Precedence::High)]);
    let side_conflict = Extension::group([bottom, top.with_precedence(Precedence::High)]);
    let initial = |ext| state(&[], EditorSelection::single(0, 0), ext);
    let rejection = EditError::Configuration(ConfigurationError::InvalidFieldData);
    assert_eq!(
        json!(initial(duplicate.clone()).is_err()),
        expected["duplicate"]
    );
    assert_eq!(
        json!(initial(conflict.clone()).is_err()),
        expected["conflict"]
    );
    assert_eq!(initial(conflict.clone()).unwrap_err(), rejection);
    assert_eq!(initial(side_conflict.clone()).unwrap_err(), rejection);

    let slot = Compartment::new();
    let mut view = EditorView::new(initial(slot.of(duplicate)).unwrap());
    open(&mut view);
    assert_eq!(trace.take(), json!([["create", "a1", ""], ["mount", "a1"]]));
    for ext in [conflict, side_conflict] {
        assert_eq!(
            dispatch(&mut view, slot.reconfigure(ext)).unwrap_err(),
            rejection
        );
        assert_eq!(get_search_panel::<RecordedPanel>(&view).unwrap().id, "a1");
        assert_eq!(placement(&view), Some("bottom"));
        assert_eq!(trace.take(), json!([]));
    }
    dispatch(&mut view, slot.reconfigure(Extension::default())).unwrap();
    assert!(!search_panel_open(view.state()));
    assert_eq!(placement(&view), None);
    drop(view);
    assert_eq!(trace.take(), json!([["destroy", "a1"]]));
}

#[test]
fn constructor_reads_only_accepted_open_snapshots_and_preserves_raw_units() {
    struct RawPanel(Vec<u16>);
    impl Panel for RawPanel {}

    let creates = Arc::new(AtomicUsize::new(0));
    let factory = PanelFactory::new(PanelPlacement::Top, {
        let creates = creates.clone();
        move |state| {
            assert!(search_panel_open(state));
            assert_eq!(state.selection().main().head(), 1);
            creates.fetch_add(1, Ordering::Relaxed);
            RawPanel(get_search_query(state).search().to_vec())
        }
    });
    let filter = StateConfig::default().with_candidate_filter(|candidate| {
        let speculative = candidate.state()?;
        assert!(search_panel_open(speculative));
        assert_eq!(get_search_query(speculative).search(), &[0xd800]);
        Ok(CandidateFilterResult::Specs(Vec::new()))
    });
    let start = state(
        &[0xd800, 32, 0xdfff],
        EditorSelection::single(0, 1),
        Extension::group([search_panel_factory(factory), filter.into()]),
    )
    .unwrap();
    let mut view = EditorView::new(start.clone());
    open(&mut view);
    assert!(!search_panel_open(view.state()));
    assert_eq!(placement(&view), None);
    assert_eq!(creates.load(Ordering::Relaxed), 0);

    let mut plan = open_search_panel(&start, SearchPanelInput::Missing)
        .unwrap()
        .unwrap();
    plan.effects.push(set_search_query(SearchQuery::from_input(
        &[0xdfff],
        SearchOptions::default(),
    )));
    let accepted = plan.apply(&start).unwrap().state;
    assert_eq!(creates.load(Ordering::Relaxed), 0);
    let first = EditorView::new(accepted.clone());
    let second = EditorView::new(accepted);
    for view in [first, second] {
        assert_eq!(get_search_panel::<RawPanel>(&view).unwrap().0, [0xdfff]);
        assert_eq!(placement(&view), Some("top"));
    }
    assert_eq!(creates.load(Ordering::Relaxed), 2);
}
