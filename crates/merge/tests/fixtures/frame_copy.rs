//! One mounted-frame scene for the Rust, WPF, and X11 replays.
use codemirror_merge::{Side, stock as cm};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, Extension, StateConfig, Text, TextInput,
    TransactionFilterResult, TransactionSpec,
};
use codemirror_view::view::utf16::{ViewMeasurements, Viewport, update_listener};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};

thread_local! { static ACTIVE: RefCell<Option<cm::Editor>> = const { RefCell::new(None) }; }

pub fn measure(
    pair: &cm::MergeView,
    widths: [f64; 2],
    origins: [f64; 2],
    heights: [f64; 2],
    first: bool,
) {
    for (i, v) in [&pair.a, &pair.b].into_iter().enumerate() {
        let state = v.state();
        v.report_measured_layout(
            &state,
            Viewport::complete(state.text()),
            ViewMeasurements {
                scroller_size: [widths[i], heights[i]],
                content_width: widths[i],
                scale: [1.; 2],
                vertical_padding: [0.; 2],
                block_heights_changed: first,
                text_metrics_changed: first,
            },
        )
        .unwrap();
    }
    pair.align_measured(
        [&pair.a.state(), &pair.b.state()],
        origins,
        heights,
        |_, at| (at == 0).then_some(0.),
    )
    .unwrap();
}

pub struct FrameCopy {
    pub pair: cm::MergeView,
    missing: Side,
    trace: Arc<Mutex<Vec<Value>>>,
}
impl FrameCopy {
    pub fn new(missing: Side) -> Self {
        let init = Arc::new(AtomicBool::new(true));
        let nested = Arc::new(AtomicBool::new(false));
        let ready = Arc::new(AtomicBool::new(false));
        let trace = Arc::new(Mutex::new(Vec::new()));
        let pane = |side| {
            let (init, armed) = (init.clone(), ready.clone());
            let config = StateConfig::default().with_transaction_filter(move |_, mut tr| {
                if init.load(SeqCst) && side == missing {
                    tr.effects.clear();
                }
                if armed.load(SeqCst) && side == Side::B && tr.is_user_event("revert") {
                    let insert = ChangeSet::of(
                        tr.changes.new_length(),
                        [Change::new(0..0, Text::from_units(&[33])?)],
                    )?;
                    tr.changes = tr.changes.compose(&insert)?;
                }
                Ok(TransactionFilterResult::Transaction(tr))
            });
            let (nested, ready, trace) = (nested.clone(), ready.clone(), trace.clone());
            let listen = update_listener(move |u| {
                let a = ACTIVE.with_borrow(|a| a.as_ref().unwrap().clone());
                let editor = if side == Side::A {
                    a
                } else {
                    cm::merge_view_siblings(&a).unwrap().b
                };
                let spacers = editor.spacers().unwrap();
                assert!(editor.state().same_snapshot(u.state()));
                trace.lock().unwrap().push(json!([
                    if side == Side::A { "a" } else { "b" },
                    u.transactions().len(),
                    u.geometry_changed(),
                    u.height_changed(),
                    u.viewport_changed(),
                    u.selection_set(),
                    spacers
                        .iter()
                        .map(|s| {
                            let height = s.height as usize;
                            assert_eq!(
                                height as f64, s.height,
                                "expected an integral fixture height"
                            );
                            [s.position, height]
                        })
                        .collect::<Vec<_>>()
                ]));
                if side == Side::A && u.transactions().is_empty() && !nested.swap(true, SeqCst) {
                    editor
                        .dispatch(&[TransactionSpec {
                            selection: Some(&EditorSelection::single(1, 1)),
                            ..Default::default()
                        }])
                        .unwrap();
                }
                if !u.transactions().is_empty() && u.height_changed() && !spacers.is_empty() {
                    ready.store(true, SeqCst);
                }
                Ok(())
            });
            cm::PaneConfig {
                doc: TextInput::Units(if side == Side::A { &[65] } else { &[66] }),
                selection: EditorSelection::single(0, 0),
                extensions: Extension::group([config.into(), listen]),
            }
        };
        let pair = cm::MergeView::from_panes(
            pane(Side::A),
            pane(Side::B),
            cm::Reconfigure {
                revert_to: Some(Some(Side::B)),
                ..Default::default()
            },
        )
        .unwrap();
        init.store(false, SeqCst);
        ACTIVE.set(Some(pair.a.clone()));
        Self {
            pair,
            missing,
            trace,
        }
    }
    pub fn click(&self, id: &codemirror_merge::Utf16RevertControlId) -> String {
        let frame = std::mem::take(&mut *self.trace.lock().unwrap());
        assert!(self.pair.click_revert_control(id).unwrap());
        let target = if self.missing == Side::A {
            &self.pair.a
        } else {
            &self.pair.b
        };
        format!(
            "{}\t{}\t{}\t{}",
            json!(frame),
            json!(*self.trace.lock().unwrap()),
            String::from_utf16(&self.pair.b.state().text().to_units()).unwrap(),
            cm::get_chunks(&target.state()).unwrap().is_none()
        )
    }
}
impl Drop for FrameCopy {
    fn drop(&mut self) {
        ACTIVE.with_borrow_mut(|v| {
            if v.as_ref().is_some_and(|a| a.same_view(&self.pair.a)) {
                v.take();
            }
        });
    }
}
