//! The same filtered pair for the WPF and GPUI pointer replays.
use codemirror_merge::{Side, Utf16RevertControlId, stock as cm};
use codemirror_state::utf16::{
    Change, ChangeSet, EditorSelection, Extension, StateConfig, Text, TextInput,
    TransactionChanges, TransactionFilterResult, TransactionSpec,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn pane(side: Side, extensions: Extension) -> cm::PaneConfig<'static> {
    cm::PaneConfig {
        doc: TextInput::Units(if side == Side::A { &[65] } else { &[66] }),
        selection: EditorSelection::single(0, 0),
        extensions,
    }
}

pub struct FilteredPair {
    pub pair: cm::MergeView,
    armed: Arc<AtomicBool>,
}
impl FilteredPair {
    pub fn new() -> Self {
        let armed = Arc::new(AtomicBool::new(false));
        let enabled = armed.clone();
        let text = |s: &str| Text::from_units(&s.encode_utf16().collect::<Vec<_>>()).unwrap();
        let filter = StateConfig::default().with_transaction_filter(move |start, mut tr| {
            if enabled.load(Ordering::SeqCst) && !tr.effects.is_empty() && tr.changes.is_empty() {
                tr.changes = ChangeSet::of(start.text().len(), [Change::new(0..0, text("!"))])?;
            }
            Ok(TransactionFilterResult::Transaction(tr))
        });
        let pair = cm::MergeView::from_panes(
            pane(Side::A, Default::default()),
            pane(Side::B, filter.into()),
            cm::Reconfigure {
                revert_to: Some(Some(Side::B)),
                ..Default::default()
            },
        )
        .unwrap();
        armed.store(true, Ordering::SeqCst);
        Self { pair, armed }
    }
    pub fn ordered(target: Side) -> Self {
        use codemirror_view::view::utf16::update_listener;
        let armed = Arc::new(AtomicBool::new(false));
        let notified = Arc::new(AtomicBool::new(false));
        let configured = |side| {
            let enabled = armed.clone();
            let flag = notified.clone();
            let extension = if side == target {
                update_listener(move |u| {
                    if enabled.load(Ordering::SeqCst) && !u.transactions().is_empty() {
                        flag.store(true, Ordering::SeqCst);
                    }
                    Ok(())
                })
            } else {
                StateConfig::default()
                    .with_transaction_filter(move |start, mut tr| {
                        if enabled.load(Ordering::SeqCst)
                            && flag.load(Ordering::SeqCst)
                            && !tr.effects.is_empty()
                        {
                            tr.changes = ChangeSet::of(
                                start.text().len(),
                                [Change::new(0..0, Text::from_units(&[33])?)],
                            )?;
                        }
                        Ok(TransactionFilterResult::Transaction(tr))
                    })
                    .into()
            };
            pane(side, extension)
        };
        let pair = cm::MergeView::from_panes(
            configured(Side::A),
            configured(Side::B),
            cm::Reconfigure {
                revert_to: Some(Some(target)),
                ..Default::default()
            },
        )
        .unwrap();
        armed.store(true, Ordering::SeqCst);
        Self { pair, armed }
    }
    pub fn control(&self) -> Option<Utf16RevertControlId> {
        let vp = [&self.pair.a, &self.pair.b].map(|v| 0..v.state().text().len());
        self.pair
            .update_revert_controls(vp, |_| Some(0.))
            .unwrap()
            .pop()
            .map(|c| c.id)
    }
    pub fn continue_edit(&self) {
        self.armed.store(false, Ordering::SeqCst);
        let changes = ChangeSet::of(
            self.pair.a.state().text().len(),
            [Change::new(0..0, Text::from_units(&[63]).unwrap())],
        )
        .unwrap();
        self.pair
            .a
            .dispatch(&[TransactionSpec {
                changes: Some(TransactionChanges::Prepared(&changes)),
                ..Default::default()
            }])
            .unwrap();
    }
}
