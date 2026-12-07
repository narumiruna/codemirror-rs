use std::{sync::Arc, time::Instant};

use codemirror_lint::lint::{
    LintPanelRowContent, LintPanelRowId, Severity,
    utf16::batch::{
        Action, ActionHost, Diagnostic,
        panel::{PanelRowButtons, close_lint_panel, get_lint_panel, open_lint_panel},
        set_diagnostics,
    },
};
use codemirror_state::{
    EditError,
    utf16::{
        Compartment, EditorSelection, EditorState, Extension, PHRASES, TextInput, TransactionPlan,
        TransactionSpec,
    },
};
use codemirror_view::view::utf16::EditorView;

struct Host(EditorView);
impl ActionHost for Host {
    fn view(&self) -> &EditorView {
        &self.0
    }
    fn dispatch(&mut self, plan: TransactionPlan) -> Result<(), EditError> {
        self.0.dispatch(&[plan.as_spec()])?;
        Ok(())
    }
    fn focus(&mut self) {
        self.0.set_focus(true).unwrap();
    }
}
fn host(ext: Extension) -> Host {
    Host(EditorView::new(
        EditorState::new_with_extensions(
            TextInput::Units(&[0xd83d, 0xde00]),
            EditorSelection::single(0, 0),
            ext,
        )
        .unwrap(),
    ))
}
fn publish(host: &mut Host, rows: &[Arc<Diagnostic>]) {
    host.dispatch(set_diagnostics(host.view().state(), rows.to_vec()).unwrap())
        .unwrap();
}
fn ids(host: &Host) -> Vec<LintPanelRowId> {
    get_lint_panel(host.view())
        .unwrap()
        .presentation()
        .rows
        .iter()
        .map(|r| r.id)
        .collect()
}
fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

#[test]
fn labels_remain_lossless_and_the_empty_option_is_not_selectable() {
    let language = Compartment::new();
    let map: Arc<codemirror_state::utf16::PhraseMap> = Arc::new(
        [
            (units("Diagnostics"), vec![0xd800]),
            (units("close"), vec![0xdc00]),
            (units("No diagnostics"), vec![0xdd00]),
        ]
        .into(),
    );
    let mut h = host(language.of(PHRASES.of(map.clone())));
    h.dispatch(open_lint_panel(h.view().state()).unwrap().unwrap())
        .unwrap();
    let data = get_lint_panel(h.view()).unwrap().presentation();
    let instance = data.instance;
    assert_eq!(data.list_label, [0xd800]);
    assert_eq!(data.close_label, [0xdc00]);
    assert!(matches!(&data.rows[0].content, LintPanelRowContent::Empty(s) if s == &[0xdd00]));
    assert!(data.active_descendant.is_none() && data.reveal.is_none());
    let empty = data.rows[0].id;
    for (maps, same) in [(map.clone(), true), (Arc::new((*map).clone()), false)] {
        h.0.dispatch(&[TransactionSpec {
            effects: &[language.reconfigure(PHRASES.of(maps))],
            ..Default::default()
        }])
        .unwrap();
        let data = get_lint_panel(h.view()).unwrap().presentation();
        assert_eq!(data.instance == instance, same);
        assert_eq!(data.rows[0].id == empty, same);
    }
}

#[test]
fn callbacks_follow_retained_option_lifetimes_not_diagnostic_identity_alone() {
    let mut h = host(Extension::default());
    let mut first = Diagnostic::new(1..2, Severity::Info, vec![0xd800]);
    first
        .actions
        .push(Action::with_view(units("Fix"), |host, range| {
            assert_eq!(range, 1..2); // Starts between the surrogate units.
            host.focus();
            Ok(())
        }));
    let a = Arc::new(first);
    let b = Arc::new((*a).clone());
    publish(&mut h, &[a.clone(), b.clone()]);
    h.dispatch(open_lint_panel(h.view().state()).unwrap().unwrap())
        .unwrap();
    let initial = ids(&h);
    let mut old_a = PanelRowButtons::new(initial[0]);
    let mut kept_b = PanelRowButtons::new(initial[1]);
    let now = Instant::now();
    assert!(kept_b.run_action(&mut h, 0, now).unwrap());
    publish(&mut h, &[b.clone(), a]);
    let reordered = ids(&h);
    assert_eq!(reordered[0], initial[1]); // Forward reconciliation retained B and removed A.
    assert_ne!(reordered[1], initial[0]);
    assert!(!old_a.run_action(&mut h, 0, now).unwrap());
    assert!(!kept_b.run_action(&mut h, 0, now).unwrap()); // Paired event stays suppressed.
    let panel = get_lint_panel(h.view()).unwrap().presentation();
    assert_eq!(panel.active_descendant, Some(reordered[0]));
    assert_eq!(
        panel.scroll_delta(initial[0], 80.0..120.0, 0.0..100.0, 2.),
        0.0
    );
    assert_eq!(
        panel.scroll_delta(reordered[0], 80.0..120.0, 0.0..100.0, 2.),
        10.0
    );
    assert_eq!(
        panel.scroll_delta(reordered[0], -20.0..140.0, 0.0..100.0, 2.),
        -10.0
    );
    h.dispatch(close_lint_panel(h.view().state()).unwrap().unwrap())
        .unwrap();
    h.dispatch(open_lint_panel(h.view().state()).unwrap().unwrap())
        .unwrap();
    h.0.set_focus(false).unwrap();
    assert!(
        !kept_b
            .run_action(&mut h, 0, now + std::time::Duration::from_secs(1))
            .unwrap()
    );
    assert!(!h.view().focused());
    let mut fresh = PanelRowButtons::new(ids(&h)[0]);
    assert!(fresh.run_action(&mut h, 0, now).unwrap());
    assert!(h.view().focused());
}
