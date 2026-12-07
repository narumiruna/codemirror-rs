//! Run every Commands function that accepts an editor as an installed binding.
use codemirror_rs::{
    Assoc, Transaction, TransactionCoordinates,
    commands::bindings::{CommandId, TabFocusMode},
    utf16::{
        CandidateFilterResult, Change, ChangeSet, EditorSelection, EditorState, Extension,
        SelectionRange, StateConfig, StateEffectType, Text, TransactionExtension, TransactionPlan,
        command_keys::{CommandGeometry, CommandKeyDispatcher},
        commands::{
            CommentTokens, PageScrollGeometry, PageViewport, VerticalGeometry, bidi_group_geometry,
            bidi_subword_geometry, comment_tokens, history, wrapped_text_geometry,
        },
        history::history_field_json,
        view::{
            EditorView, SCROLL_INTO_VIEW, ScrollStrategy, ScrollTarget,
            keymap::{KeyBinding, KeyEvent, KeyPlatform, keymap_input},
        },
    },
    view::bidi::Direction,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

fn range(r: SelectionRange) -> Value {
    json!([
        r.anchor(),
        r.head(),
        match r.assoc() {
            Some(Assoc::Before) => -1,
            Some(Assoc::After) => 1,
            None => 0,
        },
        r.bidi_level(),
        r.goal_column()
    ])
}
fn selection(s: &EditorSelection) -> Value {
    let mut out = vec![json!(s.main_index())];
    out.extend(s.ranges().iter().copied().map(range));
    Value::Array(out)
}
fn json_value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}
fn scroll(t: &ScrollTarget) -> Value {
    let strategy = |s| match s {
        ScrollStrategy::Nearest => "nearest",
        ScrollStrategy::Start => "start",
        ScrollStrategy::End => "end",
        ScrollStrategy::Center => "center",
    };
    let metric = |x: f64| {
        if x.fract() == 0. {
            json!(x as i64)
        } else {
            json!(x)
        }
    };
    json!([
        range(t.range),
        strategy(t.x),
        strategy(t.y),
        metric(t.x_margin),
        metric(t.y_margin)
    ])
}
fn snapshot(tr: &TransactionPlan, marker: &StateEffectType<bool>) -> Vec<Value> {
    let mut values = vec![
        json_value(&tr.changes.to_json()),
        tr.selection.as_ref().map(selection).unwrap_or(Value::Null),
        json!(tr.annotation(Transaction::user_event_annotation())),
        json!(tr.scroll_into_view),
        json!(
            tr.effects
                .iter()
                .filter(|e| e.get(marker).is_some())
                .count()
        ),
    ];
    values.extend(
        tr.effects
            .iter()
            .filter_map(|e| e.get(&SCROLL_INTO_VIEW))
            .map(scroll),
    );
    values
}
fn index(v: &Value) -> usize {
    serde_json::from_value(v.clone()).unwrap()
}

struct Vertical {
    calls: VecDeque<Value>,
    page: Value,
}
impl VerticalGeometry for Vertical {
    fn move_vertically(
        &mut self,
        start: SelectionRange,
        dir: Assoc,
        dist: Option<f64>,
    ) -> Option<SelectionRange> {
        let call = self
            .calls
            .pop_front()
            .expect("unexpected vertical measurement");
        assert_eq!(range(start), call[0]);
        assert_eq!(dir == Assoc::After, call[1]);
        assert_eq!(dist, call[2].as_f64());
        let r = &call[3];
        assert_eq!(r[0], r[1]);
        Some(EditorSelection::cursor(
            index(&r[0]),
            match r[2].as_i64().unwrap() {
                1 => Some(Assoc::After),
                -1 => Some(Assoc::Before),
                0 => None,
                _ => unreachable!(),
            },
            serde_json::from_value(r[3].clone()).unwrap(),
            r[4].as_f64(),
        ))
    }
    fn page_viewport(&mut self) -> Option<PageViewport> {
        let [
            client_height,
            scroll_height,
            window_height,
            default_line_height,
            _,
            _,
            _,
            _,
        ] = serde_json::from_value(self.page.clone()).unwrap();
        Some(PageViewport {
            client_height,
            scroll_height,
            window_height,
            default_line_height,
            margin_top: 0.,
            margin_bottom: 0.,
        })
    }
    fn page_scroll_geometry(&mut self, _: usize) -> Option<PageScrollGeometry> {
        let [
            _,
            _,
            _,
            _,
            scroll_top,
            scroll_bottom,
            caret_top,
            caret_bottom,
        ] = serde_json::from_value(self.page.clone()).unwrap();
        Some(PageScrollGeometry {
            scroll_top,
            scroll_bottom,
            caret_top,
            caret_bottom,
        })
    }
}

fn replay(id: CommandId, case: &Value, table: &Value) {
    let label = format!("{} replace={}", id.upstream_name(), case["replace"]);
    let hooks = Arc::new(Mutex::new(vec![]));
    let marker = StateEffectType::new();
    let observer = |kind, marker: StateEffectType<bool>| {
        let hooks = hooks.clone();
        move |p: &TransactionPlan| {
            let mut log = vec![json!(kind)];
            log.extend(snapshot(p, &marker));
            hooks.lock().unwrap().push(log);
        }
    };
    let filter = observer("filter", marker.clone());
    let extend = observer("extend", marker.clone());
    let ext_marker = marker.clone();
    let replace = case["replace"] == true;
    let config = StateConfig::new(&[], true)
        .with_candidate_filter(move |p| {
            filter(p.plan());
            if !replace {
                return Ok(CandidateFilterResult::Keep);
            }
            let mut plan = TransactionPlan::new(ChangeSet::of(
                p.start().text().len(),
                [Change::new(0..0, Text::from_lines(&[&[33]])?)],
            )?);
            plan.selection = Some(EditorSelection::single(1, 1));
            plan.annotations
                .push(Transaction::user_event_annotation().of("replacement".into()));
            Ok(CandidateFilterResult::Specs(vec![(
                TransactionCoordinates::Original,
                plan,
            )]))
        })
        .with_transaction_extender(move |_, p| {
            extend(p);
            TransactionExtension {
                effects: vec![ext_marker.of(true)],
                ..Default::default()
            }
        });
    let units = |s: &str| s.encode_utf16().collect();
    let tokens = Arc::new(CommentTokens {
        line: Some(units("//")),
        block: Some((units("/*"), units("*/"))),
    });
    let extensions = Extension::group([
        history(Default::default()),
        keymap_input(vec![KeyBinding::new("F2", id)]),
        config.into(),
        comment_tokens(move |_, _| Some(tokens.clone())),
    ]);
    let fields = [history_field_json("history")];
    let source = &table["sources"][index(&case["source"])];
    let start =
        EditorState::from_json_with_extensions(&source.to_string(), extensions, &fields).unwrap();
    let mut view = EditorView::new(start.clone());
    let mut keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    let mut boundary = wrapped_text_geometry(&start, |_, _| None);
    let mut horizontal = bidi_group_geometry(&start, |_| Direction::Ltr);
    let mut subword = bidi_subword_geometry(
        &start,
        |_| Direction::Ltr,
        |_, _| panic!("ASCII words do not use a dictionary"),
    );
    let mut vertical = Vertical {
        calls: serde_json::from_value(case["vertical"].clone()).unwrap(),
        page: case["page"].clone(),
    };
    let result = keys
        .dispatch(
            &mut view,
            "editor",
            KeyEvent::new("F2", Default::default()),
            Duration::from_secs(1),
            CommandGeometry {
                main_direction: Some(Direction::Ltr),
                subword: Some(&mut subword),
                horizontal: Some(&mut horizontal),
                line_boundary: Some(&mut boundary),
                vertical: Some(&mut vertical),
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{label}: {e}"));
    let focus = match keys.tab_focus_mode() {
        TabFocusMode::Disabled => -1,
        TabFocusMode::Persistent => 0,
        TabFocusMode::TemporaryUntil(deadline) => i64::try_from(deadline.as_millis()).unwrap(),
    };
    assert_eq!(json!(focus), case["tabFocus"], "{label}: tab focus");
    assert!(vertical.calls.is_empty(), "{label}");
    assert_eq!(json!(result.key.handled), case["handled"], "{label}");
    assert_eq!(result.command, result.key.handled.then_some(id), "{label}");
    assert_eq!(
        json!(*hooks.lock().unwrap()),
        case["hooks"],
        "{label}: transaction hooks"
    );
    let tx = result.update.map(|u| {
        let [step] = u.transactions() else {
            panic!("{label}: expected one dispatch")
        };
        let tr = step.transaction();
        let mut values = vec![
            json_value(&step.changes().to_json()),
            json!(
                step.selection_set()
                    .then(|| selection(tr.state.selection()))
            ),
            json!(tr.annotation(Transaction::user_event_annotation())),
            json!(tr.scroll_into_view),
            json!(
                tr.effects
                    .iter()
                    .filter(|e| e.get(&marker).is_some())
                    .count()
            ),
        ];
        values.extend(
            tr.effects
                .iter()
                .filter_map(|e| e.get(&SCROLL_INTO_VIEW))
                .map(scroll),
        );
        Value::Array(values)
    });
    assert_eq!(json!(tx), case["tx"], "{label}: dispatch");
    assert_eq!(
        json!(view.take_scroll_target().as_ref().map(scroll)),
        case["pendingScroll"],
        "{label}: published scroll target"
    );
    // A Number view uses the same catalog and planners on every representable
    // source. Run its own transaction hooks; do not adopt the checked result.
    hooks.lock().unwrap().clear();
    let mut number_view = codemirror_rs::utf16::view::numeric::EditorView::new((&start).into());
    let mut number_keys = CommandKeyDispatcher::new(KeyPlatform::Linux);
    vertical.calls = serde_json::from_value(case["vertical"].clone()).unwrap();
    let other = number_keys
        .dispatch_number(
            &mut number_view,
            "editor",
            KeyEvent::new("F2", Default::default()),
            Duration::from_secs(1),
            CommandGeometry {
                main_direction: Some(Direction::Ltr),
                subword: Some(&mut subword),
                horizontal: Some(&mut horizontal),
                line_boundary: Some(&mut boundary),
                vertical: Some(&mut vertical),
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("Number {label}: {e}"));
    assert_eq!(other.command, result.command, "Number {label}");
    assert_eq!(other.key, result.key, "Number {label}");
    assert_eq!(other.update.is_some(), tx.is_some(), "Number {label}");
    assert_eq!(
        number_keys.tab_focus_mode(),
        keys.tab_focus_mode(),
        "Number {label}"
    );
    assert!(vertical.calls.is_empty(), "Number {label}");
    assert_eq!(
        json!(*hooks.lock().unwrap()),
        case["hooks"],
        "Number {label}"
    );
    assert_eq!(
        json_value(&number_view.state().to_json_with_fields(&fields).unwrap()),
        json_value(&view.state().to_json_with_fields(&fields).unwrap()),
        "Number {label}"
    );
    let state = view.state();
    assert_eq!(
        json!(String::from_utf16(&state.text().to_units()).unwrap()),
        case["doc"],
        "{label}"
    );
    assert_eq!(selection(state.selection()), case["selection"], "{label}");
    let saved = json_value(&state.to_json_with_fields(&fields).unwrap());
    assert_eq!(
        saved["history"],
        table["histories"][index(&case["history"])],
        "{label}"
    );
}

#[test]
fn installed_exports_match_chromium_through_transaction_hooks() {
    let mut rows = include_str!("../../commands/tests/fixtures/projected_motion/installed.jsonl")
        .lines()
        .map(json_value);
    let table = rows.next().unwrap();
    let mut seen = BTreeSet::new();
    for row in rows {
        for name in row["ids"].as_array().unwrap() {
            let id = *CommandId::ALL
                .iter()
                .find(|id| name == id.upstream_name())
                .unwrap();
            assert!(seen.insert((id.upstream_name(), row["replace"] == true)));
            replay(id, &row, &table);
        }
    }
    assert_eq!(seen.len(), 2 * CommandId::ALL.len());
    assert_eq!(CommandId::ALL.len(), 102);
}
