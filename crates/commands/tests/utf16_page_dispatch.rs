use std::sync::{Arc, Mutex};

use codemirror_commands::utf16::{
    self as commands, PAGE_SCROLL_INTO_VIEW, PageScrollGeometry, PageViewport, VerticalGeometry,
};
use codemirror_state::{
    Assoc, Transaction,
    utf16::{
        Change, ChangePermission, ChangeSet, EditorSelection, EditorState, SelectionRange,
        StateConfig, StateEffect, Text, TextInput, TransactionFilterResult, TransactionPlan,
    },
};

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Vec<String>>>);

impl Trace {
    fn push(&self, event: String) {
        self.0.lock().unwrap().push(event);
    }

    fn hook(&self, name: &str, state: &EditorState, plan: &TransactionPlan) {
        self.push(format!(
            "{name} {} {} {} {}",
            plan.changes.to_json(),
            selection(&plan.new_selection(state).unwrap()),
            effects(&plan.effects),
            plan.annotation(Transaction::time_annotation()).unwrap(),
        ));
    }
}

fn selection(selection: &EditorSelection) -> String {
    selection
        .ranges()
        .iter()
        .map(|r| {
            let assoc = match r.assoc() {
                Some(Assoc::Before) => -1,
                Some(Assoc::After) => 1,
                None => 0,
            };
            let bidi = r.bidi_level().map(|v| v.to_string()).unwrap_or_default();
            let goal = r.goal_column().map(|v| v.to_string()).unwrap_or_default();
            format!("{},{},{assoc},{bidi},{goal}", r.anchor(), r.head())
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn effects(effects: &[StateEffect]) -> String {
    if effects.is_empty() {
        return "-".into();
    }
    effects
        .iter()
        .map(|effect| {
            let target = effect.get(&PAGE_SCROLL_INTO_VIEW).unwrap();
            format!("{},{}", target.range.head(), target.y_margin)
        })
        .collect::<Vec<_>>()
        .join("|")
}

struct Layout {
    trace: Trace,
    moved: usize,
    self_scroll: bool,
    inside: bool,
}

impl VerticalGeometry for Layout {
    fn move_vertically(
        &mut self,
        range: SelectionRange,
        direction: Assoc,
        distance: Option<f64>,
    ) -> Option<SelectionRange> {
        self.trace.push(format!(
            "move {} {} {}",
            range.head(),
            direction == Assoc::After,
            distance.unwrap()
        ));
        Some(EditorSelection::cursor(
            self.moved,
            Some(Assoc::After),
            Some(2),
            Some(7.5),
        ))
    }

    fn page_viewport(&mut self) -> Option<PageViewport> {
        Some(PageViewport {
            client_height: 80.0,
            scroll_height: if self.self_scroll { 250.0 } else { 82.0 },
            window_height: 400.0,
            default_line_height: 20.0,
            margin_top: 12.0,
            margin_bottom: 9.0,
        })
    }

    fn page_scroll_geometry(&mut self, head: usize) -> Option<PageScrollGeometry> {
        self.trace.push(format!("coords {head}"));
        Some(PageScrollGeometry {
            scroll_top: 100.0,
            scroll_bottom: 180.0,
            caret_top: if self.inside { 128.0 } else { 112.0 },
            caret_bottom: 145.0,
        })
    }
}

#[test]
fn page_navigation_matches_the_pinned_view_dispatch_and_scroll_mapping() {
    for line in include_str!("fixtures/utf16_page_dispatch.tsv").lines() {
        let fields = line.split('\t').collect::<Vec<_>>();
        let [
            name,
            command,
            doc,
            head,
            moved,
            self_scroll,
            inside,
            rewrite,
            time,
            calls,
            handled,
            after,
            selected,
            applied,
        ] = fields[..]
        else {
            panic!("invalid fixture row: {line}");
        };
        let trace = Trace::default();
        let (change, filter, extender) = (trace.clone(), trace.clone(), trace.clone());
        let config = StateConfig::new(&[58, 58], false)
            .with_change_filter(move |state, plan| {
                change.hook("changeFilter", state, plan);
                ChangePermission::Allow
            })
            .with_transaction_filter(move |state, mut plan| {
                filter.hook("transactionFilter", state, &plan);
                if rewrite == "true" && plan.changes.is_empty() {
                    let head = plan.selection.as_ref().unwrap().main().head() + 2;
                    let text = Text::from_lines(&[&[0xdfff], &[0xd800]])?;
                    plan.changes = ChangeSet::of(state.text().len(), [Change::new(2..2, text)])?;
                    plan.selection = Some(EditorSelection::new(
                        vec![EditorSelection::cursor(
                            head,
                            Some(Assoc::Before),
                            Some(2),
                            Some(7.5),
                        )],
                        0,
                    )?);
                }
                Ok(TransactionFilterResult::Transaction(plan))
            })
            .with_transaction_extender(move |state, plan| {
                extender.hook("extender", state, plan);
                Default::default()
            });
        let doc = Text::from_json(doc).unwrap();
        let initial = EditorSelection::cursor(
            head.parse().unwrap(),
            Some(Assoc::Before),
            Some(1),
            Some(7.5),
        );
        let mut state = EditorState::new_with_config(
            TextInput::Text(&doc),
            EditorSelection::new(vec![initial], 0).unwrap(),
            config,
        )
        .unwrap();
        let mut layout = Layout {
            trace: trace.clone(),
            moved: moved.parse().unwrap(),
            self_scroll: self_scroll == "true",
            inside: inside == "true",
        };
        let time = time.parse().unwrap();
        let plan = match command {
            "cursorPageDown" | "cursorPageUp" => commands::cursor_page_at_time(
                &state,
                &mut layout,
                if command == "cursorPageUp" {
                    Assoc::Before
                } else {
                    Assoc::After
                },
                time,
            ),
            "selectPageDown" => commands::select_page_down(&state, &mut layout),
            _ => panic!("unknown command {command}"),
        }
        .unwrap();
        assert_eq!(plan.is_some(), handled == "true", "{name}: handled");
        let transaction = plan.map(|mut plan| {
            if command == "selectPageDown" {
                plan.annotations
                    .push(Transaction::time_annotation().of(time));
            }
            let prepared = state.prepare_transaction(&[plan.as_spec()]).unwrap();
            let changes = prepared.plan().changes.to_json();
            let tx = prepared.apply().unwrap();
            let event = tx.annotation(Transaction::user_event_annotation()).unwrap();
            let time = tx.annotation(Transaction::time_annotation()).unwrap();
            let applied = format!(
                "{changes} {} {} {} {event} {time}",
                tx.inverse.to_json(),
                effects(&tx.effects),
                tx.scroll_into_view
            );
            state = tx.state;
            applied
        });
        assert_eq!(trace.0.lock().unwrap().join(";"), calls, "{name}: trace");
        assert_eq!(
            transaction.as_deref().unwrap_or("-"),
            applied,
            "{name}: transaction"
        );
        assert_eq!(state.text().to_json(), after, "{name}: document");
        assert_eq!(selection(state.selection()), selected, "{name}: selection");
    }
}
